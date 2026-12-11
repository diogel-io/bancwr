//! Member proof (#151, the several-bunkers ADR, decision 5): a bunker that checks the member's own
//! sign-in, rather than trusting the console's HMAC alone to say who is calling.
//!
//! Without it, whoever holds `BANCWR_PROXY_SECRET` can claim any pubkey to the bunker (threat model
//! T6), so a compromised console reaches every bunker it holds a secret for, the company root's
//! included. With `BANCWR_MEMBER_PROOF=required`, a member identity is accepted only with a session
//! this bunker started itself, after checking the member's NIP-98 sign-in event:
//!
//! 1. Before sign-in the console asks the bunker for a challenge (`POST /api/bunker/auth/challenge`,
//!    as the service identity). Each lasts 300 s, as the console's own does, and starts one
//!    session at most. The bunker stores nothing to issue one: a challenge carries its own expiry
//!    and a MAC under a key this process made at start, so asking for challenges, which needs no
//!    sign-in at the console, can't fill anything.
//! 2. The member signs one NIP-98 event, as today. Its body carries the console's challenge and
//!    every bunker's (`{"challenge": …, "proofs": [ … ]}`), and its `payload` tag is that body's
//!    SHA-256, so one signature covers every bunker.
//! 3. The console passes the `Authorization` header and the exact body to the bunker
//!    (`POST /api/bunker/auth/proof`). The bunker checks the event as the console does (the session
//!    ADR's rules 2 to 8: kind, signature, time, `u`, `method`, `payload`), with
//!    `BANCWR_CONSOLE_URL` + `/api/auth/login` as the `u` it requires, requires a live challenge
//!    of its own in the body that has started no session (rule 9), refuses its own identities
//!    (rule 10) and keys not in its team (rule 11), marks the challenge it used and the signed event, and returns a random
//!    session token. Only a sign-in that starts a session uses a challenge up. One that is
//!    refused starts none, and sent again it is checked again from the start, so there is nothing
//!    of it to replay, and only members can add to what the bunker remembers.
//! 4. The console sends that token with each request it proxies for the member
//!    (`x-bancwr-member-session`). The bunker accepts the member identity only when the token is
//!    live and was started for that same pubkey (`proxy_auth::guard`).
//!
//! Sessions are kept in the database as the SHA-256 of the token, never the token, for 12 hours,
//! so a restart doesn't sign members out. The challenge key and the used challenges are kept in
//! memory: a restart only fails a sign-in that is under way, which the member repeats.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::OsRng;
use nostr::base64::Engine as _;
use nostr::hashes::{hmac, sha256, Hash, HashEngine};
use nostr::{Event, JsonUtil};

use crate::db::Database;

/// The header the console sends a member's bunker session in.
pub const SESSION_HEADER: &str = "x-bancwr-member-session";

/// As the session ADR's sign-in: NIP-98, the same time window, the same login path.
pub const LOGIN_KIND: u16 = 27235;
pub const LOGIN_PATH: &str = "/api/auth/login";
pub const CHALLENGE_TTL_SECONDS: i64 = 300;
pub const CREATED_AT_PAST_SECONDS: i64 = 120;
pub const CREATED_AT_FUTURE_SECONDS: i64 = 30;
/// As the console's own session: 12 hours, on every bunker, the root bunker's included (the
/// several-bunkers ADR, decided by the owner 2026-11-26).
pub const SESSION_SECONDS: i64 = 12 * 60 * 60;
/// The most used challenges remembered at once: one per session started in the last 360 s
/// (`CHALLENGE_TTL_SECONDS` and `USED_GRACE_SECONDS`). Only a member's own sign-in adds one, one
/// each, and this is far above what members' sign-ins in that time need.
/// Past it a sign-in is refused rather than a used challenge forgotten, which could then start a
/// second session.
pub const MAX_USED_CHALLENGES: usize = 10_000;
/// How long past its expiry a used challenge is still remembered. A redemption refuses a challenge
/// that has expired by its own clock reading, so one is forgotten only when every reading that
/// could still redeem it is at least this stale; a reading is taken moments before it is used.
pub const USED_GRACE_SECONDS: i64 = 60;
/// The most `proofs` in a sign-in body that are checked: far more than a console has bunkers.
pub const MAX_PROOFS_CHECKED: usize = 64;

/// What the challenge MAC covers before the expiry and the nonce, so the key signs nothing else.
const CHALLENGE_DOMAIN: &[u8] = b"bancwr member-proof challenge v1";
const EXPIRY_BYTES: usize = 8;
const NONCE_BYTES: usize = 16;
const MAC_BYTES: usize = 32;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// Compares in time independent of where the inputs first differ.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn random_hex() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex(&bytes)
}

/// The SHA-256 of `data`, as lowercase hex: a session token's stored form, and the `payload` tag.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&sha256::Hash::hash(data).to_byte_array())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProofError {
    Malformed,
    WrongKind,
    BadSignature,
    Stale,
    WrongUrl,
    WrongMethod,
    PayloadMismatch,
    /// This bunker's challenge in the body had already expired.
    ExpiredChallenge,
    /// No challenge in the body that this bunker issued and has not yet seen used.
    UnknownChallenge,
}

impl ProofError {
    /// The same reasons the console's own sign-in gives (`login-event.ts`).
    pub fn reason(&self) -> &'static str {
        match self {
            ProofError::Malformed => "malformed_authorization",
            ProofError::WrongKind => "wrong_kind",
            ProofError::BadSignature => "bad_signature",
            ProofError::Stale => "stale_event",
            ProofError::WrongUrl => "wrong_url",
            ProofError::WrongMethod => "wrong_method",
            ProofError::PayloadMismatch => "payload_mismatch",
            ProofError::ExpiredChallenge => "expired_challenge",
            ProofError::UnknownChallenge => "unknown_challenge",
        }
    }
}

/// A sign-in that passed every rule of `MemberProof::verify`, not yet redeemed for a session.
#[derive(Debug, PartialEq, Eq)]
pub struct Proven {
    /// The key that signed it, hex.
    pub pubkey: String,
    /// The challenge of this bunker's it uses: the first live one in its body, with when it
    /// expires. The body held none of this bunker's that was used already.
    challenge: (String, i64),
    /// The id of the signed event, hex, with the last second it is still accepted.
    event: (String, i64),
}

/// Why `MemberProof::redeem` started no session.
#[derive(Debug)]
pub enum RedeemError {
    /// Another sign-in used the challenge first.
    Used,
    /// The challenge expired between the check and the redemption.
    Expired,
    /// `MAX_USED_CHALLENGES` are remembered already.
    TooManySignIns,
    Database(anyhow::Error),
}

#[derive(Default)]
struct Used {
    /// Each challenge that has started a session, with when it expires (Unix seconds). Kept for
    /// `USED_GRACE_SECONDS` past that.
    challenges: HashMap<String, i64>,
    /// The id of each sign-in event that has started a session, with the last second the event
    /// is still accepted (its `created_at` + `CREATED_AT_PAST_SECONDS`). Kept as long past that.
    /// A sign-in can carry several challenges and uses one, so without this the same signed
    /// sign-in could be sent again once that one is forgotten and use the next.
    events: HashMap<String, i64>,
}

pub struct MemberProof {
    /// BANCWR_CONSOLE_URL + LOGIN_PATH: the `u` tag every sign-in must name.
    login_url: String,
    /// The key challenges are authenticated under, made when this process starts and never stored.
    challenge_key: [u8; 32],
    used: Mutex<Used>,
    db: Arc<Database>,
}

impl MemberProof {
    pub fn new(console_url: &str, db: Arc<Database>) -> Self {
        Self {
            login_url: format!("{}{}", console_url.trim_end_matches('/'), LOGIN_PATH),
            challenge_key: {
                let mut key = [0u8; 32];
                OsRng.fill_bytes(&mut key);
                key
            },
            used: Mutex::default(),
            db,
        }
    }

    fn challenge_mac(&self, expiry_and_nonce: &[u8]) -> [u8; MAC_BYTES] {
        let mut engine = hmac::HmacEngine::<sha256::Hash>::new(&self.challenge_key);
        engine.input(CHALLENGE_DOMAIN);
        engine.input(expiry_and_nonce);
        hmac::Hmac::<sha256::Hash>::from_engine(engine).to_byte_array()
    }

    /// A new challenge, for 300 s: its expiry, a random nonce and a MAC over both, as lowercase
    /// hex. Nothing is stored for it.
    pub fn issue_challenge(&self, now: i64) -> String {
        let mut bytes = Vec::with_capacity(EXPIRY_BYTES + NONCE_BYTES + MAC_BYTES);
        bytes.extend_from_slice(&(now + CHALLENGE_TTL_SECONDS).to_be_bytes());
        let mut nonce = [0u8; NONCE_BYTES];
        OsRng.fill_bytes(&mut nonce);
        bytes.extend_from_slice(&nonce);
        let mac = self.challenge_mac(&bytes);
        bytes.extend_from_slice(&mac);
        hex(&bytes)
    }

    /// When a challenge this process issued expires. None for anything else: another bunker's, one
    /// from before a restart, or one that was altered.
    fn challenge_expiry(&self, challenge: &str) -> Option<i64> {
        if challenge.len() != 2 * (EXPIRY_BYTES + NONCE_BYTES + MAC_BYTES) {
            return None;
        }
        let bytes = unhex(challenge)?;
        let (signed, mac) = bytes.split_at(EXPIRY_BYTES + NONCE_BYTES);
        if !constant_time_eq(&self.challenge_mac(signed), mac) {
            return None;
        }
        Some(i64::from_be_bytes(signed[..EXPIRY_BYTES].try_into().ok()?))
    }

    /// The sign-in, once every rule passes: who signed it, and the challenge it uses, which is the
    /// first live one of this bunker's in its body. A body holding any challenge of this bunker's
    /// that has started a session already is refused whole, and so is a signed event that has
    /// started one, so a sign-in carrying several can't be sent again to use the next. Nothing
    /// is used up here; `redeem` does that.
    pub fn verify(&self, authorization: &str, body: &str, now: i64) -> Result<Proven, ProofError> {
        let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let proofs: Vec<String> = parsed
            .as_ref()
            .and_then(|v| v.get("proofs"))
            .and_then(|p| p.as_array())
            .map(|a| a.iter().take(MAX_PROOFS_CHECKED).filter_map(|p| p.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let (mut live, mut expired, mut reused) = (None, false, false);
        {
            let used = self.used.lock().unwrap_or_else(|p| p.into_inner());
            for proof in &proofs {
                match self.challenge_expiry(proof) {
                    Some(_) if used.challenges.contains_key(proof) => reused = true,
                    Some(expires) if expires < now => expired = true,
                    Some(expires) if live.is_none() => live = Some((proof.clone(), expires)),
                    _ => {}
                }
            }
        }
        if parsed.is_none() {
            return Err(ProofError::Malformed);
        }

        let encoded = authorization.strip_prefix("Nostr ").ok_or(ProofError::Malformed)?;
        if encoded.is_empty() || !encoded.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=') {
            return Err(ProofError::Malformed);
        }
        let json = nostr::base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| ProofError::Malformed)?;
        let event = Event::from_json(json).map_err(|_| ProofError::Malformed)?;
        if event.kind.as_u16() != LOGIN_KIND {
            return Err(ProofError::WrongKind);
        }
        event.verify().map_err(|_| ProofError::BadSignature)?;
        let created_at = i64::try_from(event.created_at.as_u64()).map_err(|_| ProofError::Stale)?;
        if created_at < now - CREATED_AT_PAST_SECONDS || created_at > now + CREATED_AT_FUTURE_SECONDS {
            return Err(ProofError::Stale);
        }
        // Exactly one of each tag, as the console requires.
        let single = |name: &str| -> Option<String> {
            let mut values = event.tags.iter().map(|t| t.as_slice()).filter(|t| t.first().map(String::as_str) == Some(name));
            let first = values.next()?;
            if values.next().is_some() {
                return None;
            }
            first.get(1).cloned()
        };
        if single("u").as_deref() != Some(self.login_url.as_str()) {
            return Err(ProofError::WrongUrl);
        }
        if single("method").as_deref() != Some("POST") {
            return Err(ProofError::WrongMethod);
        }
        if single("payload").as_deref() != Some(sha256_hex(body.as_bytes()).as_str()) {
            return Err(ProofError::PayloadMismatch);
        }
        // A signed sign-in starts one session, whichever of its challenges it would use now.
        let id = event.id.to_hex();
        if self.used.lock().unwrap_or_else(|p| p.into_inner()).events.contains_key(&id) {
            return Err(ProofError::UnknownChallenge);
        }
        match live {
            Some(challenge) if !reused => Ok(Proven { pubkey: event.pubkey.to_hex(), challenge, event: (id, created_at + CREATED_AT_PAST_SECONDS) }),
            None if expired && !reused => Err(ProofError::ExpiredChallenge),
            _ => Err(ProofError::UnknownChallenge),
        }
    }

    /// Starts the one session a proven sign-in may start, and then marks its challenge and its
    /// signed event used. Both are judged by wall-clock time, so a clock set back by more than
    /// `USED_GRACE_SECONDS` after one is forgotten could let a captured sign-in through again;
    /// only the console, which holds the service secret, can send one. The
    /// caller has checked that the signer may have one. The check that it was not used already,
    /// the session and the marking happen under one lock, so the same sign-in sent twice at once
    /// starts one session, and a session that could not be started uses nothing up.
    pub fn redeem(&self, proven: &Proven, now: i64) -> Result<(String, i64), RedeemError> {
        let (challenge, expires) = &proven.challenge;
        let mut used = self.used.lock().unwrap_or_else(|p| p.into_inner());
        used.challenges.retain(|_, expires| *expires + USED_GRACE_SECONDS >= now);
        used.events.retain(|_, accepted_until| *accepted_until + USED_GRACE_SECONDS >= now);
        if *expires < now {
            return Err(RedeemError::Expired);
        }
        let (event, accepted_until) = &proven.event;
        if used.challenges.contains_key(challenge) || used.events.contains_key(event) {
            return Err(RedeemError::Used);
        }
        if used.challenges.len() >= MAX_USED_CHALLENGES || used.events.len() >= MAX_USED_CHALLENGES {
            return Err(RedeemError::TooManySignIns);
        }
        let session = self.start_session(&proven.pubkey, now).map_err(RedeemError::Database)?;
        used.challenges.insert(challenge.clone(), *expires);
        used.events.insert(event.clone(), *accepted_until);
        Ok(session)
    }

    /// Starts a session for `pubkey`: the token to give the console once, and when it expires.
    pub fn start_session(&self, pubkey: &str, now: i64) -> anyhow::Result<(String, i64)> {
        let token = random_hex();
        let expires_at = now + SESSION_SECONDS;
        self.db.start_member_session(&sha256_hex(token.as_bytes()), pubkey, now, expires_at)?;
        Ok((token, expires_at))
    }

    /// The pubkey a live session token was started for. A token that isn't 64 hex characters is
    /// none, without a lookup.
    pub fn session_pubkey(&self, token: &str, now: i64) -> anyhow::Result<Option<String>> {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        self.db.member_session_pubkey(&sha256_hex(token.as_bytes()), now)
    }

    /// Ends a session. Whether there was one.
    pub fn end_session(&self, token: &str) -> anyhow::Result<bool> {
        self.db.end_member_session(&sha256_hex(token.as_bytes()))
    }
}
