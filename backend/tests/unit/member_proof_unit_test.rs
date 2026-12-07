// Member proof's sessions and challenges (#151), without the HTTP routes.
use std::sync::Arc;

use bunker::db::{Database, MAX_MEMBER_SESSIONS};
use bunker::member_proof::{sha256_hex, MemberProof, ProofError, CHALLENGE_TTL_SECONDS, MAX_CHALLENGES, SESSION_SECONDS};
use chrono::Utc;
use nostr::base64::Engine as _;
use nostr::prelude::*;
use serde_json::json;

const CONSOLE: &str = "http://localhost:3001";
const PUBKEY: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

fn proof() -> MemberProof {
    MemberProof::new(CONSOLE, Arc::new(Database::new(":memory:").unwrap()))
}

/// A sign-in signed now, carrying `proofs`, for the console's login URL.
fn sign_in(keys: &Keys, proofs: &[&str]) -> (String, String) {
    let body = json!({ "challenge": "c", "proofs": proofs }).to_string();
    let event = EventBuilder::new(Kind::Custom(27235), "")
        .tags([
            Tag::parse(["u", &format!("{CONSOLE}/api/auth/login")]).unwrap(),
            Tag::parse(["method", "POST"]).unwrap(),
            Tag::parse(["payload", &sha256_hex(body.as_bytes())]).unwrap(),
        ])
        .sign_with_keys(keys)
        .unwrap();
    (format!("Nostr {}", nostr::base64::engine::general_purpose::STANDARD.encode(event.as_json())), body)
}

#[test]
fn a_restart_keeps_the_sessions_but_not_the_challenges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bunker.db").to_string_lossy().to_string();
    let now = Utc::now().timestamp();

    let first = MemberProof::new(CONSOLE, Arc::new(Database::new(&path).unwrap()));
    let (token, expires_at) = first.start_session(PUBKEY, now).unwrap();
    assert_eq!(expires_at, now + SESSION_SECONDS);
    let challenge = first.issue_challenge(now).unwrap();
    drop(first);

    let second = MemberProof::new(CONSOLE, Arc::new(Database::new(&path).unwrap()));
    assert_eq!(second.session_pubkey(&token, now).unwrap().as_deref(), Some(PUBKEY));
    let (authorization, body) = sign_in(&Keys::generate(), &[&challenge]);
    assert_eq!(second.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
}

#[test]
fn a_session_ends_when_it_expires_or_is_ended() {
    let proof = proof();
    let now = Utc::now().timestamp();
    let (token, _) = proof.start_session(PUBKEY, now).unwrap();
    assert_eq!(proof.session_pubkey(&token, now + SESSION_SECONDS - 1).unwrap().as_deref(), Some(PUBKEY));
    assert_eq!(proof.session_pubkey(&token, now + SESSION_SECONDS + 1).unwrap(), None);

    let (token, _) = proof.start_session(PUBKEY, now).unwrap();
    assert!(proof.end_session(&token).unwrap());
    assert!(!proof.end_session(&token).unwrap());
    assert_eq!(proof.session_pubkey(&token, now).unwrap(), None);
}

#[test]
fn only_a_tokens_hash_is_kept() {
    let db = Arc::new(Database::new(":memory:").unwrap());
    let proof = MemberProof::new(CONSOLE, db.clone());
    let now = Utc::now().timestamp();
    let (token, _) = proof.start_session(PUBKEY, now).unwrap();
    assert_eq!(db.member_session_pubkey(&token, now).unwrap(), None);
    assert_eq!(db.member_session_pubkey(&sha256_hex(token.as_bytes()), now).unwrap().as_deref(), Some(PUBKEY));
}

#[test]
fn a_badly_formed_token_is_no_session() {
    let proof = proof();
    let now = Utc::now().timestamp();
    for token in ["", "abc", &"g".repeat(64), &"a".repeat(65), "' OR 1=1 --"] {
        assert_eq!(proof.session_pubkey(token, now).unwrap(), None, "{token}");
    }
}

#[test]
fn each_member_keeps_only_their_newest_sessions() {
    let db = Arc::new(Database::new(":memory:").unwrap());
    let proof = MemberProof::new(CONSOLE, db.clone());
    let now = Utc::now().timestamp();
    let tokens: Vec<String> = (0..MAX_MEMBER_SESSIONS + 2).map(|i| proof.start_session(PUBKEY, now + i as i64).unwrap().0).collect();
    let later = now + MAX_MEMBER_SESSIONS as i64 + 2;
    assert_eq!(db.member_session_count().unwrap(), MAX_MEMBER_SESSIONS as i64);
    assert_eq!(proof.session_pubkey(&tokens[0], later).unwrap(), None);
    assert_eq!(proof.session_pubkey(&tokens[1], later).unwrap(), None);
    assert_eq!(proof.session_pubkey(tokens.last().unwrap(), later).unwrap().as_deref(), Some(PUBKEY));

    // Another member's sessions are their own.
    let other = "b".repeat(64);
    proof.start_session(&other, later).unwrap();
    assert_eq!(db.member_session_count().unwrap(), MAX_MEMBER_SESSIONS as i64 + 1);
}

#[test]
fn a_restore_ends_every_session() {
    let db = Arc::new(Database::new(":memory:").unwrap());
    let proof = MemberProof::new(CONSOLE, db.clone());
    let now = Utc::now();
    let (token, _) = proof.start_session(PUBKEY, now.timestamp()).unwrap();
    db.revoke_all_for_restore(now, now).unwrap();
    assert_eq!(db.member_session_count().unwrap(), 0);
    assert_eq!(proof.session_pubkey(&token, now.timestamp()).unwrap(), None);
}

#[test]
fn challenges_are_capped_until_some_expire() {
    let proof = proof();
    let now = Utc::now().timestamp();
    for _ in 0..MAX_CHALLENGES {
        proof.issue_challenge(now).unwrap();
    }
    assert!(proof.issue_challenge(now).is_err());
    assert!(proof.issue_challenge(now + CHALLENGE_TTL_SECONDS + 1).is_ok());
}

#[test]
fn an_expired_challenge_is_named_and_still_used_up() {
    let proof = proof();
    let keys = Keys::generate();
    let issued = Utc::now().timestamp() - CHALLENGE_TTL_SECONDS - 60;
    let challenge = proof.issue_challenge(issued).unwrap();
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    let now = Utc::now().timestamp();
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::ExpiredChallenge));
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));

    // A challenge is used up even when the rest of the sign-in fails.
    let challenge = proof.issue_challenge(now).unwrap();
    let (authorization, _) = sign_in(&keys, &[&challenge]);
    let tampered = json!({ "challenge": "x", "proofs": [challenge] }).to_string();
    assert_eq!(proof.verify(&authorization, &tampered, now), Err(ProofError::PayloadMismatch));
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));

    // And a good one gives the signer's pubkey.
    let challenge = proof.issue_challenge(now).unwrap();
    let (authorization, body) = sign_in(&keys, &["someone else's", &challenge]);
    assert_eq!(proof.verify(&authorization, &body, now).unwrap(), keys.public_key().to_hex());
}

#[test]
fn a_stale_sign_in_is_refused() {
    let proof = proof();
    let keys = Keys::generate();
    let challenge = proof.issue_challenge(Utc::now().timestamp()).unwrap();
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    assert_eq!(proof.verify(&authorization, &body, Utc::now().timestamp() + 200), Err(ProofError::Stale));
}
