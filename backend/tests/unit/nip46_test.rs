// NIP-46 behind connection tokens (#53): every refusal path, the grant intersection, logout,
// persistence across a reopen, and member removal ending a connection. Plus the encryption
// methods (#97): their permissions, parameters, the refusal of NIP-46 app keys as a peer, and the
// audit event each decrypt leaves before it happens.
use bunker::db::{Database, TokenOptions};
use bunker::rate_limit::RateLimit;
use bunker::approvals::{Scheme, ALREADY_WAITING};
use bunker::nip46::{hash_secret, sign_permission, ApprovalError, ApprovalScope, Nip46Handler, Nip46Outcome, Nip46Request, Nip46Response, ENCRYPTION_METHODS, EXPIRED, NOT_CONNECTED, TOKEN_USED_UP, TOO_MANY_NEW_SENDERS};
use bunker::registry::Role;
use bunker::signer::Signer;
use chrono::{Duration, SubsecRound, Utc};
use nostr::prelude::*;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::RwLock;

struct Setup {
    _dir: TempDir,
    path: String,
    db: Database,
    bunker: Keys,
    member: Keys,
    handler: Nip46Handler,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db").to_str().unwrap().to_string();
    let db = Database::new(&path).unwrap();
    let bunker = Keys::generate();
    let member = Keys::generate();
    db.add_team_member("Member", &member.public_key().to_hex(), Role::Signer).unwrap();
    let handler = handler_for(&db, &bunker);
    Setup { _dir: dir, path, db, bunker, member, handler }
}

fn handler_for(db: &Database, bunker: &Keys) -> Nip46Handler {
    Nip46Handler::new(Arc::new(RwLock::new(Signer::new(bunker.secret_key().clone()))), db.clone())
}

/// Issues a token for the setup's member allowing `kinds`, valid for `hours`; returns its secret.
fn issue(s: &Setup, kinds: &[u16], hours: i64) -> String {
    let perms: Vec<String> = kinds.iter().map(|k| sign_permission(*k)).collect();
    issue_perms(s, &perms, hours)
}

/// Issues a token for the setup's member with exactly `perms`; returns its secret.
fn issue_perms(s: &Setup, perms: &[String], hours: i64) -> String {
    let secret = format!("secret-{}", uuid::Uuid::new_v4());
    let now = Utc::now();
    s.db.create_nip46_token(&hash_secret(&secret), &s.member.public_key().to_hex(), "admin", "test", perms, now, now + Duration::hours(hours)).unwrap();
    secret
}

/// A request under a fresh id, as an app sends each one: a request sent again under the same id
/// while the first waits for approval is a resend (#155).
fn request(method: &str, params: Vec<String>) -> Nip46Request {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Nip46Request { id: format!("{}-{}", method, n), method: method.to_string(), params }
}

async fn connect(s: &Setup, client: &Keys, params: Vec<String>) -> Nip46Response {
    s.handler.handle_request(request("connect", params), client.public_key()).await
}

fn connect_params(s: &Setup, secret: &str) -> Vec<String> {
    vec![s.bunker.public_key().to_hex(), secret.to_string()]
}

async fn sign(s: &Setup, client: &Keys, kind: Kind) -> Nip46Response {
    let unsigned = EventBuilder::new(kind, "hello").build(client.public_key());
    s.handler.handle_request(request("sign_event", vec![serde_json::to_string(&unsigned).unwrap()]), client.public_key()).await
}

#[tokio::test]
async fn connects_with_a_token_and_signs_a_granted_kind_as_the_bunker() {
    let s = setup();
    let secret = issue(&s, &[1, 7], 24);
    let client = Keys::generate();

    let connected = connect(&s, &client, connect_params(&s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"), "{:?}", connected.error);

    let signed = sign(&s, &client, Kind::TextNote).await;
    let event: Event = serde_json::from_str(signed.result.as_deref().expect("signed")).unwrap();
    assert_eq!(event.pubkey, s.bunker.public_key());
    assert!(event.verify().is_ok());

    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.for_pubkey, s.member.public_key().to_hex());
    assert!(connection.last_used_at.is_some());
}

#[tokio::test]
async fn refuses_a_kind_outside_the_grant() {
    let s = setup();
    let secret = issue(&s, &[1], 24);
    let client = Keys::generate();
    connect(&s, &client, connect_params(&s, &secret)).await;

    for kind in [Kind::Metadata, Kind::ContactList, Kind::EventDeletion, Kind::from(27235)] {
        let refused = sign(&s, &client, kind).await;
        assert!(refused.result.is_none(), "{:?}", kind);
        assert!(refused.error.unwrap().starts_with("Forbidden"));
    }
}

#[tokio::test]
async fn refuses_connect_without_a_secret_with_a_wrong_one_or_to_another_signer() {
    let s = setup();
    issue(&s, &[1], 24);
    let client = Keys::generate();

    for params in [
        vec![s.bunker.public_key().to_hex()],
        vec![s.bunker.public_key().to_hex(), String::new()],
        vec![s.bunker.public_key().to_hex(), "wrong".to_string()],
        vec![Keys::generate().public_key().to_hex(), "wrong".to_string()],
        vec![],
    ] {
        let refused = connect(&s, &client, params.clone()).await;
        assert!(refused.result.is_none(), "{:?}", params);
    }
    // And nothing it asks for afterwards is answered.
    let ping = s.handler.handle_request(request("ping", vec![]), client.public_key()).await;
    assert_eq!(ping.error.as_deref(), Some(NOT_CONNECTED));
    assert_eq!(sign(&s, &client, Kind::TextNote).await.error.as_deref(), Some(NOT_CONNECTED));
}

#[tokio::test]
async fn a_token_connects_once_only() {
    let s = setup();
    let secret = issue(&s, &[1], 24);
    let first = Keys::generate();
    let second = Keys::generate();
    assert_eq!(connect(&s, &first, connect_params(&s, &secret)).await.result.as_deref(), Some("ack"));
    let reused = connect(&s, &second, connect_params(&s, &secret)).await;
    assert_eq!(reused.error.as_deref(), Some("This connection token has already been used"));
}

#[tokio::test]
async fn refuses_an_expired_or_revoked_token() {
    let s = setup();
    let expired = issue(&s, &[1], -1);
    assert_eq!(connect(&s, &Keys::generate(), connect_params(&s, &expired)).await.error.as_deref(), Some("This connection token has expired"));

    let revoked = issue(&s, &[1], 24);
    let token = s.db.list_nip46_tokens().unwrap().into_iter().find(|t| t.used_at.is_none() && t.expires_at > Utc::now()).unwrap();
    assert!(s.db.revoke_nip46_token(&token.id, Utc::now()).unwrap());
    assert_eq!(connect(&s, &Keys::generate(), connect_params(&s, &revoked)).await.error.as_deref(), Some("This connection token has been revoked"));
}

#[tokio::test]
async fn grants_only_what_both_the_token_and_the_request_allow() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1, 7], 24);
    let mut params = connect_params(&s, &secret);
    params.push("sign_event:1,sign_event:4,nip44_encrypt".to_string());
    assert_eq!(connect(&s, &client, params).await.result.as_deref(), Some("ack"));
    assert_eq!(s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap().perms, vec!["sign_event:1"]);
    assert!(sign(&s, &client, Kind::Reaction).await.error.is_some());

    // Asking only for what the token does not allow connects nothing, and uses the token up: a
    // retry asking for what it allows is refused as used.
    let other = issue(&s, &[1], 24);
    let mut params = connect_params(&s, &other);
    params.push("sign_event:4".to_string());
    let refused = connect(&s, &Keys::generate(), params).await;
    assert_eq!(
        refused.error.as_deref(),
        Some(format!("None of the requested permissions are allowed by this connection token{}", TOKEN_USED_UP).as_str())
    );
    let mut retry = connect_params(&s, &other);
    retry.push(String::new());
    assert_eq!(connect(&s, &Keys::generate(), retry).await.error.as_deref(), Some("This connection token has already been used"));
}

#[tokio::test]
async fn keeps_client_metadata_as_unverified_display_hints() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    let mut params = connect_params(&s, &secret);
    params.push(String::new());
    params.push(r#"{"name":"  Damus  ","url":"https://damus.io","image":"javascript:alert(1)"}"#.to_string());
    connect(&s, &client, params).await;
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.client_name.as_deref(), Some("Damus"));
    assert_eq!(connection.client_url.as_deref(), Some("https://damus.io"));
    assert_eq!(connection.client_image, None);
}

#[tokio::test]
async fn answers_get_public_key_with_hex_and_refuses_encryption_methods_not_granted() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    connect(&s, &client, connect_params(&s, &secret)).await;
    let key = s.handler.handle_request(request("get_public_key", vec![]), client.public_key()).await;
    assert_eq!(key.result, Some(s.bunker.public_key().to_hex()));
    let pong = s.handler.handle_request(request("ping", vec![]), client.public_key()).await;
    assert_eq!(pong.result.as_deref(), Some("pong"));
    let nip44 = s.handler.handle_request(request("nip44_encrypt", vec!["x".into(), "y".into()]), client.public_key()).await;
    assert_eq!(nip44.error.as_deref(), Some("Forbidden: this connection may not call nip44_encrypt"));
}

#[tokio::test]
async fn logout_ends_the_connection() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    connect(&s, &client, connect_params(&s, &secret)).await;
    let ack = s.handler.handle_request(request("logout", vec![]), client.public_key()).await;
    assert_eq!(ack.result.as_deref(), Some("ack"));
    assert_eq!(sign(&s, &client, Kind::TextNote).await.error.as_deref(), Some(NOT_CONNECTED));
    let all = s.db.list_nip46_connections(None).unwrap();
    assert_eq!(all[0].revoked_reason.as_deref(), Some("logout"));
}

#[tokio::test]
async fn a_connection_survives_a_restart() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    connect(&s, &client, connect_params(&s, &secret)).await;

    // A new database handle and handler on the same file, as after a restart.
    let reopened = Database::new(&s.path).unwrap();
    let after = Setup { _dir: tempfile::tempdir().unwrap(), path: s.path.clone(), handler: handler_for(&reopened, &s.bunker), db: reopened, bunker: s.bunker.clone(), member: s.member.clone() };
    assert!(sign(&after, &client, Kind::TextNote).await.result.is_some());
    assert_eq!(after.handler.connection_count().await, 1);
}

#[tokio::test]
async fn removing_the_member_ends_their_connections_and_tokens() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    let unused = issue(&s, &[1], 24);
    connect(&s, &client, connect_params(&s, &secret)).await;
    // Another administrator, so the member can be removed.
    s.db.add_team_member("Admin", &Keys::generate().public_key().to_hex(), Role::Administrator).unwrap();

    let member = s.db.find_member_by_pubkey(&s.member.public_key().to_hex()).unwrap().unwrap();
    s.db.remove_team_member(member.id).unwrap();

    assert_eq!(sign(&s, &client, Kind::TextNote).await.error.as_deref(), Some(NOT_CONNECTED));
    assert_eq!(s.db.list_nip46_connections(None).unwrap()[0].revoked_reason.as_deref(), Some("member_removed"));
    let refused = connect(&s, &Keys::generate(), connect_params(&s, &unused)).await;
    assert_eq!(refused.error.as_deref(), Some("This connection token has been revoked"));
}

#[tokio::test]
async fn a_client_that_connects_again_replaces_its_connection() {
    let s = setup();
    let client = Keys::generate();
    let first = issue(&s, &[1], 24);
    let second = issue(&s, &[7], 24);
    connect(&s, &client, connect_params(&s, &first)).await;
    connect(&s, &client, connect_params(&s, &second)).await;
    assert_eq!(s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap().perms, vec!["sign_event:7"]);
    let all = s.db.list_nip46_connections(None).unwrap();
    assert_eq!(all.iter().filter(|c| c.revoked_reason.as_deref() == Some("replaced")).count(), 1);
}

#[tokio::test]
async fn signs_a_template_without_a_pubkey_as_nip46_defines_it() {
    // nostr-tools' BunkerSigner sends {kind, content, tags, created_at} only (#31).
    let s = setup();
    let secret = issue(&s, &[1], 24);
    let client = Keys::generate();
    connect(&s, &client, connect_params(&s, &secret)).await;

    let template = r#"{"kind":1,"content":"hello","tags":[["t","nostr"]],"created_at":1700000000}"#;
    let signed = s.handler.handle_request(request("sign_event", vec![template.to_string()]), client.public_key()).await;
    let event: Event = serde_json::from_str(signed.result.as_deref().expect("signed")).unwrap();
    assert_eq!(event.pubkey, s.bunker.public_key());
    assert_eq!(event.content, "hello");
    assert_eq!(event.created_at.as_u64(), 1_700_000_000);
    assert!(event.verify().is_ok());

    // A pubkey or id the client supplies does not change who signs.
    let other = Keys::generate().public_key().to_hex();
    let template = format!(r#"{{"kind":1,"content":"x","tags":[],"created_at":1700000000,"pubkey":"{}","id":"{}"}}"#, other, "0".repeat(64));
    let signed = s.handler.handle_request(request("sign_event", vec![template]), client.public_key()).await;
    let event: Event = serde_json::from_str(signed.result.as_deref().expect("signed")).unwrap();
    assert_eq!(event.pubkey, s.bunker.public_key());
    assert!(event.verify().is_ok());

    let refused = s.handler.handle_request(request("sign_event", vec!["[1]".to_string()]), client.public_key()).await;
    assert!(refused.error.unwrap().starts_with("Invalid event JSON"));
}

/// A connected client granted `methods` (and kind 1), and its keys.
async fn connected_with(s: &Setup, methods: &[&str]) -> Keys {
    let mut perms = vec![sign_permission(1)];
    perms.extend(methods.iter().map(|m| m.to_string()));
    let secret = issue_perms(s, &perms, 24);
    let client = Keys::generate();
    let connected = connect(s, &client, connect_params(s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"), "{:?}", connected.error);
    client
}

async fn call(s: &Setup, client: &Keys, method: &str, peer: &PublicKey, payload: &str) -> Nip46Response {
    s.handler.handle_request(request(method, vec![peer.to_hex(), payload.to_string()]), client.public_key()).await
}

fn decrypt_events(s: &Setup) -> Vec<bunker::audit::ExportRow> {
    s.db.audit_events().unwrap().into_iter().filter(|e| e.action.ends_with("_decrypt")).collect()
}

#[tokio::test]
async fn encrypts_and_decrypts_nip44_with_the_bunkers_key() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt"]).await;
    let friend = Keys::generate();

    // What the bunker encrypts to a friend, the friend can read, and the other way round.
    let sent = call(&s, &client, "nip44_encrypt", &friend.public_key(), "hello friend").await;
    let ciphertext = sent.result.expect("encrypted");
    assert_eq!(nip44::decrypt(friend.secret_key(), &s.bunker.public_key(), &ciphertext).unwrap(), "hello friend");
    let incoming = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "hello brand", nip44::Version::V2).unwrap();
    let read = call(&s, &client, "nip44_decrypt", &friend.public_key(), &incoming).await;
    assert_eq!(read.result.as_deref(), Some("hello brand"), "{:?}", read.error);

    // To itself, as NIP-51 private lists do.
    let own = call(&s, &client, "nip44_encrypt", &s.bunker.public_key(), "private list").await.result.unwrap();
    let back = call(&s, &client, "nip44_decrypt", &s.bunker.public_key(), &own).await;
    assert_eq!(back.result.as_deref(), Some("private list"));
}

#[tokio::test]
async fn encrypts_and_decrypts_nip04_with_the_bunkers_key() {
    let s = setup();
    let client = connected_with(&s, &["nip04_encrypt", "nip04_decrypt"]).await;
    let friend = Keys::generate();

    let sent = call(&s, &client, "nip04_encrypt", &friend.public_key(), "hello friend").await.result.expect("encrypted");
    assert_eq!(nip04::decrypt(friend.secret_key(), &s.bunker.public_key(), &sent).unwrap(), "hello friend");
    let incoming = nip04::encrypt(friend.secret_key(), &s.bunker.public_key(), "hello brand").unwrap();
    let read = call(&s, &client, "nip04_decrypt", &friend.public_key(), &incoming).await;
    assert_eq!(read.result.as_deref(), Some("hello brand"), "{:?}", read.error);
}

#[tokio::test]
async fn each_method_needs_its_own_permission_and_a_refusal_decrypts_and_records_nothing() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt"]).await;
    let friend = Keys::generate();
    let incoming = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "secret", nip44::Version::V2).unwrap();

    for method in ["nip44_decrypt", "nip04_encrypt", "nip04_decrypt"] {
        let refused = call(&s, &client, method, &friend.public_key(), &incoming).await;
        assert_eq!(refused.result, None);
        assert_eq!(refused.error.unwrap(), format!("Forbidden: this connection may not call {}", method));
    }
    assert!(decrypt_events(&s).is_empty());
    assert!(call(&s, &client, "nip44_encrypt", &friend.public_key(), "allowed").await.result.is_some());
}

#[tokio::test]
async fn the_client_request_narrows_the_methods_granted() {
    let s = setup();
    let perms: Vec<String> = std::iter::once(sign_permission(1)).chain(ENCRYPTION_METHODS.iter().map(|m| m.to_string())).collect();
    let secret = issue_perms(&s, &perms, 24);
    let client = Keys::generate();
    let mut params = connect_params(&s, &secret);
    params.push("nip44_encrypt,nip44_decrypt".to_string());
    connect(&s, &client, params).await;

    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.perms, vec!["nip44_encrypt".to_string(), "nip44_decrypt".to_string()]);
    let refused = call(&s, &client, "nip04_encrypt", &Keys::generate().public_key(), "x").await;
    assert_eq!(refused.error.as_deref(), Some("Forbidden: this connection may not call nip04_encrypt"));
}

#[tokio::test]
async fn refuses_missing_parameters_and_a_pubkey_that_is_not_hex() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt"]).await;
    let missing = s.handler.handle_request(request("nip44_encrypt", vec![Keys::generate().public_key().to_hex()]), client.public_key()).await;
    assert_eq!(missing.error.as_deref(), Some("Missing parameters: expected a pubkey and a payload"));
    let npub = Keys::generate().public_key().to_bech32().unwrap();
    let not_hex = s.handler.handle_request(request("nip44_decrypt", vec![npub, "x".into()]), client.public_key()).await;
    assert_eq!(not_hex.error.as_deref(), Some("Invalid pubkey"));
    assert!(decrypt_events(&s).is_empty());
}

#[tokio::test]
async fn refuses_a_nip46_app_key_as_the_peer_active_or_not() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt", "nip04_encrypt", "nip04_decrypt"]).await;
    let other_app = connected_with(&s, &[]).await;
    let gone_app = connected_with(&s, &[]).await;
    let gone = s.db.active_nip46_connection(&gone_app.public_key().to_hex()).unwrap().unwrap();
    s.db.revoke_nip46_connection(&gone.id, "logout", Utc::now()).unwrap();

    // What another app sent the bunker, encrypted to the bunker's key.
    let transport = nip44::encrypt(other_app.secret_key(), &s.bunker.public_key(), r#"{"id":"1","method":"sign_event","params":[]}"#, nip44::Version::V2).unwrap();
    for peer in [other_app.public_key(), gone_app.public_key(), client.public_key()] {
        for method in ENCRYPTION_METHODS {
            let refused = call(&s, &client, method, &peer, &transport).await;
            assert_eq!(refused.result, None);
            assert_eq!(refused.error.unwrap(), format!("Forbidden: {} is not allowed with a NIP-46 app key", method));
        }
    }
    assert!(decrypt_events(&s).is_empty());
}

/// Asserts every encryption method naming `peer` is refused for `client`, and nothing is decrypted.
async fn assert_refused_as_peer(s: &Setup, client: &Keys, peer: &Keys) {
    let transport = nip44::encrypt(peer.secret_key(), &s.bunker.public_key(), r#"{"id":"1","method":"connect","params":[]}"#, nip44::Version::V2).unwrap();
    for method in ENCRYPTION_METHODS {
        let refused = call(s, client, method, &peer.public_key(), &transport).await;
        assert_eq!(refused.result, None, "{}", method);
        assert_eq!(refused.error.unwrap(), format!("Forbidden: {} is not allowed with a NIP-46 app key", method));
    }
    assert!(decrypt_events(s).is_empty());
}

#[tokio::test]
async fn refuses_as_the_peer_an_app_whose_connect_was_refused() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt", "nip04_encrypt", "nip04_decrypt"]).await;
    let refused_app = Keys::generate();
    let secret = issue(&s, &[1], 24);
    let mut params = connect_params(&s, &secret);
    params.push("sign_event:4".to_string());
    assert!(connect(&s, &refused_app, params).await.error.is_some());
    assert!(!s.db.list_nip46_connections(None).unwrap().iter().any(|c| c.client_pubkey == refused_app.public_key().to_hex()), "it never connected");

    assert_refused_as_peer(&s, &client, &refused_app).await;
    // And its token is used up, so the right parameters do not connect it later either.
    assert_eq!(connect(&s, &Keys::generate(), connect_params(&s, &secret)).await.error.as_deref(), Some("This connection token has already been used"));
}

#[tokio::test]
async fn refuses_as_the_peer_a_key_that_sent_any_request_without_connecting() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt", "nip04_encrypt", "nip04_decrypt"]).await;
    let pinger = Keys::generate();
    assert_eq!(s.handler.handle_request(request("ping", vec![]), pinger.public_key()).await.error.as_deref(), Some(NOT_CONNECTED));
    let wrong_secret = Keys::generate();
    assert!(connect(&s, &wrong_secret, connect_params(&s, "wrong")).await.error.is_some());
    let elsewhere = Keys::generate();
    assert!(connect(&s, &elsewhere, vec![Keys::generate().public_key().to_hex(), "x".into()]).await.error.is_some());

    for peer in [&pinger, &wrong_secret, &elsewhere] {
        assert_refused_as_peer(&s, &client, peer).await;
    }
}

#[tokio::test]
async fn never_decrypts_a_nip46_message_even_from_a_key_the_bunker_has_not_seen() {
    let s = setup();
    let client = connected_with(&s, &["nip44_decrypt", "nip04_decrypt"]).await;
    // A connect the bunker never received, such as one sent while it was stopped.
    let unseen = Keys::generate();
    let connect = serde_json::json!({ "id": "1", "method": "connect", "params": [s.bunker.public_key().to_hex(), "a-secret"] }).to_string();
    let response = serde_json::json!({ "id": "2", "result": "ack" }).to_string();
    for plaintext in [&connect, &response] {
        let nip44_text = nip44::encrypt(unseen.secret_key(), &s.bunker.public_key(), plaintext, nip44::Version::V2).unwrap();
        let refused = call(&s, &client, "nip44_decrypt", &unseen.public_key(), &nip44_text).await;
        assert!(refused.result.is_none());
        assert_eq!(refused.error.as_deref(), Some("Forbidden: nip44_decrypt does not return NIP-46 messages"));
        let nip04_text = nip04::encrypt(unseen.secret_key(), &s.bunker.public_key(), plaintext).unwrap();
        let refused = call(&s, &client, "nip04_decrypt", &unseen.public_key(), &nip04_text).await;
        assert!(refused.result.is_none());
        assert!(!refused.error.unwrap_or_default().contains("a-secret"));
    }
    // Other JSON still decrypts.
    let other = r#"{"id":"3","kind":1}"#;
    let text = nip44::encrypt(unseen.secret_key(), &s.bunker.public_key(), other, nip44::Version::V2).unwrap();
    assert_eq!(call(&s, &client, "nip44_decrypt", &unseen.public_key(), &text).await.result.as_deref(), Some(other));
}

#[tokio::test]
async fn the_bunkers_own_key_and_a_key_that_never_sent_a_request_still_work_as_the_peer() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt", "nip44_decrypt", "nip04_encrypt", "nip04_decrypt"]).await;
    // Other keys have sent requests, which changes nothing for these.
    s.handler.handle_request(request("ping", vec![]), Keys::generate().public_key()).await;
    let friend = Keys::generate();

    let incoming = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "hello brand", nip44::Version::V2).unwrap();
    assert_eq!(call(&s, &client, "nip44_decrypt", &friend.public_key(), &incoming).await.result.as_deref(), Some("hello brand"));
    let incoming = nip04::encrypt(friend.secret_key(), &s.bunker.public_key(), "hello again").unwrap();
    assert_eq!(call(&s, &client, "nip04_decrypt", &friend.public_key(), &incoming).await.result.as_deref(), Some("hello again"));
    assert!(call(&s, &client, "nip04_encrypt", &friend.public_key(), "x").await.result.is_some());

    let own = call(&s, &client, "nip44_encrypt", &s.bunker.public_key(), "private list").await.result.unwrap();
    assert_eq!(call(&s, &client, "nip44_decrypt", &s.bunker.public_key(), &own).await.result.as_deref(), Some("private list"));
}

#[tokio::test]
async fn each_decrypt_is_recorded_with_member_connection_app_and_peer_and_no_content() {
    let s = setup();
    let client = connected_with(&s, &["nip44_decrypt", "nip04_decrypt"]).await;
    let friend = Keys::generate();
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();

    let nip44_text = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "first secret", nip44::Version::V2).unwrap();
    let nip04_text = nip04::encrypt(friend.secret_key(), &s.bunker.public_key(), "second secret").unwrap();
    assert!(call(&s, &client, "nip44_decrypt", &friend.public_key(), &nip44_text).await.result.is_some());
    assert!(call(&s, &client, "nip04_decrypt", &friend.public_key(), &nip04_text).await.result.is_some());
    // A payload that does not decrypt is still recorded: the event is written first.
    let failed = call(&s, &client, "nip44_decrypt", &friend.public_key(), "not a ciphertext").await;
    assert!(failed.error.unwrap().starts_with("Decryption error"));

    let events = decrypt_events(&s);
    assert_eq!(events.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(), vec!["nip44_decrypt", "nip04_decrypt", "nip44_decrypt"]);
    for event in &events {
        assert_eq!(event.member_pubkey.as_deref(), Some(s.member.public_key().to_hex().as_str()));
        assert_eq!(event.member_name.as_deref(), Some("Member"));
        assert_eq!(event.connection_id.as_deref(), Some(connection.id.as_str()));
        assert_eq!(event.token_id.as_deref(), Some(connection.token_id.as_str()));
        assert_eq!(event.client_pubkey.as_deref(), Some(client.public_key().to_hex().as_str()));
        assert_eq!(event.actor_pubkey, None);
        assert_eq!(event.detail.as_deref(), Some(format!("peer={}", friend.public_key().to_hex()).as_str()));
        let row = serde_json::to_string(event).unwrap();
        for content in ["first secret", "second secret", nip44_text.as_str(), nip04_text.as_str()] {
            assert!(!row.contains(content));
        }
    }
}

#[tokio::test]
async fn encrypts_are_not_recorded_and_use_is_touched() {
    let s = setup();
    let client = connected_with(&s, &["nip44_encrypt"]).await;
    assert!(call(&s, &client, "nip44_encrypt", &Keys::generate().public_key(), "x").await.result.is_some());
    assert!(decrypt_events(&s).is_empty());
    assert!(s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap().last_used_at.is_some());
}

#[tokio::test]
async fn a_removed_members_connection_cannot_decrypt() {
    let s = setup();
    let client = connected_with(&s, &["nip44_decrypt"]).await;
    s.db.add_team_member("Admin", &Keys::generate().public_key().to_hex(), Role::Administrator).unwrap();
    let member = s.db.find_member_by_pubkey(&s.member.public_key().to_hex()).unwrap().unwrap();
    s.db.remove_team_member(member.id).unwrap();
    let friend = Keys::generate();
    let incoming = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "x", nip44::Version::V2).unwrap();
    let refused = call(&s, &client, "nip44_decrypt", &friend.public_key(), &incoming).await;
    assert_eq!(refused.error.as_deref(), Some(NOT_CONNECTED));
    assert!(decrypt_events(&s).is_empty());
}

/// A client connected `ago` with a token whose connection lasts `lifetime_hours` (#98), redeemed
/// through the database at that time, as the handler would have then.
fn connected_ago(s: &Setup, lifetime_hours: Option<u32>, ago: Duration) -> (Keys, bunker::db::Nip46Connection) {
    let then = Utc::now() - ago;
    let secret = format!("secret-{}", uuid::Uuid::new_v4());
    let perms = vec![sign_permission(1), "nip44_encrypt".to_string()];
    s.db.create_nip46_token_with_lifetime(&hash_secret(&secret), &s.member.public_key().to_hex(), "admin", "test", &perms, then, then + Duration::hours(24), lifetime_hours).unwrap();
    let client = Keys::generate();
    let connection = s.db.redeem_nip46_token(&hash_secret(&secret), &client.public_key().to_hex(), None, &Default::default(), then).unwrap().unwrap();
    (client, connection)
}

fn expired_events(s: &Setup) -> Vec<bunker::audit::ExportRow> {
    s.db.audit_events().unwrap().into_iter().filter(|e| e.detail.as_deref() == Some("reason=expired")).collect()
}

#[tokio::test]
async fn a_connection_lasts_its_lifetime_from_when_it_connected() {
    let s = setup();
    let (client, connection) = connected_ago(&s, Some(2), Duration::minutes(30));
    let expires_at = connection.expires_at.expect("a lifetime");
    // Two hours after it connected, to the microsecond as stored.
    assert_eq!(expires_at, (connection.connected_at + Duration::hours(2)).trunc_subsecs(6));
    assert!(sign(&s, &client, Kind::TextNote).await.result.is_some());
    assert_eq!(s.handler.connection_count().await, 1);
}

#[tokio::test]
async fn an_expired_connection_is_refused_once_as_expired_then_as_not_connected() {
    let s = setup();
    let (client, connection) = connected_ago(&s, Some(1), Duration::hours(2));
    let friend = Keys::generate().public_key();

    // Refused before anything marks it: active connections exclude it, and the count too.
    assert!(s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().is_none());
    assert_eq!(s.handler.connection_count().await, 0);

    let first = sign(&s, &client, Kind::TextNote).await;
    assert_eq!(first.result, None);
    assert_eq!(first.error.as_deref(), Some(EXPIRED));
    let again = s.handler.handle_request(request("nip44_encrypt", vec![friend.to_hex(), "x".into()]), client.public_key()).await;
    assert_eq!(again.error.as_deref(), Some(NOT_CONNECTED));

    // Marked expired, at its expiry rather than when it was noticed, by no one, and recorded once.
    let ended = s.db.list_nip46_connections(None).unwrap().into_iter().find(|c| c.id == connection.id).unwrap();
    assert_eq!(ended.revoked_reason.as_deref(), Some("expired"));
    assert_eq!(ended.revoked_at, connection.expires_at);
    assert_eq!(ended.revoked_by, None);
    let events = expired_events(&s);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "connection_revoked");
    assert_eq!(events[0].actor_pubkey, None);
    assert_eq!(events[0].connection_id.as_deref(), Some(connection.id.as_str()));
    assert_eq!(events[0].member_pubkey.as_deref(), Some(s.member.public_key().to_hex().as_str()));
    assert_eq!(events[0].client_pubkey.as_deref(), Some(client.public_key().to_hex().as_str()));
}

#[tokio::test]
async fn the_sweep_ends_only_expired_connections() {
    let s = setup();
    let (_, expired) = connected_ago(&s, Some(1), Duration::hours(3));
    let (_, current) = connected_ago(&s, Some(24), Duration::hours(3));
    let (_, unlimited) = connected_ago(&s, None, Duration::days(400));

    let ended = bunker::nip46::expire_connections(&s.db);
    assert_eq!(ended.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec![expired.id.as_str()]);
    // Running it again ends nothing more, and records nothing more.
    assert!(bunker::nip46::expire_connections(&s.db).is_empty());
    assert_eq!(expired_events(&s).len(), 1);

    let active: Vec<String> = s.db.list_nip46_connections(None).unwrap().into_iter().filter(|c| c.revoked_at.is_none()).map(|c| c.id).collect();
    assert!(active.contains(&current.id) && active.contains(&unlimited.id));
    assert_eq!(active.len(), 2);
}

#[tokio::test]
async fn a_token_without_a_lifetime_connects_as_before() {
    let s = setup();
    let client = Keys::generate();
    let secret = issue(&s, &[1], 24);
    connect(&s, &client, connect_params(&s, &secret)).await;
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.expires_at, None);
    let tokens = s.db.list_nip46_tokens().unwrap();
    assert_eq!(tokens[0].connection_lifetime_hours, None);
    assert!(s.db.active_nip46_connection_at(&client.public_key().to_hex(), Utc::now() + Duration::days(3650)).unwrap().is_some());
}

#[tokio::test]
async fn an_app_that_reconnects_after_expiry_has_its_old_connection_marked_expired_not_replaced() {
    let s = setup();
    let (client, old) = connected_ago(&s, Some(1), Duration::hours(2));
    let secret = issue(&s, &[1], 24);
    let connected = connect(&s, &client, connect_params(&s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"));
    let ended = s.db.list_nip46_connections(None).unwrap().into_iter().find(|c| c.id == old.id).unwrap();
    assert_eq!(ended.revoked_reason.as_deref(), Some("expired"));
}

#[tokio::test]
async fn the_lifetime_and_expiry_are_in_the_audit_details() {
    let s = setup();
    let (_, connection) = connected_ago(&s, Some(5), Duration::minutes(1));
    let events = s.db.audit_events().unwrap();
    let issued = events.iter().find(|e| e.action == "token_issued").unwrap();
    assert!(issued.detail.as_deref().unwrap().ends_with(";connection_lifetime_hours=5"), "{:?}", issued.detail);
    let created = events.iter().find(|e| e.action == "connection_created").unwrap();
    let expiry = bunker::audit::db_time(connection.expires_at.unwrap());
    assert_eq!(created.detail.as_deref(), Some(format!("perms=sign_event:1,nip44_encrypt;expires_at={}", expiry).as_str()));
}

// Rate limits (#101).

/// A client connected through the handler with a token carrying `rate_limit`, allowed kind 1 and
/// every encryption method.
async fn connected_limited(s: &Setup, rate_limit: Option<RateLimit>) -> Keys {
    let secret = format!("secret-{}", uuid::Uuid::new_v4());
    let now = Utc::now();
    let perms: Vec<String> = std::iter::once(sign_permission(1)).chain(ENCRYPTION_METHODS.iter().map(|m| m.to_string())).collect();
    let options = TokenOptions { rate_limit, ..TokenOptions::default() };
    s.db.create_nip46_token_with(&hash_secret(&secret), &s.member.public_key().to_hex(), "admin", "test", &perms, now, now + Duration::hours(1), options).unwrap();
    let client = Keys::generate();
    let connected = connect(s, &client, connect_params(s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"), "{:?}", connected.error);
    client
}

/// One a minute with a burst of 2: the third request at once is refused, and nothing refills
/// during a test.
const TIGHT: RateLimit = RateLimit { per_minute: 1, burst: 2 };

fn rate_limited_events(s: &Setup) -> Vec<bunker::audit::ExportRow> {
    s.db.audit_events().unwrap().into_iter().filter(|e| e.action == "connection_rate_limited").collect()
}

#[tokio::test]
async fn signing_beyond_the_burst_is_refused_with_when_to_try_again_and_signs_nothing() {
    let s = setup();
    let client = connected_limited(&s, Some(TIGHT)).await;
    for _ in 0..2 {
        assert!(sign(&s, &client, Kind::TextNote).await.result.is_some());
    }
    let signatures = s.db.signature_count().unwrap();
    let refused = sign(&s, &client, Kind::TextNote).await;
    assert_eq!(refused.result, None);
    let error = refused.error.unwrap();
    assert!(error.starts_with("Rate limited: this connection may make 1 requests a minute (burst 2). Try again in "), "{}", error);
    assert!(error.ends_with(" s"), "{}", error);
    assert_eq!(s.db.signature_count().unwrap(), signatures, "nothing signed or logged");
    assert_eq!(s.handler.rate_limited_count(), 1);
}

#[tokio::test]
async fn a_decrypt_beyond_the_limit_is_refused_before_it_is_recorded() {
    let s = setup();
    let client = connected_limited(&s, Some(TIGHT)).await;
    let friend = Keys::generate();
    let incoming = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "secret", nip44::Version::V2).unwrap();
    for _ in 0..2 {
        assert!(call(&s, &client, "nip44_decrypt", &friend.public_key(), &incoming).await.result.is_some());
    }
    let refused = call(&s, &client, "nip44_decrypt", &friend.public_key(), &incoming).await;
    assert!(refused.error.unwrap().starts_with("Rate limited"));
    assert_eq!(decrypt_events(&s).len(), 2, "the refused decrypt left no decrypt event");
}

#[tokio::test]
async fn a_refusal_for_a_kind_not_granted_still_counts() {
    let s = setup();
    let client = connected_limited(&s, Some(TIGHT)).await;
    for _ in 0..2 {
        assert!(sign(&s, &client, Kind::Metadata).await.error.unwrap().starts_with("Forbidden"));
    }
    assert!(sign(&s, &client, Kind::Metadata).await.error.unwrap().starts_with("Rate limited"));
}

#[tokio::test]
async fn the_methods_that_do_not_use_the_key_still_answer_when_limited() {
    let s = setup();
    let client = connected_limited(&s, Some(TIGHT)).await;
    for _ in 0..3 {
        sign(&s, &client, Kind::TextNote).await;
    }
    for _ in 0..30 {
        let ping = s.handler.handle_request(request("ping", vec![]), client.public_key()).await;
        assert_eq!(ping.result.as_deref(), Some("pong"));
    }
    let key = s.handler.handle_request(request("get_public_key", vec![]), client.public_key()).await;
    assert_eq!(key.result, Some(s.bunker.public_key().to_hex()));
    let logout = s.handler.handle_request(request("logout", vec![]), client.public_key()).await;
    assert_eq!(logout.result.as_deref(), Some("ack"));
}

#[tokio::test]
async fn another_connection_is_unaffected() {
    let s = setup();
    let busy = connected_limited(&s, Some(TIGHT)).await;
    let quiet = connected_limited(&s, Some(TIGHT)).await;
    for _ in 0..5 {
        sign(&s, &busy, Kind::TextNote).await;
    }
    assert!(sign(&s, &busy, Kind::TextNote).await.error.unwrap().starts_with("Rate limited"));
    assert!(sign(&s, &quiet, Kind::TextNote).await.result.is_some());
}

#[tokio::test]
async fn a_connection_without_a_limit_gets_the_default() {
    let s = setup();
    let client = connected_limited(&s, None).await;
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.rate_limit, None);
    assert_eq!(connection.effective_rate_limit(), RateLimit::DEFAULT);
    // The default burst is 20. Refilling at one a second may add one more while these run.
    let mut allowed = 0;
    for _ in 0..25 {
        if sign(&s, &client, Kind::TextNote).await.result.is_some() {
            allowed += 1;
        }
    }
    assert!((20..=21).contains(&allowed), "{}", allowed);
    assert!(s.handler.rate_limited_count() >= 4);
}

#[tokio::test]
async fn the_connection_keeps_its_tokens_limit() {
    let s = setup();
    let client = connected_limited(&s, Some(RateLimit { per_minute: 30, burst: 10 })).await;
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    assert_eq!(connection.rate_limit, Some(RateLimit { per_minute: 30, burst: 10 }));
}

#[tokio::test]
async fn refusals_are_audited_once_a_minute_however_many_there_are() {
    let s = setup();
    let client = connected_limited(&s, Some(TIGHT)).await;
    for _ in 0..12 {
        sign(&s, &client, Kind::TextNote).await;
    }
    assert_eq!(s.handler.rate_limited_count(), 10);
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    let events = rate_limited_events(&s);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.connection_id.as_deref(), Some(connection.id.as_str()));
    assert_eq!(event.member_pubkey.as_deref(), Some(s.member.public_key().to_hex().as_str()));
    assert_eq!(event.client_pubkey.as_deref(), Some(client.public_key().to_hex().as_str()));
    assert_eq!(event.actor_pubkey, None);
    assert_eq!(event.detail.as_deref(), Some("rate_per_minute=1;burst=2"));
}

#[tokio::test]
async fn traffic_within_the_limit_is_unchanged() {
    let s = setup();
    let client = connected_limited(&s, Some(RateLimit { per_minute: 600, burst: 100 })).await;
    for _ in 0..50 {
        assert!(sign(&s, &client, Kind::TextNote).await.result.is_some());
    }
    assert_eq!(s.handler.rate_limited_count(), 0);
    assert!(rate_limited_events(&s).is_empty());
}

#[tokio::test]
async fn a_token_with_a_limit_records_it_when_issued_and_the_default_does_not() {
    let s = setup();
    connected_limited(&s, Some(TIGHT)).await;
    connected_limited(&s, Some(RateLimit::DEFAULT)).await;
    let issued: Vec<String> = s.db.audit_events().unwrap().into_iter().filter(|e| e.action == "token_issued").filter_map(|e| e.detail).collect();
    assert_eq!(issued.len(), 2);
    assert!(issued[0].ends_with(";rate_per_minute=1;rate_burst=2"), "{}", issued[0]);
    assert!(!issued[1].contains("rate_"), "{}", issued[1]);
}

// Approval before signing (#102).

/// A client connected through the handler with a token allowing kinds 1 and 7, of which
/// `approval` need approval.
async fn connected_gated(s: &Setup, approval: &[u16]) -> Keys {
    connected_gated_with(s, approval, None).await
}

async fn connected_gated_with(s: &Setup, approval: &[u16], rate_limit: Option<RateLimit>) -> Keys {
    let secret = format!("secret-{}", uuid::Uuid::new_v4());
    let now = Utc::now();
    let perms = vec![sign_permission(1), sign_permission(7)];
    let options = TokenOptions { approval_perms: approval.iter().map(|k| sign_permission(*k)).collect(), rate_limit, ..TokenOptions::default() };
    s.db.create_nip46_token_with(&hash_secret(&secret), &s.member.public_key().to_hex(), "admin", "test", &perms, now, now + Duration::hours(1), options).unwrap();
    let client = Keys::generate();
    let connected = connect(s, &client, connect_params(s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"), "{:?}", connected.error);
    client
}

fn approval_events(s: &Setup) -> Vec<bunker::audit::ExportRow> {
    s.db.audit_events().unwrap().into_iter().filter(|e| e.action.starts_with("approval_")).collect()
}

const ADMIN: &str = "aa00000000000000000000000000000000000000000000000000000000000001";

#[tokio::test]
async fn a_kind_that_needs_approval_is_held_and_not_signed() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    let held = sign(&s, &client, Kind::TextNote).await;
    assert_eq!(held.result.as_deref(), Some("auth_url"));
    assert_eq!(s.db.signature_count().unwrap(), 0);

    let pending = s.handler.pending_approvals(None);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind(), Some(1));
    assert_eq!(pending[0].event().unwrap().content, "hello");
    assert_eq!(pending[0].event().unwrap().pubkey, s.bunker.public_key(), "previewed as it will be signed");
    assert_eq!(held.error, Some(format!("/approvals/{}", pending[0].id)));
    assert_eq!(s.handler.approvals_pending(), 1);

    let events = approval_events(&s);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "approval_requested");
    assert_eq!(events[0].detail.as_deref(), Some(pending[0].audit_detail().as_str()));
    assert_eq!(events[0].actor_pubkey, None);
}

#[tokio::test]
async fn a_kind_that_does_not_need_approval_signs_at_once() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    assert!(sign(&s, &client, Kind::Reaction).await.result.unwrap().contains("\"sig\""));
    assert!(s.handler.pending_approvals(None).is_empty());
}

#[tokio::test]
async fn the_auth_challenge_points_at_the_console_when_its_address_is_known() {
    let s = setup();
    s.handler.configure_approvals(Duration::minutes(30), Some("https://bancwr.example".to_string()));
    let client = connected_gated(&s, &[1]).await;
    let unsigned = EventBuilder::new(Kind::TextNote, "x").build(client.public_key());
    let asked = request("sign_event", vec![serde_json::to_string(&unsigned).unwrap()]);
    let asked_id = asked.id.clone();
    let outcome = s.handler.handle(asked, client.public_key(), Scheme::Nip04).await;
    let Nip46Outcome::Held { pending_id, notice } = outcome else { panic!("held") };
    let notice = notice.expect("an auth challenge");
    assert_eq!(notice.id, asked_id);
    assert_eq!(notice.error, Some(format!("https://bancwr.example/approvals/{}", pending_id)));
    assert_eq!(s.handler.pending_approvals(None)[0].scheme, Scheme::Nip04, "answered later as it came");

    // Without the console's address, nothing is sent now.
    s.handler.configure_approvals(Duration::minutes(30), None);
    let outcome = s.handler.handle(request("sign_event", vec![serde_json::to_string(&unsigned).unwrap()]), client.public_key(), Scheme::Nip44).await;
    assert!(matches!(outcome, Nip46Outcome::Held { notice: None, .. }));
}

#[tokio::test]
async fn approving_signs_exactly_the_event_previewed_and_records_who() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    let pending = s.handler.pending_approvals(None).remove(0);

    let reply = s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), Some("Looks good")).await.unwrap();
    assert_eq!(reply.client_pubkey, client.public_key());
    assert_eq!(reply.response.id, pending.request_id);
    let event: Event = serde_json::from_str(reply.response.result.as_deref().expect("signed")).unwrap();
    assert_eq!(event.id.to_hex(), pending.binding());
    assert_eq!(event.pubkey, s.bunker.public_key());
    assert!(event.verify().is_ok());
    assert_eq!(s.db.signature_count().unwrap(), 1);
    assert!(s.handler.pending_approvals(None).is_empty());

    let approved = approval_events(&s).into_iter().find(|e| e.action == "approval_approved").unwrap();
    assert_eq!(approved.actor_pubkey.as_deref(), Some(ADMIN));
    assert_eq!(approved.detail, Some(format!("{};note=Looks good", pending.audit_detail())));
    // Decided once.
    assert!(matches!(s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await, Err(ApprovalError::NotFound)));
}

#[tokio::test]
async fn approving_another_event_than_the_one_waiting_is_refused_and_it_still_waits() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    let pending = s.handler.pending_approvals(None).remove(0);
    let other = EventId::all_zeros().to_hex();
    assert!(matches!(s.handler.approve(pending.id, &other, Some(ADMIN), None).await, Err(ApprovalError::EventMismatch)));
    assert_eq!(s.db.signature_count().unwrap(), 0);
    assert_eq!(s.handler.pending_approvals(None).len(), 1);
}

#[tokio::test]
async fn rejecting_signs_nothing_and_tells_the_app_with_the_note() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    let pending = s.handler.pending_approvals(None).remove(0);

    let reply = s.handler.reject(pending.id, Some(ADMIN), Some("Not on brand")).unwrap();
    assert_eq!(reply.response.result, None);
    assert_eq!(reply.response.error.as_deref(), Some("Rejected by an approver: Not on brand"));
    assert_eq!(s.db.signature_count().unwrap(), 0);
    let rejected = approval_events(&s).into_iter().find(|e| e.action == "approval_rejected").unwrap();
    assert_eq!(rejected.actor_pubkey.as_deref(), Some(ADMIN));
    assert_eq!(rejected.detail, Some(format!("{};note=Not on brand", pending.audit_detail())));
    assert!(matches!(s.handler.reject(pending.id, Some(ADMIN), None), Err(ApprovalError::NotFound)));
}

#[tokio::test]
async fn a_request_nobody_decides_times_out_and_signs_nothing() {
    let s = setup();
    s.handler.configure_approvals(Duration::minutes(10), None);
    let client = connected_gated(&s, &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    let pending = s.handler.pending_approvals(None).remove(0);

    assert!(s.handler.sweep_approvals(Utc::now() + Duration::minutes(9)).is_empty());
    let replies = s.handler.sweep_approvals(Utc::now() + Duration::minutes(11));
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].response.error.as_deref(), Some("Approval timed out after 10 minutes: nothing was signed"));
    assert_eq!(s.db.signature_count().unwrap(), 0);
    assert!(s.handler.pending_approvals(None).is_empty());
    let expired = approval_events(&s).into_iter().find(|e| e.action == "approval_expired").unwrap();
    assert_eq!(expired.actor_pubkey, None);
    assert_eq!(expired.detail, Some(format!("{};timeout_seconds=600", pending.audit_detail())));
}

#[tokio::test]
async fn a_request_whose_connection_ends_is_cancelled_by_the_sweep_and_by_approving() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    sign(&s, &client, Kind::TextNote).await;
    let connection = s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap();
    let first = s.handler.pending_approvals(None).remove(0);
    s.db.revoke_nip46_connection(&connection.id, "revoked", Utc::now()).unwrap();

    // Approving one finds the connection gone: cancelled, and the app told.
    let Err(ApprovalError::ConnectionEnded(reply)) = s.handler.approve(first.id, &first.binding(), Some(ADMIN), None).await else {
        panic!("cancelled")
    };
    assert_eq!(reply.response.error.as_deref(), Some("This connection ended: nothing was signed"));
    // The sweep cancels the other.
    let replies = s.handler.sweep_approvals(Utc::now());
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].response.error.as_deref(), Some("This connection ended: nothing was signed"));
    assert_eq!(s.db.signature_count().unwrap(), 0);
    let cancelled: Vec<_> = approval_events(&s).into_iter().filter(|e| e.action == "approval_cancelled").collect();
    assert_eq!(cancelled.len(), 2);
    assert!(cancelled.iter().all(|e| e.detail.as_deref().unwrap().ends_with(";reason=connection_ended")));
}

#[tokio::test]
async fn too_many_requests_waiting_for_one_connection_are_refused() {
    let s = setup();
    // A rate limit above the queue's bound, so the bound is what refuses.
    let gated = connected_gated_with(&s, &[1], Some(RateLimit { per_minute: 600, burst: 100 })).await;
    for _ in 0..bunker::approvals::MAX_PENDING_PER_CONNECTION {
        assert_eq!(sign(&s, &gated, Kind::TextNote).await.result.as_deref(), Some("auth_url"));
    }
    let refused = sign(&s, &gated, Kind::TextNote).await;
    assert_eq!(refused.error.as_deref(), Some("Too many requests are waiting for approval"));
    assert_eq!(s.handler.approvals_pending(), bunker::approvals::MAX_PENDING_PER_CONNECTION);
}

#[tokio::test]
async fn held_requests_count_against_the_rate_limit() {
    let s = setup();
    let gated = connected_gated_with(&s, &[1], Some(RateLimit { per_minute: 1, burst: 2 })).await;
    for _ in 0..2 {
        assert_eq!(sign(&s, &gated, Kind::TextNote).await.result.as_deref(), Some("auth_url"));
    }
    assert!(sign(&s, &gated, Kind::TextNote).await.error.unwrap().starts_with("Rate limited"));
    assert_eq!(s.handler.approvals_pending(), 2);
}

#[tokio::test]
async fn a_kind_not_granted_is_refused_rather_than_held() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    let refused = sign(&s, &client, Kind::Metadata).await;
    assert!(refused.error.unwrap().starts_with("Forbidden"));
    assert!(s.handler.pending_approvals(None).is_empty());
}

#[tokio::test]
async fn past_the_hourly_limit_of_new_senders_a_new_app_is_refused_and_a_known_one_answered() {
    use bunker::db::NEW_NIP46_SENDERS_PER_HOUR;
    let s = setup();
    let known = Keys::generate();
    let secret = issue(&s, &[1], 24);
    assert_eq!(connect(&s, &known, connect_params(&s, &secret)).await.result.as_deref(), Some("ack"));
    for _ in 1..NEW_NIP46_SENDERS_PER_HOUR {
        assert!(s.db.record_nip46_sender(&Keys::generate().public_key().to_hex(), Utc::now()).unwrap());
    }
    // A new key is refused before its request is handled: its token stays unused.
    let fresh = issue(&s, &[1], 24);
    let refused = connect(&s, &Keys::generate(), connect_params(&s, &fresh)).await;
    assert_eq!(refused.error.as_deref(), Some(TOO_MANY_NEW_SENDERS));
    assert_eq!(s.db.list_nip46_tokens().unwrap().iter().filter(|t| t.used_at.is_none()).count(), 1);
    // An app already known is still answered.
    assert!(sign(&s, &known, Kind::TextNote).await.result.unwrap().contains("\"sig\""));
}

// Holding ungranted requests for approval (#163, amendment 2 to the signing approval ADR).

/// A client connected through the handler with `ask_ungranted`, granted kind 1 and `perms`, with
/// `approval` needing approval, and a rate limit well above the queue's bounds.
async fn connected_asking(s: &Setup, perms: &[&str], approval: &[u16]) -> Keys {
    let secret = format!("secret-{}", uuid::Uuid::new_v4());
    let now = Utc::now();
    let perms: Vec<String> = std::iter::once(sign_permission(1)).chain(perms.iter().map(|p| p.to_string())).collect();
    let options = TokenOptions {
        approval_perms: approval.iter().map(|k| sign_permission(*k)).collect(),
        rate_limit: Some(RateLimit { per_minute: 600, burst: 100 }),
        ask_ungranted: true,
        ..TokenOptions::default()
    };
    s.db.create_nip46_token_with(&hash_secret(&secret), &s.member.public_key().to_hex(), "admin", "test", &perms, now, now + Duration::hours(1), options).unwrap();
    let client = Keys::generate();
    let connected = connect(s, &client, connect_params(s, &secret)).await;
    assert_eq!(connected.result.as_deref(), Some("ack"), "{:?}", connected.error);
    client
}

fn connection_of(s: &Setup, client: &Keys) -> bunker::db::Nip46Connection {
    s.db.active_nip46_connection(&client.public_key().to_hex()).unwrap().unwrap()
}

async fn crypto(s: &Setup, client: &Keys, method: &str, peer: &PublicKey, payload: &str) -> Nip46Response {
    s.handler.handle_request(request(method, vec![peer.to_hex(), payload.to_string()]), client.public_key()).await
}

async fn sign_login(s: &Setup, client: &Keys, u: Option<&str>) -> Nip46Response {
    let mut builder = EventBuilder::new(Kind::from(27235), "");
    if let Some(u) = u {
        builder = builder.tag(Tag::parse(["u", u]).unwrap());
    }
    let unsigned = builder.build(client.public_key());
    s.handler.handle_request(request("sign_event", vec![serde_json::to_string(&unsigned).unwrap()]), client.public_key()).await
}

#[tokio::test]
async fn without_ask_ungranted_an_ungranted_kind_or_method_is_refused_as_before() {
    let s = setup();
    let client = connected_gated(&s, &[]).await;
    assert!(!connection_of(&s, &client).ask_ungranted, "off by default");
    assert_eq!(sign(&s, &client, Kind::Metadata).await.error.as_deref(), Some("Forbidden: this connection may not sign kind 0"));
    // Refused for the permission before the peer is looked at, so nothing is learnt about it.
    let app_key = Keys::generate();
    s.db.record_nip46_sender(&app_key.public_key().to_hex(), Utc::now()).unwrap();
    for peer in [Keys::generate().public_key(), app_key.public_key()] {
        let refused = crypto(&s, &client, "nip44_encrypt", &peer, "hi").await;
        assert_eq!(refused.error.as_deref(), Some("Forbidden: this connection may not call nip44_encrypt"));
    }
    assert!(s.handler.pending_approvals(None).is_empty());
    assert!(approval_events(&s).is_empty());
}

#[tokio::test]
async fn with_ask_ungranted_an_ungranted_kind_is_held_and_signs_nothing() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    assert!(connection_of(&s, &client).ask_ungranted);
    let held = sign(&s, &client, Kind::Metadata).await;
    assert_eq!(held.result.as_deref(), Some("auth_url"));
    assert_eq!(s.db.signature_count().unwrap(), 0);

    let pending = s.handler.pending_approvals(None).remove(0);
    assert!(pending.ungranted);
    assert!(pending.grantable());
    assert_eq!(pending.kind(), Some(0));
    let requested = approval_events(&s).remove(0);
    assert_eq!(requested.action, "approval_requested");
    assert_eq!(requested.detail, Some(format!("request={};kind=0;event_id={};ungranted=true", pending.id, pending.binding())));
    // A granted kind still signs at once.
    assert!(sign(&s, &client, Kind::TextNote).await.result.unwrap().contains("\"sig\""));
}

#[tokio::test]
async fn approve_once_signs_only_that_request_and_the_next_is_held_again() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    sign(&s, &client, Kind::Metadata).await;
    let pending = s.handler.pending_approvals(None).remove(0);

    let reply = s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await.unwrap();
    let event: Event = serde_json::from_str(reply.response.result.as_deref().expect("signed")).unwrap();
    assert_eq!(event.kind, Kind::Metadata);
    assert_eq!(s.db.signature_count().unwrap(), 1);
    assert!(!connection_of(&s, &client).has_perm("sign_event:0"), "nothing granted");
    let approved = approval_events(&s).into_iter().find(|e| e.action == "approval_approved").unwrap();
    assert_eq!(approved.detail, Some(pending.audit_detail()));

    assert_eq!(sign(&s, &client, Kind::Metadata).await.result.as_deref(), Some("auth_url"), "held again");
    assert_eq!(s.handler.approvals_pending(), 1);
}

#[tokio::test]
async fn approve_always_grants_the_connection_only_and_settles_its_other_requests_for_that_kind() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    let other_app = connected_asking(&s, &[], &[]).await;
    for _ in 0..3 {
        sign(&s, &client, Kind::Metadata).await;
    }
    sign(&s, &client, Kind::ContactList).await;
    sign(&s, &other_app, Kind::Metadata).await;
    let connection = connection_of(&s, &client);
    let first = s.handler.pending_approvals(None).into_iter().find(|p| p.connection.id == connection.id && p.kind() == Some(0)).unwrap();

    let approved = s.handler.approve_with(first.id, &first.binding(), ApprovalScope::Always, Some(ADMIN), None).await.unwrap();
    assert_eq!(approved.reply.response.id, first.request_id);
    assert!(approved.reply.response.result.is_some());
    assert_eq!(approved.settled.len(), 2, "the connection's other kind 0 requests");
    assert!(approved.settled.iter().all(|r| r.response.result.as_deref().is_some_and(|e| e.contains("\"sig\""))));
    assert_eq!(s.db.signature_count().unwrap(), 3);

    // Only kind 0, only on this connection, and never on the token.
    let now = connection_of(&s, &client);
    assert!(now.has_perm("sign_event:0"));
    assert!(!now.has_perm("sign_event:3"));
    assert!(!connection_of(&s, &other_app).has_perm("sign_event:0"));
    let token = s.db.list_nip46_tokens().unwrap().into_iter().find(|t| t.id == now.token_id).unwrap();
    assert_eq!(token.perms, vec![sign_permission(1)]);
    let left: Vec<_> = s.handler.pending_approvals(None).iter().map(|p| (p.connection.id.clone(), p.kind())).collect();
    assert_eq!(left.len(), 2);
    assert!(left.contains(&(now.id.clone(), Some(3))));
    assert!(left.contains(&(connection_of(&s, &other_app).id, Some(0))));

    // Recorded: the grant first, with who, then the approval, then each request it settled.
    let events = s.db.audit_events().unwrap();
    let added: Vec<_> = events.iter().filter(|e| e.action == "connection_permission_added").collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].actor_pubkey.as_deref(), Some(ADMIN));
    assert_eq!(added[0].detail.as_deref(), Some("perm=sign_event:0"));
    assert_eq!(added[0].connection_id.as_deref(), Some(now.id.as_str()));
    let approvals: Vec<String> = events.iter().filter(|e| e.action == "approval_approved").filter_map(|e| e.detail.clone()).collect();
    assert_eq!(approvals.len(), 3);
    assert!(approvals.contains(&format!("{};scope=always", first.audit_detail())));
    assert_eq!(approvals.iter().filter(|d| d.ends_with(";ungranted=true;via=grant")).count(), 2);

    // Later requests for the kind sign at once.
    assert!(sign(&s, &client, Kind::Metadata).await.result.unwrap().contains("\"sig\""));
}

#[tokio::test]
async fn approve_always_is_refused_for_a_request_held_for_an_approval_kind() {
    let s = setup();
    let client = connected_asking(&s, &[], &[1]).await;
    sign(&s, &client, Kind::TextNote).await;
    let pending = s.handler.pending_approvals(None).remove(0);
    assert!(!pending.ungranted);
    assert!(!pending.grantable());
    let refused = s.handler.approve_with(pending.id, &pending.binding(), ApprovalScope::Always, Some(ADMIN), None).await;
    assert!(matches!(refused, Err(ApprovalError::NotGrantable)));
    assert_eq!(s.handler.approvals_pending(), 1, "still waiting");
}

#[test]
fn an_ungranted_login_may_be_held_only_for_another_site_while_the_console_is_known() {
    use bunker::nip46::ungranted_login_may_be_held as may;
    let console = Some("https://bancwr.example");
    assert!(may(Some("https://shop.example/api/login"), console));
    assert!(may(Some("https://bancwr.example:8443/x"), console), "another port");
    assert!(may(Some("http://bancwr.example/x"), console), "another scheme");
    assert!(may(Some("https://sub.bancwr.example/"), console), "another host");
    assert!(!may(Some("https://bancwr.example/api/auth/login"), console), "the console");
    assert!(!may(Some("https://BANCWR.example:443/"), console), "the console, written another way");
    assert!(!may(Some("https://shop.example/"), None), "no console address");
    assert!(!may(Some("https://shop.example/"), Some("not a url")), "no usable console address");
    assert!(!may(None, console), "no u tag");
    assert!(!may(Some("not a url"), console));
    assert!(!may(Some("ftp://shop.example/"), console));
    assert!(!may(Some(""), console));
}

#[tokio::test]
async fn an_ungranted_login_for_the_console_or_for_no_site_is_refused_and_never_held() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    // No console address: refused.
    assert!(sign_login(&s, &client, Some("https://shop.example/")).await.error.unwrap().starts_with("Forbidden"));
    s.handler.configure_approvals(Duration::minutes(30), Some("https://bancwr.example".to_string()));
    for u in [Some("https://bancwr.example/api/auth/login"), None, Some("nonsense")] {
        let refused = sign_login(&s, &client, u).await;
        assert!(refused.error.as_deref().unwrap().starts_with("Forbidden: this connection may not sign kind 27235"), "{:?}", u);
    }
    // Two u tags, one of them the console's: the bunker can't tell whose login it is.
    let unsigned = EventBuilder::new(Kind::from(27235), "")
        .tags([Tag::parse(["u", "https://shop.example/"]).unwrap(), Tag::parse(["u", "https://bancwr.example/api/auth/login"]).unwrap()])
        .build(client.public_key());
    let refused = s.handler.handle_request(request("sign_event", vec![serde_json::to_string(&unsigned).unwrap()]), client.public_key()).await;
    assert!(refused.error.unwrap().starts_with("Forbidden"));
    assert!(s.handler.pending_approvals(None).is_empty());
    assert!(approval_events(&s).is_empty());

    // Another site's login may be held, approved once, but never always.
    assert_eq!(sign_login(&s, &client, Some("https://shop.example/login")).await.result.as_deref(), Some("auth_url"));
    let pending = s.handler.pending_approvals(None).remove(0);
    assert!(!pending.grantable());
    assert!(matches!(
        s.handler.approve_with(pending.id, &pending.binding(), ApprovalScope::Always, Some(ADMIN), None).await,
        Err(ApprovalError::NotGrantable)
    ));
    assert!(s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await.unwrap().response.result.is_some());
    assert!(!connection_of(&s, &client).has_perm("sign_event:27235"));
}

#[tokio::test]
async fn an_ungranted_encryption_call_is_held_bound_to_its_digest_and_runs_once_approved() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    let friend = Keys::generate();
    let held = crypto(&s, &client, "nip44_encrypt", &friend.public_key(), "a secret plan").await;
    assert_eq!(held.result.as_deref(), Some("auth_url"));

    let pending = s.handler.pending_approvals(None).remove(0);
    assert_eq!((pending.method(), pending.kind()), ("nip44_encrypt", None));
    assert_eq!(pending.binding(), bunker::approvals::crypto_digest("nip44_encrypt", &friend.public_key(), "a secret plan"));
    // The audit log names the method and digest, never the payload.
    let requested = approval_events(&s).remove(0);
    assert_eq!(requested.detail, Some(format!("request={};method=nip44_encrypt;digest={};ungranted=true", pending.id, pending.binding())));
    let everything = format!("{:?}", s.db.audit_events().unwrap());
    assert!(!everything.contains("a secret plan"));

    // Another digest is refused, and it still waits.
    let wrong = bunker::approvals::crypto_digest("nip44_encrypt", &friend.public_key(), "something else");
    assert!(matches!(s.handler.approve(pending.id, &wrong, Some(ADMIN), None).await, Err(ApprovalError::DigestMismatch)));
    assert!(matches!(s.handler.approve(pending.id, &EventId::all_zeros().to_hex(), Some(ADMIN), None).await, Err(ApprovalError::DigestMismatch)));
    assert_eq!(s.handler.approvals_pending(), 1);

    let reply = s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await.unwrap();
    let ciphertext = reply.response.result.expect("encrypted");
    let plain = nip44::decrypt(friend.secret_key(), &s.bunker.public_key(), &ciphertext).unwrap();
    assert_eq!(plain, "a secret plan");
    assert!(!connection_of(&s, &client).has_perm("nip44_encrypt"));
}

#[tokio::test]
async fn an_approved_decrypt_is_recorded_and_approve_always_grants_the_method() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    let friend = Keys::generate();
    let first = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "one", nip44::Version::V2).unwrap();
    let second = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "two", nip44::Version::V2).unwrap();
    crypto(&s, &client, "nip44_decrypt", &friend.public_key(), &first).await;
    crypto(&s, &client, "nip44_decrypt", &friend.public_key(), &second).await;
    let pending = s.handler.pending_approvals(None).remove(0);

    let approved = s.handler.approve_with(pending.id, &pending.binding(), ApprovalScope::Always, Some(ADMIN), None).await.unwrap();
    assert_eq!(approved.reply.response.result.as_deref(), Some("one"));
    assert_eq!(approved.settled.len(), 1);
    assert_eq!(approved.settled[0].response.result.as_deref(), Some("two"));
    assert!(connection_of(&s, &client).has_perm("nip44_decrypt"));
    let decrypts = s.db.audit_events().unwrap().into_iter().filter(|e| e.action == "nip44_decrypt").count();
    assert_eq!(decrypts, 2, "each decrypt recorded");
    // Granted now: runs at once.
    let third = nip44::encrypt(friend.secret_key(), &s.bunker.public_key(), "three", nip44::Version::V2).unwrap();
    assert_eq!(crypto(&s, &client, "nip44_decrypt", &friend.public_key(), &third).await.result.as_deref(), Some("three"));
}

#[tokio::test]
async fn the_peer_check_refuses_before_holding_and_again_on_approval() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    // An app's key is refused before anything is held.
    let app_key = Keys::generate();
    s.db.record_nip46_sender(&app_key.public_key().to_hex(), Utc::now()).unwrap();
    let refused = crypto(&s, &client, "nip44_encrypt", &app_key.public_key(), "hi").await;
    assert_eq!(refused.error.as_deref(), Some("Forbidden: nip44_encrypt is not allowed with a NIP-46 app key"));
    assert!(s.handler.pending_approvals(None).is_empty());

    // A key that becomes an app's key while the request waits is refused on approval.
    let later = Keys::generate();
    assert_eq!(crypto(&s, &client, "nip44_encrypt", &later.public_key(), "hi").await.result.as_deref(), Some("auth_url"));
    let pending = s.handler.pending_approvals(None).remove(0);
    s.db.record_nip46_sender(&later.public_key().to_hex(), Utc::now()).unwrap();
    let Err(ApprovalError::PeerRefused(reply)) = s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await else {
        panic!("refused for its peer")
    };
    assert_eq!(reply.response.error.as_deref(), Some("Forbidden: nip44_encrypt is not allowed with a NIP-46 app key"));
    assert!(s.handler.pending_approvals(None).is_empty());
    let cancelled = approval_events(&s).into_iter().find(|e| e.action == "approval_cancelled").unwrap();
    assert!(cancelled.detail.unwrap().ends_with(";reason=peer_refused"));
}

#[tokio::test]
async fn a_held_encryption_call_says_nothing_was_encrypted_when_it_times_out_or_its_connection_ends() {
    let s = setup();
    s.handler.configure_approvals(Duration::minutes(10), None);
    let timed = connected_asking(&s, &[], &[]).await;
    let ended = connected_asking(&s, &[], &[]).await;
    crypto(&s, &timed, "nip04_encrypt", &Keys::generate().public_key(), "x").await;
    let replies = s.handler.sweep_approvals(Utc::now() + Duration::minutes(11));
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].response.error.as_deref(), Some("Approval timed out after 10 minutes: nothing was encrypted or decrypted"));

    crypto(&s, &ended, "nip04_decrypt", &Keys::generate().public_key(), "x").await;
    s.db.revoke_nip46_connection(&connection_of(&s, &ended).id, "revoked", Utc::now()).unwrap();
    let replies = s.handler.sweep_approvals(Utc::now());
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].response.error.as_deref(), Some("This connection ended: nothing was encrypted or decrypted"));
}

#[tokio::test]
async fn ungranted_requests_share_the_queue_bounds_with_approval_kinds() {
    let s = setup();
    let client = connected_asking(&s, &[], &[1]).await;
    let half = bunker::approvals::MAX_PENDING_PER_CONNECTION / 2;
    for _ in 0..half {
        assert_eq!(sign(&s, &client, Kind::TextNote).await.result.as_deref(), Some("auth_url"));
        assert_eq!(sign(&s, &client, Kind::Metadata).await.result.as_deref(), Some("auth_url"));
    }
    assert_eq!(sign(&s, &client, Kind::TextNote).await.error.as_deref(), Some("Too many requests are waiting for approval"));
    assert_eq!(crypto(&s, &client, "nip44_encrypt", &Keys::generate().public_key(), "x").await.error.as_deref(), Some("Too many requests are waiting for approval"));
}

#[tokio::test]
async fn ask_ungranted_is_recorded_on_the_token_and_connection_and_copied_to_the_connection() {
    let s = setup();
    connected_asking(&s, &[], &[]).await;
    let events = s.db.audit_events().unwrap();
    for action in ["token_issued", "connection_created"] {
        let detail = events.iter().find(|e| e.action == action).and_then(|e| e.detail.clone()).unwrap();
        assert!(detail.contains(";ask_ungranted=true"), "{}: {}", action, detail);
    }
    assert!(s.db.list_nip46_tokens().unwrap()[0].ask_ungranted);
    // A token without it records nothing about it.
    connected_gated(&s, &[]).await;
    let issued: Vec<String> = s.db.audit_events().unwrap().into_iter().filter(|e| e.action == "token_issued").filter_map(|e| e.detail).collect();
    assert_eq!(issued.iter().filter(|d| d.contains("ask_ungranted")).count(), 1);
}

/// A `sign_event` for kind 1 under `id`, for resending.
fn sign_request(client: &Keys, id: &str, content: &str) -> Nip46Request {
    let unsigned = EventBuilder::new(Kind::TextNote, content).build(client.public_key());
    Nip46Request { id: id.to_string(), method: "sign_event".to_string(), params: vec![serde_json::to_string(&unsigned).unwrap()] }
}

#[tokio::test]
async fn a_resent_request_is_held_once_and_answered_once() {
    let s = setup();
    s.handler.configure_approvals(Duration::minutes(30), Some("https://bancwr.example".to_string()));
    let client = connected_gated(&s, &[1]).await;
    let asked = sign_request(&client, "resent-1", "hello");
    let Nip46Outcome::Held { pending_id, notice: Some(_) } = s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await else { panic!("held") };

    // The app sends it again, as a fresh event: nothing more is held, recorded or sent.
    for _ in 0..2 {
        assert!(matches!(s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await, Nip46Outcome::AlreadyHeld { pending_id: p } if p == pending_id));
    }
    assert_eq!(s.handler.approvals_pending(), 1);
    assert_eq!(s.handler.pending_approvals(None).len(), 1, "listed once");
    assert_eq!(approval_events(&s).iter().filter(|e| e.action == "approval_requested").count(), 1);

    // Approving it signs once, with one answer under its request id.
    let pending = s.handler.pending_approvals(None).remove(0);
    let reply = s.handler.approve(pending.id, &pending.binding(), Some(ADMIN), None).await.unwrap();
    assert_eq!(reply.response.id, "resent-1");
    assert!(reply.response.result.is_some());
    assert_eq!(s.db.signature_count().unwrap(), 1);
    assert!(s.handler.pending_approvals(None).is_empty());
}

#[tokio::test]
async fn another_request_under_a_waiting_requests_id_is_refused_and_it_still_waits() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    s.handler.handle(sign_request(&client, "reused-1", "hello"), client.public_key(), Scheme::Nip44).await;
    let before = s.handler.pending_approvals(None).remove(0);

    let refused = s.handler.handle_request(sign_request(&client, "reused-1", "something else"), client.public_key()).await;
    assert_eq!(refused.id, "reused-1");
    assert_eq!(refused.error.as_deref(), Some(ALREADY_WAITING));
    assert_eq!(refused.result, None);

    let after = s.handler.pending_approvals(None);
    assert_eq!(after.len(), 1);
    assert_eq!((after[0].id, after[0].binding(), after[0].expires_at), (before.id, before.binding(), before.expires_at), "unchanged");
    assert_eq!(after[0].event().unwrap().content, "hello");
    assert_eq!(approval_events(&s).iter().filter(|e| e.action == "approval_requested").count(), 1);
    assert_eq!(s.db.signature_count().unwrap(), 0);
}

#[tokio::test]
async fn a_resent_ungranted_encryption_call_is_held_once() {
    let s = setup();
    let client = connected_asking(&s, &[], &[]).await;
    let friend = Keys::generate();
    let asked = Nip46Request { id: "crypto-1".to_string(), method: "nip44_encrypt".to_string(), params: vec![friend.public_key().to_hex(), "hi".to_string()] };
    assert!(matches!(s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await, Nip46Outcome::Held { .. }));
    assert!(matches!(s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await, Nip46Outcome::AlreadyHeld { .. }));
    assert_eq!(s.handler.approvals_pending(), 1);
    assert_eq!(approval_events(&s).iter().filter(|e| e.action == "approval_requested").count(), 1);

    let other = Nip46Request { params: vec![friend.public_key().to_hex(), "bye".to_string()], ..asked };
    assert_eq!(s.handler.handle_request(other, client.public_key()).await.error.as_deref(), Some(ALREADY_WAITING));
    assert_eq!(s.handler.approvals_pending(), 1);
}

#[tokio::test]
async fn a_request_resent_after_it_was_decided_is_a_new_request() {
    let s = setup();
    let client = connected_gated(&s, &[1]).await;
    let asked = sign_request(&client, "again-1", "hello");
    s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await;
    let first = s.handler.pending_approvals(None).remove(0);
    s.handler.reject(first.id, Some(ADMIN), None).unwrap();

    let Nip46Outcome::Held { pending_id, .. } = s.handler.handle(asked, client.public_key(), Scheme::Nip44).await else { panic!("held again") };
    assert_ne!(pending_id, first.id);
    assert_eq!(approval_events(&s).iter().filter(|e| e.action == "approval_requested").count(), 2);
}

#[tokio::test]
async fn a_resend_does_not_count_against_the_rate_limit() {
    let s = setup();
    let gated = connected_gated_with(&s, &[1], Some(TIGHT)).await;
    let asked = sign_request(&gated, "limited-1", "hello");
    assert!(matches!(s.handler.handle(asked.clone(), gated.public_key(), Scheme::Nip44).await, Nip46Outcome::Held { .. }));
    for _ in 0..3 {
        assert!(matches!(s.handler.handle(asked.clone(), gated.public_key(), Scheme::Nip44).await, Nip46Outcome::AlreadyHeld { .. }));
    }
    // The burst of 2 still has room for one more request.
    assert_eq!(sign(&s, &gated, Kind::TextNote).await.result.as_deref(), Some("auth_url"));
    assert_eq!(s.handler.approvals_pending(), 2);
}

/// A setup whose bunker signer the test can hold, so an approval can be stopped part-way: holding
/// its write lock makes `approve` wait to sign, after it has taken the request from the queue.
const PAUSED: std::time::Duration = std::time::Duration::from_secs(5);

fn pausable_setup() -> (Setup, Arc<RwLock<Signer>>) {
    let s = setup();
    let signer = Arc::new(RwLock::new(Signer::new(s.bunker.secret_key().clone())));
    let handler = Nip46Handler::new(signer.clone(), s.db.clone());
    (Setup { handler, ..s }, signer)
}

#[tokio::test]
async fn a_copy_arriving_while_its_request_is_approved_is_not_held_again() {
    let (s, signer) = pausable_setup();
    let client = connected_gated(&s, &[1]).await;
    let asked = sign_request(&client, "deciding-1", "hello");
    assert!(matches!(s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44).await, Nip46Outcome::Held { .. }));
    let pending = s.handler.pending_approvals(None).remove(0);

    // Signing waits on the lock, so the approval stops once it has taken the request.
    let binding = pending.binding();
    let held = signer.write().await;
    let (approved, ()) = tokio::join!(s.handler.approve(pending.id, &binding, Some(ADMIN), None), async {
        while s.handler.approvals_pending() != 0 {
            tokio::task::yield_now().await;
        }
        // The same request again, mid-decision: it is the request being decided. Were it taken for
        // a new request, its preview would wait on the signer this test holds, hence the timeout.
        let resent = tokio::time::timeout(PAUSED, s.handler.handle(asked.clone(), client.public_key(), Scheme::Nip44)).await.expect("held as a new request");
        assert!(matches!(resent, Nip46Outcome::AlreadyHeld { pending_id } if pending_id == pending.id), "{:?}", resent);
        // Another request under its id is refused.
        let other = tokio::time::timeout(PAUSED, s.handler.handle(sign_request(&client, "deciding-1", "something else"), client.public_key(), Scheme::Nip44)).await.expect("held as a new request");
        assert!(matches!(&other, Nip46Outcome::Reply(r) if r.error.as_deref() == Some(ALREADY_WAITING)), "{:?}", other);
        assert_eq!(s.handler.approvals_pending(), 0, "nothing new waits");
        drop(held);
    });

    let reply = approved.unwrap();
    assert_eq!(reply.response.id, "deciding-1");
    assert!(reply.response.result.is_some());
    assert_eq!(s.db.signature_count().unwrap(), 1, "signed once");
    assert!(s.handler.pending_approvals(None).is_empty());
    assert_eq!(approval_events(&s).iter().filter(|e| e.action == "approval_requested").count(), 1);

    // Once decided, the id is free: the same request again is a new one.
    assert!(matches!(s.handler.handle(asked, client.public_key(), Scheme::Nip44).await, Nip46Outcome::Held { .. }));
}
