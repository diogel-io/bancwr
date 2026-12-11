// Member proof's sessions and challenges (#151), without the HTTP routes.
use std::sync::Arc;

use bunker::db::{Database, MAX_MEMBER_SESSIONS};
use bunker::member_proof::{sha256_hex, MemberProof, ProofError, RedeemError, CHALLENGE_TTL_SECONDS, MAX_PROOFS_CHECKED, MAX_USED_CHALLENGES, SESSION_SECONDS, USED_GRACE_SECONDS};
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
    (authorization_for(keys, &body), body)
}

/// The `Authorization` header of a sign-in signed now over `body`.
fn authorization_for(keys: &Keys, body: &str) -> String {
    authorization_at(keys, body, Utc::now().timestamp())
}

/// A sign-in signed at `at`, carrying `proofs`.
fn sign_in_at(keys: &Keys, proofs: &[&str], at: i64) -> (String, String) {
    let body = json!({ "challenge": "c", "proofs": proofs }).to_string();
    (authorization_at(keys, &body, at), body)
}

/// The `Authorization` header of a sign-in signed at `at` over `body`.
fn authorization_at(keys: &Keys, body: &str, at: i64) -> String {
    let event = EventBuilder::new(Kind::Custom(27235), "")
        .custom_created_at(Timestamp::from(at as u64))
        .tags([
            Tag::parse(["u", &format!("{CONSOLE}/api/auth/login")]).unwrap(),
            Tag::parse(["method", "POST"]).unwrap(),
            Tag::parse(["payload", &sha256_hex(body.as_bytes())]).unwrap(),
        ])
        .sign_with_keys(keys)
        .unwrap();
    format!("Nostr {}", nostr::base64::engine::general_purpose::STANDARD.encode(event.as_json()))
}

#[test]
fn a_restart_keeps_the_sessions_but_not_the_challenges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bunker.db").to_string_lossy().to_string();
    let now = Utc::now().timestamp();

    let first = MemberProof::new(CONSOLE, Arc::new(Database::new(&path).unwrap()));
    let (token, expires_at) = first.start_session(PUBKEY, now).unwrap();
    assert_eq!(expires_at, now + SESSION_SECONDS);
    let challenge = first.issue_challenge(now);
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
fn asking_for_challenges_fills_nothing_and_each_one_still_starts_a_session() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let first = proof.issue_challenge(now);
    // Far more than were ever kept waiting at once.
    let mut seen = std::collections::HashSet::new();
    for _ in 0..5_000 {
        assert!(seen.insert(proof.issue_challenge(now)), "every challenge differs");
    }
    let last = proof.issue_challenge(now);

    for challenge in [&first, &last] {
        let (authorization, body) = sign_in(&keys, &[challenge]);
        let proven = proof.verify(&authorization, &body, now).unwrap();
        assert_eq!(proven.pubkey, keys.public_key().to_hex());
        proof.redeem(&proven, now).unwrap();
    }
}

#[test]
fn only_a_challenge_this_bunker_issued_unaltered_is_accepted() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let challenge = proof.issue_challenge(now);

    // Altered anywhere: a later expiry, another nonce, another MAC.
    for at in [0, 15, 16, 47, 48, challenge.len() - 1] {
        let mut altered = challenge.clone().into_bytes();
        altered[at] = if altered[at] == b'0' { b'1' } else { b'0' };
        let altered = String::from_utf8(altered).unwrap();
        let (authorization, body) = sign_in(&keys, &[&altered]);
        assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge), "altered at {at}");
    }
    // Another bunker's, and things that are no challenge at all.
    let theirs = MemberProof::new(CONSOLE, Arc::new(Database::new(":memory:").unwrap())).issue_challenge(now);
    for other in [theirs.as_str(), "", "0", &"0".repeat(64), &"0".repeat(112), &challenge.to_uppercase(), &format!("{challenge}00")] {
        let (authorization, body) = sign_in(&keys, &[other]);
        assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge), "{other}");
    }
    // Past the proofs that are checked, a good one is not found.
    let mut many: Vec<&str> = vec!["x"; MAX_PROOFS_CHECKED];
    many.push(&challenge);
    let (authorization, body) = sign_in(&keys, &many);
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
    // Entries that are not text count towards those checked.
    let mut entries = vec![serde_json::Value::Null; MAX_PROOFS_CHECKED];
    entries.push(json!(challenge));
    let body = json!({ "challenge": "c", "proofs": entries }).to_string();
    let authorization = authorization_for(&keys, &body);
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));

    let (authorization, body) = sign_in(&keys, &["someone else's", &challenge]);
    assert_eq!(proof.verify(&authorization, &body, now).unwrap().pubkey, keys.public_key().to_hex());
}

#[test]
fn an_expired_challenge_is_named() {
    let proof = proof();
    let keys = Keys::generate();
    let issued = Utc::now().timestamp() - CHALLENGE_TTL_SECONDS - 60;
    let challenge = proof.issue_challenge(issued);
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    let now = Utc::now().timestamp();
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::ExpiredChallenge));
    // On its last second it is still live.
    let last = proof.issue_challenge(now - CHALLENGE_TTL_SECONDS);
    let (authorization, body) = sign_in(&keys, &[&last]);
    assert!(proof.verify(&authorization, &body, now).is_ok());
}

#[test]
fn a_challenge_starts_one_session_and_a_sign_in_that_fails_uses_none_up() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();

    // A sign-in that fails a rule starts nothing, and leaves the challenge for the real one.
    let challenge = proof.issue_challenge(now);
    let (authorization, _) = sign_in(&keys, &[&challenge]);
    let tampered = json!({ "challenge": "x", "proofs": [challenge] }).to_string();
    assert_eq!(proof.verify(&authorization, &tampered, now), Err(ProofError::PayloadMismatch));
    // So does one that passes every rule and is never redeemed: its signer was refused.
    let (authorization, body) = sign_in(&Keys::generate(), &[&challenge]);
    assert!(proof.verify(&authorization, &body, now).is_ok());

    let (authorization, body) = sign_in(&keys, &[&challenge]);
    let proven = proof.verify(&authorization, &body, now).unwrap();
    // The same sign-in checked twice before either is redeemed still starts one session.
    let twice = proof.verify(&authorization, &body, now).unwrap();
    proof.redeem(&proven, now).unwrap();
    assert!(matches!(proof.redeem(&twice, now), Err(RedeemError::Used)));

    // Used: the same sign-in again, or a new one with that challenge, finds it gone.
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
}

#[test]
fn a_sign_in_carrying_several_challenges_uses_one_and_cannot_be_sent_again_for_the_next() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let (first, second) = (proof.issue_challenge(now), proof.issue_challenge(now));
    let (authorization, body) = sign_in(&keys, &[&first, &second]);
    let proven = proof.verify(&authorization, &body, now).unwrap();
    proof.redeem(&proven, now).unwrap();
    // The same sign-in again holds a used challenge, so its other one is not tried.
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
    // In either order, and whatever else it holds.
    let (authorization, body) = sign_in(&keys, &[&second, &first]);
    assert_eq!(proof.verify(&authorization, &body, now), Err(ProofError::UnknownChallenge));
    // Only the first was used: the second still starts a session of its own.
    let (authorization, body) = sign_in(&keys, &[&second]);
    let proven = proof.verify(&authorization, &body, now).unwrap();
    proof.redeem(&proven, now).unwrap();
}

#[test]
fn one_signed_sign_in_starts_one_session_whichever_challenge_it_would_use_next() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    // The first challenge is on its last second and the second is fresh.
    let (old, fresh) = (proof.issue_challenge(now - CHALLENGE_TTL_SECONDS), proof.issue_challenge(now));
    let (authorization, body) = sign_in_at(&keys, &[&old, &fresh], now);
    // Two copies checked across that second pick different challenges.
    let first = proof.verify(&authorization, &body, now).unwrap();
    let second = proof.verify(&authorization, &body, now + 1).unwrap();
    assert_ne!(first, second);
    proof.redeem(&first, now).unwrap();
    assert!(matches!(proof.redeem(&second, now + 1), Err(RedeemError::Used)));
    // Once the old challenge is forgotten, another member's sign-in having pruned it, the same
    // signed sign-in is still refused while its event is accepted.
    let later = now + USED_GRACE_SECONDS + 1;
    let other = proof.issue_challenge(later);
    let (a, b) = sign_in_at(&Keys::generate(), &[&other], later);
    proof.redeem(&proof.verify(&a, &b, later).unwrap(), later).unwrap();
    assert_eq!(proof.verify(&authorization, &body, later), Err(ProofError::UnknownChallenge));
}

#[test]
fn used_challenges_are_remembered_past_their_expiry_and_never_past_the_most() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    // One sign-in uses one challenge, however many it carries.
    let sign_in_once = |at: i64| {
        let challenges: Vec<String> = (0..4).map(|_| proof.issue_challenge(at)).collect();
        let (authorization, body) = sign_in_at(&keys, &challenges.iter().map(String::as_str).collect::<Vec<_>>(), at);
        let proven = proof.verify(&authorization, &body, at).unwrap();
        proof.redeem(&proven, at)
    };
    for _ in 0..MAX_USED_CHALLENGES {
        sign_in_once(now).unwrap();
    }
    assert!(matches!(sign_in_once(now), Err(RedeemError::TooManySignIns)));
    // They are kept a while past their expiry, then forgotten, and there is room again.
    let expired = now + CHALLENGE_TTL_SECONDS + 1;
    assert!(matches!(sign_in_once(expired), Err(RedeemError::TooManySignIns)));
    sign_in_once(expired + USED_GRACE_SECONDS).unwrap();
}

#[test]
fn used_events_count_to_the_most_when_their_challenges_are_forgotten_first() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    // Each sign-in uses a challenge on its last second, so the challenge is forgotten 60 s
    // later while the signed event is remembered for 180 s.
    let sign_in_once = |at: i64| {
        let challenge = proof.issue_challenge(at - CHALLENGE_TTL_SECONDS);
        let (authorization, body) = sign_in_at(&keys, &[&challenge], at);
        proof.redeem(&proof.verify(&authorization, &body, at).unwrap(), at)
    };
    for _ in 0..MAX_USED_CHALLENGES {
        sign_in_once(now).unwrap();
    }
    let later = now + USED_GRACE_SECONDS + 1;
    assert!(matches!(sign_in_once(later), Err(RedeemError::TooManySignIns)));
    sign_in_once(now + 120 + USED_GRACE_SECONDS + 1).unwrap();
}

#[test]
fn a_stale_sign_in_is_refused() {
    let proof = proof();
    let keys = Keys::generate();
    let challenge = proof.issue_challenge(Utc::now().timestamp());
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    assert_eq!(proof.verify(&authorization, &body, Utc::now().timestamp() + 200), Err(ProofError::Stale));
}

#[test]
fn a_challenge_redeemed_late_or_on_an_earlier_clock_starts_no_second_session() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let challenge = proof.issue_challenge(now - CHALLENGE_TTL_SECONDS);
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    // Checked twice on its last second, and redeemed once then.
    let first = proof.verify(&authorization, &body, now).unwrap();
    let second = proof.verify(&authorization, &body, now).unwrap();
    proof.redeem(&first, now).unwrap();
    // A later redemption, after it expired, does not forget it yet.
    let other = proof.issue_challenge(now);
    let (authorization, body) = sign_in(&keys, &[&other]);
    let later = proof.verify(&authorization, &body, now + 1).unwrap();
    proof.redeem(&later, now + 1).unwrap();
    // So the second check, redeemed late and still holding the earlier time, is refused.
    assert!(matches!(proof.redeem(&second, now), Err(RedeemError::Used)));
    // And one simply redeemed after it expired is refused too.
    let late = proof.issue_challenge(now - CHALLENGE_TTL_SECONDS);
    let (authorization, body) = sign_in(&keys, &[&late]);
    let proven = proof.verify(&authorization, &body, now).unwrap();
    assert!(matches!(proof.redeem(&proven, now + 5), Err(RedeemError::Expired)));
}

#[test]
fn a_clock_that_jumped_ahead_and_was_put_back_leaves_sign_in_working() {
    let proof = proof();
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let redeem_at = |at: i64| {
        let challenge = proof.issue_challenge(at);
        let (authorization, body) = sign_in_at(&keys, &[&challenge], at);
        let proven = proof.verify(&authorization, &body, at).unwrap();
        proof.redeem(&proven, at)
    };
    redeem_at(now + 100_000).unwrap();
    redeem_at(now).unwrap();
}

#[test]
fn a_session_that_cannot_be_started_uses_no_challenge_up() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bunker.db").to_string_lossy().to_string();
    let proof = MemberProof::new(CONSOLE, Arc::new(Database::new(&path).unwrap()));
    let keys = Keys::generate();
    let now = Utc::now().timestamp();
    let challenge = proof.issue_challenge(now);
    let (authorization, body) = sign_in(&keys, &[&challenge]);
    let proven = proof.verify(&authorization, &body, now).unwrap();

    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("ALTER TABLE member_sessions RENAME TO member_sessions_away;").unwrap();
    assert!(matches!(proof.redeem(&proven, now), Err(RedeemError::Database(_))));
    other.execute_batch("ALTER TABLE member_sessions_away RENAME TO member_sessions;").unwrap();

    // The same sign-in still starts its session once the database answers.
    let proven = proof.verify(&authorization, &body, now).unwrap();
    proof.redeem(&proven, now).unwrap();
}
