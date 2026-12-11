// Member proof (#151, the several-bunkers ADR, decision 5): a bunker that checks each member's own
// sign-in. With member proof on, the console's HMAC alone no longer lets it claim a member: the
// member's NIP-98 event, carrying a challenge this bunker issued, starts a bunker session, and only
// that session's pubkey is accepted.
#[path = "../common/mod.rs"]
mod common;

use bunker::member_proof::SESSION_HEADER;
use bunker::registry::Role;
use nostr::base64::Engine as _;
use nostr::hashes::{sha256, Hash};
use nostr::prelude::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

const CONSOLE: &str = "http://localhost:3001";

fn sha256_hex(data: &[u8]) -> String {
    sha256::Hash::hash(data).to_byte_array().iter().map(|b| format!("{:02x}", b)).collect()
}

fn login_url() -> String {
    format!("{CONSOLE}/api/auth/login")
}

/// The `Authorization` header and body a member's sign-in sends, naming `url`.
fn sign_in(keys: &Keys, proofs: &[&str], url: &str) -> (String, String) {
    let body = json!({ "challenge": "the console's own", "proofs": proofs }).to_string();
    let event = EventBuilder::new(Kind::Custom(27235), "")
        .tags([
            Tag::parse(["u", url]).unwrap(),
            Tag::parse(["method", "POST"]).unwrap(),
            Tag::parse(["payload", &sha256_hex(body.as_bytes())]).unwrap(),
        ])
        .sign_with_keys(keys)
        .unwrap();
    let header = format!("Nostr {}", nostr::base64::engine::general_purpose::STANDARD.encode(event.as_json()));
    (header, body)
}

async fn challenge(app: &common::TestApp) -> String {
    let response = app.signed(Method::POST, "/api/bunker/auth/challenge", "service").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json::<Value>().await.unwrap()["challenge"].as_str().unwrap().to_string()
}

async fn prove(app: &common::TestApp, authorization: &str, body: &str) -> reqwest::Response {
    app.signed(Method::POST, "/api/bunker/auth/proof", "service")
        .json(&json!({ "authorization": authorization, "body": body }))
        .send()
        .await
        .unwrap()
}

async fn reason(response: reqwest::Response) -> String {
    response.json::<Value>().await.unwrap()["reason"].as_str().unwrap_or_default().to_string()
}

async fn session(app: &common::TestApp, keys: &Keys) -> String {
    let c = challenge(app).await;
    let (authorization, body) = sign_in(keys, &[&c], &login_url());
    let response = prove(app, &authorization, &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let answer = response.json::<Value>().await.unwrap();
    assert_eq!(answer["pubkey"], keys.public_key().to_hex());
    answer["session"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn the_consoles_secret_alone_no_longer_claims_a_member() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let admin = app.admin.public_key().to_hex();

    // The HMAC is valid, but the administrator never signed in to this bunker.
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(response).await, "member_proof_required");

    // A made-up token is no better.
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, "a".repeat(64)).send().await.unwrap();
    assert_eq!(reason(response).await, "member_proof_required");

    // After their own sign-in, with the session it started, they are let in.
    let token = session(&app, &app.admin).await;
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // That session is the administrator's: it does not let the console claim someone else.
    let signer = app.register(Role::Signer).public_key().to_hex();
    let response = app.signed(Method::GET, "/api/bunker/identities", &signer).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(response).await, "member_proof_required");

    // The service identity still needs no session: sign-in has to start somewhere. It still
    // reaches only its own routes.
    let response = app.signed(Method::GET, "/api/bunker/status", "service").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app.signed(Method::GET, "/api/bunker/team", "service").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_sign_in_starts_a_session_only_once_and_only_as_the_rules_allow() {
    let sales = Keys::generate();
    let app = common::spawn_with_member_proof(CONSOLE, &[("Sales", sales.clone())]).await;
    let login = login_url();

    // Used once: the same event and body again find the challenge gone.
    let c = challenge(&app).await;
    let (authorization, body) = sign_in(&app.admin, &[&c], &login);
    assert_eq!(prove(&app, &authorization, &body).await.status(), StatusCode::OK);
    let again = prove(&app, &authorization, &body).await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(again).await, "unknown_challenge");

    // A challenge this bunker never issued, as another bunker's would be.
    let (authorization, body) = sign_in(&app.admin, &["0".repeat(64).as_str()], &login);
    assert_eq!(reason(prove(&app, &authorization, &body).await).await, "unknown_challenge");

    // A sign-in for another console.
    let c = challenge(&app).await;
    let (authorization, body) = sign_in(&app.admin, &[&c], "https://elsewhere.example/api/auth/login");
    assert_eq!(reason(prove(&app, &authorization, &body).await).await, "wrong_url");

    // A body that is not the one signed.
    let c = challenge(&app).await;
    let (authorization, _) = sign_in(&app.admin, &[&c], &login);
    let other = json!({ "challenge": "x", "proofs": [c] }).to_string();
    assert_eq!(reason(prove(&app, &authorization, &other).await).await, "payload_mismatch");

    // Not a NIP-98 header at all.
    let c = challenge(&app).await;
    let body = json!({ "challenge": "x", "proofs": [c] }).to_string();
    assert_eq!(reason(prove(&app, "Bearer abc", &body).await).await, "malformed_authorization");

    // Rule 10, on this bunker: none of its identities signs in, the primary included.
    for key in [&sales, &app.bunker] {
        let c = challenge(&app).await;
        let (authorization, body) = sign_in(key, &[&c], &login);
        let refused = prove(&app, &authorization, &body).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(reason(refused).await, "bunker_key");
    }

    // A key this bunker's team does not hold.
    let c = challenge(&app).await;
    let (authorization, body) = sign_in(&Keys::generate(), &[&c], &login);
    let refused = prove(&app, &authorization, &body).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(refused.json::<Value>().await.unwrap()["error"], "not_registered");

    // Members get sessions only from the service identity's route.
    let admin = app.admin.public_key().to_hex();
    let response = app.signed(Method::POST, "/api/bunker/auth/challenge", &admin).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn any_number_of_challenges_asked_for_leaves_sign_in_working() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let early = challenge(&app).await;
    for _ in 0..1_500 {
        let response = app.signed(Method::POST, "/api/bunker/auth/challenge", "service").send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    // A sign-in under way before them, and one started after, both get their session.
    let (authorization, body) = sign_in(&app.admin, &[&early], &login_url());
    assert_eq!(prove(&app, &authorization, &body).await.status(), StatusCode::OK);
    session(&app, &app.admin).await;
}

#[tokio::test]
async fn a_refused_sign_in_leaves_its_challenge_for_one_that_starts_a_session() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let c = challenge(&app).await;
    // A key the team does not hold is refused, and uses nothing up.
    let (authorization, body) = sign_in(&Keys::generate(), &[&c], &login_url());
    assert_eq!(prove(&app, &authorization, &body).await.status(), StatusCode::FORBIDDEN);
    // The member's own sign-in with that challenge starts a session, once.
    let (authorization, body) = sign_in(&app.admin, &[&c], &login_url());
    assert_eq!(prove(&app, &authorization, &body).await.status(), StatusCode::OK);
    let again = prove(&app, &authorization, &body).await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(again).await, "unknown_challenge");
}

#[tokio::test]
async fn signing_out_ends_that_session_only() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let admin = app.admin.public_key().to_hex();
    let first = session(&app, &app.admin).await;
    let second = session(&app, &app.admin).await;

    let response = app.signed(Method::POST, "/api/bunker/auth/logout", &admin).header(SESSION_HEADER, &first).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap()["ended"], true);

    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, &first).send().await.unwrap();
    assert_eq!(reason(response).await, "member_proof_required");
    // Signing out again needs a live session, like any other member route.
    let response = app.signed(Method::POST, "/api/bunker/auth/logout", &admin).header(SESSION_HEADER, &first).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Their other console session keeps its own bunker session.
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, &second).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// #158: a member's bunker session is read from its header only. A live session in the query
/// string, under a valid HMAC that covers that query, is no session at all.
#[tokio::test]
async fn a_member_session_in_the_query_string_is_no_session() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let admin = app.admin.public_key().to_hex();
    let live = session(&app, &app.admin).await;

    let path = format!("/api/bunker/team?{SESSION_HEADER}={live}");
    let response = app.signed(Method::GET, &path, &admin).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(response).await, "member_proof_required");

    // The same session in its header still works, so it was the place that was refused.
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, &live).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_removed_member_loses_access_whatever_their_session() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let signer = app.register(Role::Signer);
    let pubkey = signer.public_key().to_hex();
    let token = session(&app, &signer).await;
    let response = app.signed(Method::GET, "/api/bunker/identities", &pubkey).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let member = app.db.find_member_by_pubkey(&pubkey).unwrap().unwrap();
    app.db.remove_team_member(member.id).unwrap();
    let response = app.signed(Method::GET, "/api/bunker/identities", &pubkey).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn one_bunkers_secret_is_refused_by_another() {
    let app = common::spawn_with_member_proof(CONSOLE, &[]).await;
    let other_secret = "another-bunkers-proxy-secret-0123456789abcdef";
    let response = app
        .signed_with(Method::POST, "/api/bunker/auth/challenge", "service", other_secret, chrono::Utc::now().timestamp())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reason(response).await, "bad_signature");
}

#[tokio::test]
async fn a_locked_bunker_still_lets_a_member_sign_in_and_read_why() {
    let app = common::spawn_locked_with_member_proof(CONSOLE).await;
    let admin = app.admin.public_key().to_hex();

    // The HMAC alone is refused there too.
    let response = app.signed(Method::GET, "/api/bunker/status", &admin).send().await.unwrap();
    assert_eq!(reason(response).await, "member_proof_required");

    let token = session(&app, &app.admin).await;
    let response = app.signed(Method::GET, "/api/bunker/status", &admin).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap()["status"], "unhealthy");

    // Everything else still answers 503 while locked.
    let response = app.signed(Method::GET, "/api/bunker/team", &admin).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    let response = app.signed(Method::POST, "/api/bunker/auth/logout", &admin).header(SESSION_HEADER, &token).send().await.unwrap();
    assert_eq!(response.json::<Value>().await.unwrap()["ended"], true);
}

#[tokio::test]
async fn without_member_proof_the_routes_are_off_and_the_hmac_decides_as_before() {
    let app = common::spawn(true).await;
    let response = app.signed(Method::POST, "/api/bunker/auth/challenge", "service").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.json::<Value>().await.unwrap()["error"], "member_proof_off");
    let response = app.signed(Method::POST, "/api/bunker/auth/proof", "service").json(&json!({ "authorization": "x", "body": "{}" })).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = app.get("/api/bunker/team").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app.request(Method::POST, "/api/bunker/auth/logout").send().await.unwrap();
    assert_eq!(response.json::<Value>().await.unwrap()["ended"], false);
}
