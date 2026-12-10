// A member's own key held by the bunker (#138, member key custody ADR, model A). The key is added
// at the command line with `--owner`, as `bunker import-key --add --owner` does; its owner signs in
// to the console with a different key, issues their own tokens for it, decides its held requests
// and removes it, and a standard NIP-46 client signs as it. Nobody else can use it: administrators
// and leads cannot issue a token on it, connect an app to it, grant it, rename it, sign as it,
// retire it, or see its held requests, connections and tokens, and another member cannot issue on
// it. The key never signs in (rule 10, T2), and a
// bunker whose only other identity is a member's own key behaves as a single-key bunker for
// everyone else.
#[path = "../common/mod.rs"]
mod common;
#[path = "../support/ports.rs"]
mod ports;

use bunker::approvals::Scheme;
use bunker::approvals_api::ApprovalResponse;
use bunker::audit::action;
use bunker::connections_api::{ConnectionResponse, IssueTokenResponse, TokenResponse};
use bunker::db::{AddIdentityRefusal, ClientMetadata, Database, NewIdentity, RetireOutcome, TokenOptions};
use bunker::identities_api::IdentityResponse;
use bunker::nip46::{Nip46Outcome, Nip46Request};
use bunker::registry::{DepartmentRole, Role};
use bunker::relay::RelayClient;
use nostr_connect::prelude::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;

async fn start_relay_client(app: &common::TestApp, relay: &str) {
    let client = RelayClient::new(vec![relay.to_string()], app.state.clone()).await.unwrap();
    tokio::spawn(async move {
        let _ = client.run().await;
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
}

fn hex(keys: &Keys) -> String {
    keys.public_key().to_hex()
}

/// A request as `caller`, with `body` when given.
async fn send(app: &common::TestApp, method: Method, path: &str, caller: &Keys, body: Option<Value>) -> reqwest::Response {
    let request = app.signed(method, path, &hex(caller));
    match body {
        Some(body) => request.json(&body),
        None => request,
    }
    .send()
    .await
    .unwrap()
}

/// `POST /api/bunker/connections/own-tokens` as `caller`.
async fn issue_own(app: &common::TestApp, caller: &Keys, body: Value) -> reqwest::Response {
    send(app, Method::POST, "/api/bunker/connections/own-tokens", caller, Some(body)).await
}

async fn error_of(res: reqwest::Response) -> (StatusCode, String) {
    let status = res.status();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    (status, body["error"].as_str().unwrap_or_default().to_string())
}

/// A bunker holding `personal` as the own key of the member who signs in with `console`.
async fn spawn_owned(relays: Option<Vec<String>>, others: &[(&str, Keys)], personal: &Keys, console: &Keys) -> common::TestApp {
    common::spawn_with_owned_identities(true, relays, others, &[("Gary", personal.clone(), console.clone())]).await
}

/// Connects an app with `token`'s secret, addressed to `identity`, through the handler.
async fn connect(app: &common::TestApp, token: &IssueTokenResponse, identity: &str) -> Keys {
    let secret = token.uri.split("secret=").nth(1).unwrap().to_string();
    let client = Keys::generate();
    let outcome = app
        .state
        .nip46_handler
        .handle_for(Nip46Request { id: "c".into(), method: "connect".into(), params: vec![identity.to_string(), secret] }, client.public_key(), Scheme::Nip44, Some(identity.to_string()))
        .await;
    match outcome {
        Nip46Outcome::Reply(response) => assert_eq!(response.result.as_deref(), Some("ack")),
        Nip46Outcome::Held { .. } | Nip46Outcome::AlreadyHeld { .. } => panic!("connect is never held"),
    }
    client
}

/// Has `client` ask to sign a kind 1 note as `identity`, which its token holds for approval.
async fn hold(app: &common::TestApp, client: &Keys, identity: &str) {
    let unsigned = EventBuilder::text_note("from my own key").build(PublicKey::from_hex(identity).unwrap());
    let outcome = app
        .state
        .nip46_handler
        .handle_for(
            Nip46Request { id: "s".into(), method: "sign_event".into(), params: vec![serde_json::to_string(&unsigned).unwrap()] },
            client.public_key(),
            Scheme::Nip44,
            Some(identity.to_string()),
        )
        .await;
    assert!(matches!(outcome, Nip46Outcome::Held { .. }), "held for approval");
}

#[tokio::test]
async fn the_owner_issues_a_token_for_their_own_key_and_an_app_signs_as_it_over_the_relay() {
    let relay = ports::run_mock_relay().await;
    let (personal, console) = (Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec![relay.url()]), &[], &personal, &console).await;
    start_relay_client(&app, &relay.url()).await;

    let res = issue_own(&app, &console, json!({ "label": "Primal on my phone", "kinds": [1], "identity": personal.public_key().to_bech32().unwrap() })).await;
    assert_eq!(res.status(), StatusCode::OK);
    let token: IssueTokenResponse = res.json().await.unwrap();
    assert!(token.uri.starts_with(&format!("bunker://{}?", hex(&personal))));
    assert_eq!(token.identity_pubkey, hex(&personal));
    assert_eq!(token.for_pubkey, hex(&console), "always for the caller");

    let client = NostrConnect::new(NostrConnectURI::parse(&token.uri).unwrap(), Keys::generate(), Duration::from_secs(10), None).unwrap();
    assert_eq!(client.get_public_key().await.unwrap(), personal.public_key());
    let note = client.sign_event(EventBuilder::text_note("from my own key").build(personal.public_key())).await.unwrap();
    assert_eq!(note.pubkey, personal.public_key());
    assert!(note.verify().is_ok());
    // Only the kinds granted.
    assert!(client.sign_event(EventBuilder::new(Kind::Reaction, "+").build(personal.public_key())).await.is_err());

    // The log and its export name the member's key as the identity, and the owner as the member.
    let logs: Vec<Value> = send(&app, Method::GET, "/api/bunker/logs", &app.admin, None).await.json().await.unwrap();
    let logged = logs.iter().find(|l| l["event_id"] == note.id.to_hex()).expect("logged");
    assert_eq!(logged["identity_pubkey"], hex(&personal));
    assert_eq!(logged["member_pubkey"], hex(&console));
    let day = chrono::Utc::now().format("%Y-%m-%d");
    let export = send(&app, Method::GET, &format!("/api/bunker/logs/export?format=csv&from={day}&to={day}"), &app.admin, None).await.text().await.unwrap();
    let row = export.lines().find(|line| line.contains(&note.id.to_hex())).expect("exported");
    assert!(row.contains(&hex(&personal)) && row.contains(&hex(&console)), "{}", row);
}

#[tokio::test]
async fn nobody_but_the_owner_can_issue_on_grant_rename_or_sign_as_a_members_own_key() {
    let (personal, console, brand) = (Keys::generate(), Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec!["wss://relay.example".into()]), &[("Brand", brand.clone())], &personal, &console).await;
    let identity = hex(&personal);
    let other = app.register(Role::Signer);
    // A lead of the brand's department.
    let lead = app.register(Role::Signer);
    app.db.grant_identity_as(Some(&hex(&brand)), &hex(&lead), DepartmentRole::Lead, None, chrono::Utc::now()).unwrap();

    // The administrators' route refuses it for everyone, the owner and administrators included.
    for (caller, for_pubkey) in [(&app.admin, hex(&console)), (&app.admin, hex(&app.admin)), (&console, hex(&console))] {
        let body = json!({ "for_pubkey": for_pubkey, "label": "not here", "kinds": [1], "identity": identity });
        let res = send(&app, Method::POST, "/api/bunker/connections/tokens", caller, Some(body)).await;
        assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
    }
    // The owners' route is only ever for the caller's own key.
    for caller in [&app.admin, &other, &lead] {
        let res = issue_own(&app, caller, json!({ "label": "not theirs", "kinds": [1], "identity": identity })).await;
        assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "not_your_identity".to_string()));
    }
    // And never for the bunker's own identities.
    let res = issue_own(&app, &console, json!({ "label": "brand", "kinds": [1] })).await;
    assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "not_your_identity".to_string()));
    let res = issue_own(&app, &console, json!({ "label": "brand", "kinds": [1], "identity": hex(&brand) })).await;
    assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "not_your_identity".to_string()));
    // A `for_pubkey` in the body never makes it for someone else.
    let res = issue_own(&app, &console, json!({ "for_pubkey": hex(&other), "label": "mine", "kinds": [1], "identity": identity })).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.json::<IssueTokenResponse>().await.unwrap().for_pubkey, hex(&console));

    // Granting, renaming, marking and signing from the console refuse it, for everyone who reaches
    // the routes. The owner, a plain signer, is refused at the door.
    let grant = format!("/api/bunker/identities/{}/members/{}", identity, hex(&other));
    let rename = format!("/api/bunker/identities/{}", identity);
    let sign = format!("/api/bunker/identities/{}/sign", identity);
    let template = json!({ "kind": 0, "created_at": chrono::Utc::now().timestamp(), "content": "{}", "tags": [] });
    for caller in [&app.admin, &lead] {
        assert_eq!(error_of(send(&app, Method::PUT, &grant, caller, None).await).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
        assert_eq!(error_of(send(&app, Method::DELETE, &grant, caller, None).await).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
        let res = send(&app, Method::PATCH, &rename, caller, Some(json!({ "label": "Mine now" }))).await;
        assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
        assert_eq!(error_of(send(&app, Method::POST, &sign, caller, Some(template.clone())).await).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
    }
    let res = send(&app, Method::PATCH, &rename, &app.admin, Some(json!({ "admin_only": true }))).await;
    assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
    assert_eq!(error_of(send(&app, Method::PUT, &grant, &console, None).await).await, (StatusCode::FORBIDDEN, "forbidden".to_string()));
    let res = send(&app, Method::PATCH, &rename, &console, Some(json!({ "label": "Mine" }))).await;
    assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "forbidden".to_string()));
    assert_eq!(error_of(send(&app, Method::POST, &sign, &console, Some(template.clone())).await).await, (StatusCode::FORBIDDEN, "forbidden".to_string()));
    assert_eq!(app.db.find_identity(&identity).unwrap().unwrap().label, "Gary", "nothing renamed");
    assert!(app.db.identity_members(Some(&identity)).unwrap().is_empty(), "nothing granted");

    // Naming it when a member is registered is refused too.
    let body = json!({ "name": "Olly", "pubkey": Keys::generate().public_key().to_hex(), "role": "signer", "identities": [identity] });
    assert_eq!(error_of(send(&app, Method::POST, "/api/bunker/team", &app.admin, Some(body)).await).await, (StatusCode::BAD_REQUEST, "owned_identity".to_string()));

    // Only its owner may use it.
    assert!(!app.db.may_use_identity(&hex(&app.admin), Some(&identity)).unwrap(), "administrators have no access");
    assert!(!app.db.may_use_identity(&hex(&other), Some(&identity)).unwrap());
    assert!(app.db.may_use_identity(&hex(&console), Some(&identity)).unwrap());

    // Administrators see that it exists and whose it is, and nothing else; other members don't see
    // it; its owner sees it with what removing it would revoke.
    let listed: Vec<IdentityResponse> = send(&app, Method::GET, "/api/bunker/identities", &app.admin, None).await.json().await.unwrap();
    let owned = listed.iter().find(|i| i.pubkey == identity).expect("listed for administrators");
    assert_eq!(owned.owner.as_deref(), Some(hex(&console).as_str()));
    assert!(owned.members.is_none() && owned.usage.is_none());
    for caller in [&other, &lead] {
        let seen: Vec<IdentityResponse> = send(&app, Method::GET, "/api/bunker/identities", caller, None).await.json().await.unwrap();
        assert!(seen.iter().all(|i| i.pubkey != identity));
    }
    let mine: Vec<IdentityResponse> = send(&app, Method::GET, "/api/bunker/identities", &console, None).await.json().await.unwrap();
    let mine = mine.iter().find(|i| i.pubkey == identity).expect("listed for its owner");
    assert_eq!(mine.usage.map(|u| u.tokens), Some(1));
}

#[tokio::test]
async fn a_members_own_key_leaves_a_single_key_bunker_working_as_before() {
    let (personal, console) = (Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec!["wss://relay.example".into()]), &[], &personal, &console).await;

    // Not "several identities", and grants don't start to matter: a signer needs no grant for the
    // primary, and an administrator issues for them as on a single-key bunker.
    assert!(!app.db.has_several_identities().unwrap());
    assert!(!app.db.grants_matter().unwrap());
    let signer = app.register(Role::Signer);
    assert!(app.db.may_use_identity(&hex(&signer), None).unwrap());
    let body = json!({ "for_pubkey": hex(&signer), "label": "brand app", "kinds": [1] });
    let res = send(&app, Method::POST, "/api/bunker/connections/tokens", &app.admin, Some(body)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.json::<IssueTokenResponse>().await.unwrap().identity_pubkey, hex(&app.bunker));
    // The owner still signs as the primary as before, on the usual route.
    let res = send(&app, Method::POST, "/api/bunker/connections/tokens", &console, Some(json!({ "label": "primary", "kinds": [1] }))).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_members_own_key_never_signs_in_or_becomes_a_member() {
    let (personal, console) = (Keys::generate(), Keys::generate());
    let app = spawn_owned(None, &[], &personal, &console).await;

    // The status lists it with the bunker's keys, which sign-in refuses (403 bunker_key).
    let status: Value = app.get("/api/bunker/status").send().await.unwrap().json().await.unwrap();
    assert_eq!(status["identities"], json!([hex(&app.bunker), hex(&personal)]));
    // And it can never be registered as a member.
    let body = json!({ "name": "Gary's own key", "pubkey": personal.public_key().to_bech32().unwrap(), "role": "signer" });
    assert_eq!(send(&app, Method::POST, "/api/bunker/team", &app.admin, Some(body)).await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn only_the_owner_lists_and_decides_requests_held_on_their_own_key() {
    let (personal, console, brand) = (Keys::generate(), Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec!["wss://relay.example".into()]), &[("Brand", brand.clone())], &personal, &console).await;
    let identity = hex(&personal);
    // The owner sets approval kinds on their own key, as a manager would on a department's.
    let res = issue_own(&app, &console, json!({ "label": "Bot", "kinds": [1], "approval_kinds": [1], "identity": identity })).await;
    assert_eq!(res.status(), StatusCode::OK);
    let token: IssueTokenResponse = res.json().await.unwrap();
    assert_eq!(token.approval_kinds, vec![1]);
    let client = connect(&app, &token, &identity).await;
    hold(&app, &client, &identity).await;

    // A lead of the brand's department.
    let lead = app.register(Role::Signer);
    app.db.grant_identity_as(Some(&hex(&brand)), &hex(&lead), DepartmentRole::Lead, None, chrono::Utc::now()).unwrap();

    // Administrators and leads don't see it, and can't decide it: nothing waits, as far as they
    // can tell.
    for caller in [&app.admin, &lead] {
        let all: Vec<ApprovalResponse> = send(&app, Method::GET, "/api/bunker/approvals", caller, None).await.json().await.unwrap();
        assert!(all.is_empty());
    }
    let mine: Vec<ApprovalResponse> = send(&app, Method::GET, "/api/bunker/approvals", &console, None).await.json().await.unwrap();
    assert_eq!(mine.len(), 1);
    let request = &mine[0];
    assert_eq!(request.identity_pubkey.as_deref(), Some(identity.as_str()));
    let approve = format!("/api/bunker/approvals/{}/approve", request.id);
    let reject = format!("/api/bunker/approvals/{}/reject", request.id);
    let other = app.register(Role::Signer);
    for caller in [&app.admin, &lead, &other] {
        let res = send(&app, Method::POST, &approve, caller, Some(json!({ "event_id": request.event_id }))).await;
        assert_eq!(error_of(res).await, (StatusCode::NOT_FOUND, "not_found".to_string()));
        assert_eq!(error_of(send(&app, Method::POST, &reject, caller, Some(json!({}))).await).await, (StatusCode::NOT_FOUND, "not_found".to_string()));
    }

    // A request the owner's decision has out of the queue is a 404 to anyone else, as any request
    // out of the queue is. The check that matters comes after: once a failed decision puts it
    // back, it waits again, and it is still nobody else's to decide because it is an owned key's.
    let id = uuid::Uuid::parse_str(&request.id).unwrap();
    let queue = app.state.nip46_handler.approval_queue();
    let (taken, deciding) = queue.take(id).expect("waiting");
    for caller in [&app.admin, &lead] {
        let res = send(&app, Method::POST, &approve, caller, Some(json!({ "event_id": request.event_id }))).await;
        assert_eq!(error_of(res).await, (StatusCode::NOT_FOUND, "not_found".to_string()), "while it is out");
    }
    queue.restore(taken).unwrap();
    drop(deciding);
    for caller in [&app.admin, &lead] {
        let res = send(&app, Method::POST, &approve, caller, Some(json!({ "event_id": request.event_id }))).await;
        assert_eq!(error_of(res).await, (StatusCode::NOT_FOUND, "not_found".to_string()), "once it is back");
        assert_eq!(error_of(send(&app, Method::POST, &reject, caller, Some(json!({}))).await).await, (StatusCode::NOT_FOUND, "not_found".to_string()));
    }

    // The owner approves their own app's request, which is recorded as their own.
    let res = send(&app, Method::POST, &approve, &console, Some(json!({ "event_id": request.event_id }))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let events = app.db.audit_events().unwrap();
    let approved = events.iter().find(|e| e.action == action::APPROVAL_APPROVED).expect("recorded");
    assert_eq!(approved.actor_pubkey.as_deref(), Some(hex(&console).as_str()));
    assert!(approved.detail.as_deref().unwrap_or_default().contains("self=true"));
}

/// A `nostrconnect://` code from a fresh app key, answered on `relay`.
fn nostrconnect_code(relay: &str) -> String {
    let encoded: String = relay.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{:02X}", b) }).collect();
    format!("nostrconnect://{}?relay={}&secret=s3cret", Keys::generate().public_key().to_hex(), encoded)
}

#[tokio::test]
async fn only_the_owner_connects_lists_and_revokes_apps_on_their_own_key() {
    let relay = ports::run_mock_relay().await;
    let (personal, console, brand) = (Keys::generate(), Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec![relay.url()]), &[("Brand", brand.clone())], &personal, &console).await;
    start_relay_client(&app, &relay.url()).await;
    let identity = hex(&personal);
    let other = app.register(Role::Signer);
    let lead = app.register(Role::Signer);
    app.db.grant_identity_as(Some(&hex(&brand)), &hex(&lead), DepartmentRole::Lead, None, chrono::Utc::now()).unwrap();
    let nostrconnect = "/api/bunker/connections/nostrconnect";

    // Nobody else connects an app to it from its code, administrators and leads included.
    for caller in [&app.admin, &other, &lead] {
        let body = json!({ "uri": nostrconnect_code(&relay.url()), "kinds": [1], "identity": identity });
        assert_eq!(error_of(send(&app, Method::POST, nostrconnect, caller, Some(body)).await).await, (StatusCode::FORBIDDEN, "not_your_identity".to_string()));
    }
    // Its owner connects only for themselves.
    let body = json!({ "uri": nostrconnect_code(&relay.url()), "for_pubkey": hex(&other), "kinds": [1], "identity": identity });
    assert_eq!(error_of(send(&app, Method::POST, nostrconnect, &console, Some(body)).await).await, (StatusCode::FORBIDDEN, "forbidden_member".to_string()));
    assert!(app.db.list_nip46_connections(None).unwrap().is_empty(), "nothing was made");
    let body = json!({ "uri": nostrconnect_code(&relay.url()), "kinds": [1], "identity": identity });
    let res = send(&app, Method::POST, nostrconnect, &console, Some(body)).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let connection: ConnectionResponse = res.json().await.unwrap();
    assert_eq!(connection.for_pubkey, hex(&console));
    let res = issue_own(&app, &console, json!({ "label": "Later", "kinds": [1], "identity": identity })).await;
    let token: IssueTokenResponse = res.json().await.unwrap();

    // Administrators and leads neither list nor revoke its connections and tokens: to them,
    // there are none.
    for caller in [&app.admin, &lead] {
        let connections: Vec<ConnectionResponse> = send(&app, Method::GET, "/api/bunker/connections", caller, None).await.json().await.unwrap();
        assert!(connections.iter().all(|c| c.id != connection.id));
        let tokens: Vec<TokenResponse> = send(&app, Method::GET, "/api/bunker/connections/tokens", caller, None).await.json().await.unwrap();
        assert!(tokens.iter().all(|t| t.id != token.id));
        let res = send(&app, Method::DELETE, &format!("/api/bunker/connections/{}", connection.id), caller, None).await;
        assert_eq!(error_of(res).await, (StatusCode::NOT_FOUND, "not_found".to_string()));
        let res = send(&app, Method::DELETE, &format!("/api/bunker/connections/tokens/{}", token.id), caller, None).await;
        assert_eq!(error_of(res).await, (StatusCode::NOT_FOUND, "not_found".to_string()));
    }
    assert!(app.db.active_nip46_connection(&connection.client_pubkey).unwrap().is_some(), "still connected");

    // Its owner sees and revokes both.
    let connections: Vec<ConnectionResponse> = send(&app, Method::GET, "/api/bunker/connections", &console, None).await.json().await.unwrap();
    assert!(connections.iter().any(|c| c.id == connection.id));
    let tokens: Vec<TokenResponse> = send(&app, Method::GET, "/api/bunker/connections/tokens", &console, None).await.json().await.unwrap();
    assert!(tokens.iter().any(|t| t.id == token.id));
    assert_eq!(send(&app, Method::DELETE, &format!("/api/bunker/connections/{}", connection.id), &console, None).await.status(), StatusCode::OK);
    assert_eq!(send(&app, Method::DELETE, &format!("/api/bunker/connections/tokens/{}", token.id), &console, None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn only_the_owner_removes_their_own_key_and_its_log_stays() {
    let (personal, console, brand) = (Keys::generate(), Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec!["wss://relay.example".into()]), &[("Brand", brand.clone())], &personal, &console).await;
    let identity = hex(&personal);
    let lead = app.register(Role::Signer);
    app.db.grant_identity_as(Some(&hex(&brand)), &hex(&lead), DepartmentRole::Lead, None, chrono::Utc::now()).unwrap();
    let other = app.register(Role::Signer);
    assert_eq!(issue_own(&app, &console, json!({ "label": "unused", "kinds": [1], "identity": identity })).await.status(), StatusCode::OK);

    let path = format!("/api/bunker/identities/{}", identity);
    for caller in [&app.admin, &lead] {
        assert_eq!(error_of(send(&app, Method::DELETE, &path, caller, None).await).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));
    }
    assert_eq!(error_of(send(&app, Method::DELETE, &path, &other, None).await).await, (StatusCode::FORBIDDEN, "forbidden".to_string()));
    assert!(app.state.keyring.is_identity(&identity).await, "still held");

    let res = send(&app, Method::DELETE, &path, &console, None).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["tokens_revoked"], 1);
    assert!(!app.state.keyring.is_identity(&identity).await, "no longer held");
    let removed = app.db.find_identity(&identity).unwrap().unwrap();
    assert!(removed.retired_at.is_some());
    assert!(!app.db.may_use_identity(&hex(&console), Some(&identity)).unwrap(), "nobody uses it now");
    let events = app.db.audit_events().unwrap();
    let retired = events.iter().find(|e| e.action == action::IDENTITY_RETIRED).expect("recorded");
    assert_eq!(retired.actor_pubkey.as_deref(), Some(hex(&console).as_str()));
    assert_eq!(retired.member_pubkey.as_deref(), Some(hex(&console).as_str()));
    assert!(retired.detail.as_deref().unwrap_or_default().ends_with(";owned=true"));
    // Gone: a second removal finds nothing.
    assert_eq!(send(&app, Method::DELETE, &path, &console, None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_removed_owner_leaves_their_key_usable_by_nobody_until_they_return() {
    let (personal, console) = (Keys::generate(), Keys::generate());
    let app = spawn_owned(Some(vec!["wss://relay.example".into()]), &[], &personal, &console).await;
    let identity = hex(&personal);
    assert_eq!(issue_own(&app, &console, json!({ "label": "before", "kinds": [1], "identity": identity })).await.status(), StatusCode::OK);

    // Administrators keep role management (T4): removing the owner revokes their tokens, keeps the
    // key, and gives the administrator nothing.
    let member = app.db.find_member_by_pubkey(&hex(&console)).unwrap().unwrap();
    assert_eq!(send(&app, Method::DELETE, &format!("/api/bunker/team/{}", member.id), &app.admin, None).await.status(), StatusCode::OK);
    assert!(app.db.list_nip46_tokens().unwrap().iter().all(|t| t.revoked_at.is_some()), "their tokens are revoked");
    assert!(app.db.find_identity(&identity).unwrap().unwrap().retired_at.is_none(), "the key stays");
    assert!(!app.db.may_use_identity(&hex(&app.admin), Some(&identity)).unwrap());
    let res = send(&app, Method::POST, "/api/bunker/connections/tokens", &app.admin, Some(json!({ "label": "x", "kinds": [1], "identity": identity }))).await;
    assert_eq!(error_of(res).await, (StatusCode::FORBIDDEN, "owned_identity".to_string()));

    // Back under the same console key, it is theirs again.
    app.db.add_team_member("Gary", &hex(&console), Role::Signer).unwrap();
    assert_eq!(issue_own(&app, &console, json!({ "label": "after", "kinds": [1], "identity": identity })).await.status(), StatusCode::OK);
}

#[test]
fn an_owner_must_be_a_member_who_can_sign_under_another_key() {
    let db = Database::new(":memory:").unwrap();
    let signer = Keys::generate();
    db.add_team_member("Sian", &hex(&signer), Role::Signer).unwrap();
    let now = chrono::Utc::now();
    let key = hex(&Keys::generate());
    fn owned(owner: &str) -> NewIdentity<'_> {
        NewIdentity { owner: Some(owner), ..Default::default() }
    }
    let nobody = hex(&Keys::generate());
    assert_eq!(db.add_identity_with(&key, "Nobody's key", "line", None, owned(&nobody), now).unwrap(), Err(AddIdentityRefusal::OwnerCannotSign));
    // The owner's own console key can never be the key held.
    assert_eq!(db.add_identity_with(&hex(&signer), "x", "line", None, owned(&hex(&signer)), now).unwrap(), Err(AddIdentityRefusal::IsAMember));
    // Never administrator only.
    assert!(db.add_identity_with(&key, "x", "line", None, NewIdentity { owner: Some(&hex(&signer)), admin_only: true, lead: None }, now).is_err());

    assert_eq!(db.add_identity_with(&key, "Sian's key", "line", None, owned(&hex(&signer)), now).unwrap(), Ok(()));
    let identity = db.find_identity(&key).unwrap().unwrap();
    assert_eq!(identity.owner_pubkey.as_deref(), Some(hex(&signer).as_str()));
    assert_eq!(db.identity_owner(Some(&key)).unwrap().as_deref(), Some(hex(&signer).as_str()));
    let events = db.audit_events().unwrap();
    let added = events.iter().find(|e| e.action == action::IDENTITY_ADDED).expect("recorded");
    assert_eq!(added.member_pubkey.as_deref(), Some(hex(&signer).as_str()));
    assert_eq!(added.detail.as_deref(), Some("label=Sian's key;owned=true"));
    assert!(added.actor_pubkey.is_none(), "added at the command line");
}

#[test]
fn the_bunkers_own_identities_have_no_owner_and_keep_working_as_before() {
    let db = Database::new(":memory:").unwrap();
    let now = chrono::Utc::now();
    let primary = hex(&Keys::generate());
    db.ensure_primary_identity(&primary, now).unwrap();
    let brand = hex(&Keys::generate());
    db.add_identity(&brand, "Brand", "line", now).unwrap().unwrap();
    for identity in db.list_identities().unwrap() {
        assert!(identity.owner_pubkey.is_none(), "{} has no owner", identity.label);
    }
    assert_eq!(db.identity_owner(Some(&brand)).unwrap(), None);
    assert_eq!(db.identity_owner(None).unwrap(), None);
    assert!(db.has_several_identities().unwrap());
    let admin = hex(&Keys::generate());
    db.add_team_member("Ada", &admin, Role::Administrator).unwrap();
    assert!(db.may_use_identity(&admin, Some(&brand)).unwrap(), "administrators use the bunker's own");
}

#[test]
fn the_operator_removes_a_members_own_key_with_no_console_actor() {
    let db = Database::new(":memory:").unwrap();
    let now = chrono::Utc::now();
    let owner = hex(&Keys::generate());
    db.add_team_member("Gary", &owner, Role::Signer).unwrap();
    let key = hex(&Keys::generate());
    db.add_identity_with(&key, "Gary's key", "line", None, NewIdentity { owner: Some(&owner), ..Default::default() }, now).unwrap().unwrap();
    // As `bunker remove-key --identity` does.
    assert_eq!(db.retire_identity(&key, None, now).unwrap(), RetireOutcome::Retired { connections: 0, tokens: 0 });
    assert!(db.stored_identities().unwrap().is_empty(), "its key is destroyed");
    assert!(!db.may_use_identity(&owner, Some(&key)).unwrap());
    let events = db.audit_events().unwrap();
    let retired = events.iter().find(|e| e.action == action::IDENTITY_RETIRED).expect("recorded");
    assert!(retired.actor_pubkey.is_none());
    assert_eq!(retired.member_pubkey.as_deref(), Some(owner.as_str()));
    assert!(retired.detail.as_deref().unwrap_or_default().ends_with(";owned=true"));
}

/// `bunker remove-key` with `args`, the environment cleared but for the database's path, run from
/// `dir`. A `.env` above `dir` may still be loaded, but it never overrides `DATABASE_PATH`, the
/// only variable the command reads.
fn remove_key(dir: &std::path::Path, db_path: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_bunker"))
        .arg("remove-key")
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("DATABASE_PATH", db_path)
        .output()
        .unwrap()
}

/// Gives `member` one unused token and one connected app on `identity`.
fn seed_usage(db: &Database, member: &str, identity: &str) {
    let now = chrono::Utc::now();
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let hash = bunker::nip46::hash_secret(&format!("secret-{}", hex(&Keys::generate())));
        let options = TokenOptions { identity_pubkey: Some(identity.to_string()), ..TokenOptions::default() };
        db.create_nip46_token_with(&hash, member, member, "x", &["sign_event:1".to_string()], now, now + chrono::Duration::hours(1), options).unwrap();
        hashes.push(hash);
    }
    db.redeem_nip46_token_for(&hashes[0], Some(identity), &hex(&Keys::generate()), None, &ClientMetadata::default(), now).unwrap().unwrap();
    assert_eq!(db.identity_usage(identity).unwrap(), (1, 1));
}

/// Everything a refused `remove-key` must leave as it was, for every identity, not only the one
/// named.
#[derive(Debug, PartialEq)]
struct Snapshot {
    identities: Vec<bunker::db::Identity>,
    key_files: Vec<(String, String)>,
    usage: Vec<(String, (usize, usize))>,
    grants: Vec<bool>,
    audit: Vec<bunker::audit::ExportRow>,
}

fn snapshot(db_path: &std::path::Path, members: &[(&str, &str)]) -> Snapshot {
    let db = Database::new(db_path.to_str().unwrap()).unwrap();
    let identities = db.list_identities().unwrap();
    let usage = identities.iter().map(|i| (i.pubkey.clone(), db.identity_usage(&i.pubkey).unwrap())).collect();
    Snapshot {
        key_files: db.stored_identities().unwrap().into_iter().map(|i| (i.pubkey, i.key_file)).collect(),
        usage,
        grants: members.iter().map(|(member, identity)| db.may_use_identity(member, Some(identity)).unwrap()).collect(),
        audit: db.audit_events().unwrap(),
        identities,
    }
}

#[test]
fn remove_key_refuses_anything_but_a_members_own_key_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bancwr.db");
    let now = chrono::Utc::now();
    let owner = hex(&Keys::generate());
    let signer = hex(&Keys::generate());
    let primary = Keys::generate();
    let brand = hex(&Keys::generate());
    let retired = hex(&Keys::generate());
    let personal = hex(&Keys::generate());
    {
        let db = Database::new(db_path.to_str().unwrap()).unwrap();
        db.ensure_primary_identity(&hex(&primary), now).unwrap();
        db.add_team_member("Gary", &owner, Role::Signer).unwrap();
        db.add_team_member("Sam", &signer, Role::Signer).unwrap();
        db.add_identity(&brand, "Brand", "brand.enc", now).unwrap().unwrap();
        assert!(db.grant_identity(Some(&brand), &signer, None, now).unwrap());
        seed_usage(&db, &signer, &brand);
        db.add_identity_with(&retired, "Gary's old key", "old.enc", None, NewIdentity { owner: Some(&owner), ..Default::default() }, now).unwrap().unwrap();
        assert!(matches!(db.retire_identity(&retired, None, now).unwrap(), RetireOutcome::Retired { .. }));
        // A live member's own key, so a loosened check that retires the wrong key shows up.
        db.add_identity_with(&personal, "Gary's key", "personal.enc", None, NewIdentity { owner: Some(&owner), ..Default::default() }, now).unwrap().unwrap();
        seed_usage(&db, &owner, &personal);
    }
    let members = [(signer.as_str(), brand.as_str()), (owner.as_str(), personal.as_str())];
    let before = snapshot(&db_path, &members);
    assert_eq!(before.identities.len(), 4);
    assert_eq!(before.grants, vec![true, true]);

    let primary_npub = primary.public_key().to_bech32().unwrap();
    let unknown = hex(&Keys::generate());
    let cases: [(&str, Vec<&str>, &str); 8] = [
        ("the primary, by npub", vec!["--identity", &primary_npub], "not a member's own key"),
        ("a brand identity, by hex", vec!["--identity", &brand], "not a member's own key"),
        ("a retired key", vec!["--identity", &retired], "was removed already"),
        ("an unknown key", vec!["--identity", &unknown], "no identity has that key"),
        ("no --identity", vec![], "name it with --identity"),
        ("--identity without a value", vec!["--identity"], "name it with --identity"),
        ("an npub that is not a key", vec!["--identity", "npub1notakey"], "name it with --identity"),
        ("hex that is not a key", vec!["--identity", "zz"], "name it with --identity"),
    ];
    for (case, args, message) in cases {
        let output = remove_key(dir.path(), &db_path, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{}: {}", case, stderr);
        assert!(stderr.contains(message), "{}: {}", case, stderr);
        assert!(output.stdout.is_empty(), "{}: {}", case, String::from_utf8_lossy(&output.stdout));
        assert_eq!(snapshot(&db_path, &members), before, "{} changed nothing", case);
    }
    let after = snapshot(&db_path, &members);
    let retirements = after.audit.iter().filter(|e| e.action == action::IDENTITY_RETIRED).count();
    assert_eq!(retirements, 1, "only the retirement seeded, none by remove-key");
}

#[test]
fn remove_key_removes_a_members_own_key_and_revokes_its_apps() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bancwr.db");
    let now = chrono::Utc::now();
    let owner = hex(&Keys::generate());
    let signer = hex(&Keys::generate());
    let brand = hex(&Keys::generate());
    let personal = Keys::generate();
    {
        let db = Database::new(db_path.to_str().unwrap()).unwrap();
        db.add_team_member("Gary", &owner, Role::Signer).unwrap();
        db.add_team_member("Sam", &signer, Role::Signer).unwrap();
        db.add_identity(&brand, "Brand", "brand.enc", now).unwrap().unwrap();
        assert!(db.grant_identity(Some(&brand), &signer, None, now).unwrap());
        seed_usage(&db, &signer, &brand);
        db.add_identity_with(&hex(&personal), "Gary's key", "personal.enc", None, NewIdentity { owner: Some(&owner), ..Default::default() }, now).unwrap().unwrap();
        seed_usage(&db, &owner, &hex(&personal));
    }

    let removed = remove_key(dir.path(), &db_path, &["--identity", &personal.public_key().to_bech32().unwrap()]);
    assert_eq!(removed.status.code(), Some(0), "{}", String::from_utf8_lossy(&removed.stderr));
    assert!(String::from_utf8_lossy(&removed.stdout).contains("Revoked 1 connected apps and 1 unused connection tokens."), "{}", String::from_utf8_lossy(&removed.stdout));

    let db = Database::new(db_path.to_str().unwrap()).unwrap();
    let key = hex(&personal);
    assert!(db.find_identity(&key).unwrap().unwrap().retired_at.is_some());
    assert!(db.stored_identities().unwrap().iter().all(|i| i.pubkey != key), "its key is destroyed");
    assert_eq!(db.identity_usage(&key).unwrap(), (0, 0));
    assert!(!db.may_use_identity(&owner, Some(&key)).unwrap());
    let events = db.audit_events().unwrap();
    let retired: Vec<_> = events.iter().filter(|e| e.action == action::IDENTITY_RETIRED).collect();
    assert_eq!(retired.len(), 1);
    assert!(retired[0].actor_pubkey.is_none(), "no console actor");
    assert_eq!(retired[0].member_pubkey.as_deref(), Some(owner.as_str()));
    assert!(retired[0].detail.as_deref().unwrap_or_default().ends_with(";owned=true"));

    // The bunker's own identity is untouched.
    assert!(db.find_identity(&brand).unwrap().unwrap().retired_at.is_none());
    assert!(db.stored_identities().unwrap().iter().any(|i| i.pubkey == brand && i.key_file == "brand.enc"));
    assert_eq!(db.identity_usage(&brand).unwrap(), (1, 1));
    assert!(db.may_use_identity(&signer, Some(&brand)).unwrap());
}
