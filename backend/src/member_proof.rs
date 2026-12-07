//! Member proof (#151, the several-bunkers ADR, decision 5): a bunker that checks the member's own
//! sign-in, rather than trusting the console's HMAC alone to say who is calling.
//!
//! Without it, whoever holds `BANCWR_PROXY_SECRET` can claim any pubkey to the bunker (threat model
//! T6), so a compromised console reaches every bunker it holds a secret for, the company root's
//! included. With `BANCWR_MEMBER_PROOF=required`, a member identity is accepted only with a session
//! this bunker started itself, after checking the member's NIP-98 sign-in event:
//!
//! 1. Before sign-in the console asks the bunker for a challenge (`POST /api/bunker/auth/challenge`,
//!    as the service identity). Each is single use and lasts 300 s, as the console's own does.
//! 2. The member signs one NIP-98 event, as today. Its body carries the console's challenge and
//!    every bunker's (`{"challenge": …, "proofs": [ … ]}`), and its `payload` tag is that body's
//!    SHA-256, so one signature covers every bunker.
//! 3. The console passes the `Authorization` header and the exact body to the bunker
//!    (`POST /api/bunker/auth/proof`). The bunker checks the event as the console does (the session
//!    ADR's rules 2 to 8: kind, signature, time, `u`, `method`, `payload`), with
//!    `BANCWR_CONSOLE_URL` + `/api/auth/login` as the `u` it requires, consumes its own challenge
//!    from the body (rule 9), refuses its own identities (rule 10) and keys not in its team
//!    (rule 11), and returns a random session token.
//! 4. The console sends that token with each request it proxies for the member
//!    (`x-bancwr-member-session`). The bunker accepts the member identity only when the token is
//!    live and was started for that same pubkey (`proxy_auth::guard`).
//!
//! Sessions are kept in the database as the SHA-256 of the token, never the token, for 12 hours,
//! so a restart doesn't sign members out. Challenges are kept in memory: a restart only fails a
//! sign-in that is under way, which the member repeats.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::OsRng;
use nostr::base64::Engine as _;
use nostr::hashes::{sha256, Hash};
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
/// The most challenges waiting at once. Far above what sign-ins in 5 minutes need; past it a
/// challenge is refused rather than an older one dropped, so a flood can't cancel a sign-in under way.
pub const MAX_CHALLENGES: usize = 1_000;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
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

/// Too many challenges are waiting (`MAX_CHALLENGES`).
#[derive(Debug, PartialEq, Eq)]
pub struct TooManyChallenges;

pub struct MemberProof {
    /// BANCWR_CONSOLE_URL + LOGIN_PATH: the `u` tag every sign-in must name.
    login_url: String,
    /// Each challenge waiting, with when it expires (Unix seconds).
    challenges: Mutex<HashMap<String, i64>>,
    db: Arc<Database>,
}

impl MemberProof {
    pub fn new(console_url: &str, db: Arc<Database>) -> Self {
        Self {
            login_url: format!("{}{}", console_url.trim_end_matches('/'), LOGIN_PATH),
            challenges: Mutex::default(),
            db,
        }
    }

    /// A new single-use challenge, for 300 s.
    pub fn issue_challenge(&self, now: i64) -> Result<String, TooManyChallenges> {
        let mut challenges = self.challenges.lock().unwrap_or_else(|p| p.into_inner());
        challenges.retain(|_, expires| *expires >= now);
        if challenges.len() >= MAX_CHALLENGES {
            return Err(TooManyChallenges);
        }
        let challenge = random_hex();
        challenges.insert(challenge.clone(), now + CHALLENGE_TTL_SECONDS);
        Ok(challenge)
    }

    /// The pubkey that signed this sign-in, once every rule passes. Every challenge of this
    /// bunker's in the body is consumed first, whether or not the rest passes, as the console's
    /// rule 1 consumes its own, so a challenge is single use whatever else fails.
    pub fn verify(&self, authorization: &str, body: &str, now: i64) -> Result<String, ProofError> {
        let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let proofs: Vec<String> = parsed
            .as_ref()
            .and_then(|v| v.get("proofs"))
            .and_then(|p| p.as_array())
            .map(|a| a.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let (mut live, mut expired) = (false, false);
        {
            let mut challenges = self.challenges.lock().unwrap_or_else(|p| p.into_inner());
            for proof in &proofs {
                if let Some(expires) = challenges.remove(proof) {
                    if expires >= now {
                        live = true;
                    } else {
                        expired = true;
                    }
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
        if !live {
            return Err(if expired { ProofError::ExpiredChallenge } else { ProofError::UnknownChallenge });
        }
        Ok(event.pubkey.to_hex())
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
