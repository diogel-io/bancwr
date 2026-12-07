// Who may call /api/bunker/* (#25, #77, #143, #147), with BANCWR_PROXY_SECRET set. Every route is
// listed, not sampled, so a route added without a guard fails here.
#[path = "../common/mod.rs"]
mod common;

use bunker::registry::Role;
use nostr::prelude::*;
use reqwest::{Method, StatusCode};
use serde_json::Value;

/// Who may call each route (#77, #143, #147): `A`dministrator, `S`igner, a department lead (a
/// signer with a `lead` grant), and the service identity. Every guarded route is listed, so a route
/// added without a guard, or in the wrong group, fails.
struct Route {
    method: &'static str,
    path: &'static str,
    roles: &'static [Role],
    service: bool,
    /// A department lead gets past the department checks (#147), whatever the handler then
    /// answers for an identity they don't lead. True wherever a signer already may.
    lead: bool,
}

const A: Role = Role::Administrator;
const S: Role = Role::Signer;
/// Replaced with the administrator's own key, so the lookup finds someone.
const LOOKUP: &str = "/api/bunker/team/by-pubkey/{admin}";

const ROUTES: &[Route] = &[
    Route { method: "GET", path: "/api/bunker/status", roles: &[A, S], service: true, lead: true },
    Route { method: "GET", path: "/api/bunker/logs", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/logs/mine", roles: &[A, S], service: false, lead: true },
    Route { method: "GET", path: "/api/bunker/logs/export?format=csv&from=2026-06-01&to=2026-06-01", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/logs/retention", roles: &[A], service: false, lead: false },
    Route { method: "PUT", path: "/api/bunker/logs/retention", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/metrics", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/config", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/relays", roles: &[A], service: false, lead: false },
    Route { method: "PUT", path: "/api/bunker/relays", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: "/api/bunker/team", roles: &[A], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/team", roles: &[A], service: false, lead: true },
    Route { method: "DELETE", path: "/api/bunker/team/00000000-0000-4000-8000-000000000000", roles: &[A], service: false, lead: false },
    Route { method: "PATCH", path: "/api/bunker/team/00000000-0000-4000-8000-000000000000", roles: &[A], service: false, lead: false },
    Route { method: "GET", path: LOOKUP, roles: &[A], service: true, lead: false },
    Route { method: "GET", path: "/api/bunker/connections/tokens", roles: &[A, S], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/connections/tokens", roles: &[A, S], service: false, lead: true },
    Route { method: "DELETE", path: "/api/bunker/connections/tokens/no-such-token", roles: &[A, S], service: false, lead: true },
    // A member's own key (#138): every signer, always for themselves.
    Route { method: "POST", path: "/api/bunker/connections/own-tokens", roles: &[A, S], service: false, lead: true },
    Route { method: "GET", path: "/api/bunker/connections", roles: &[A, S], service: false, lead: true },
    Route { method: "DELETE", path: "/api/bunker/connections/no-such-connection", roles: &[A, S], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/connections/nostrconnect/preview", roles: &[A, S], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/connections/nostrconnect", roles: &[A, S], service: false, lead: true },
    Route { method: "GET", path: "/api/bunker/approvals", roles: &[A, S], service: false, lead: true },
    Route { method: "GET", path: "/api/bunker/identities", roles: &[A, S], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/identities", roles: &[A], service: false, lead: true },
    Route { method: "PATCH", path: "/api/bunker/identities/{admin}", roles: &[A], service: false, lead: true },
    Route { method: "DELETE", path: "/api/bunker/identities/{admin}", roles: &[A], service: false, lead: true },
    Route { method: "PUT", path: "/api/bunker/identities/{admin}/members/{admin}", roles: &[A], service: false, lead: true },
    Route { method: "DELETE", path: "/api/bunker/identities/{admin}/members/{admin}", roles: &[A], service: false, lead: true },
    // Signing an identity's profile, follows or relays in the console (#150).
    Route { method: "POST", path: "/api/bunker/identities/{admin}/sign", roles: &[A], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/approvals/00000000-0000-4000-8000-000000000000/approve", roles: &[A], service: false, lead: true },
    Route { method: "POST", path: "/api/bunker/approvals/00000000-0000-4000-8000-000000000000/reject", roles: &[A], service: false, lead: true },
];

fn path_of(app: &common::TestApp, route: &Route) -> String {
    route.path.replace("{admin}", &app.admin.public_key().to_hex())
}

fn all_routes(app: &common::TestApp) -> Vec<(Method, String)> {
    ROUTES.iter().map(|r| (r.method.parse().unwrap(), path_of(app, r))).collect()
}

/// A signed request for `route` as `identity`, with a valid body, so an allowed write is not
/// refused for its payload before the guard's decision can be seen.
fn request_for(app: &common::TestApp, route: &Route, identity: &str) -> common::ProxyRequest {
    let request = app.signed(route.method.parse().unwrap(), &path_of(app, route), identity);
    match (route.method, route.path) {
        ("POST", "/api/bunker/team") => request.json(&member_body()),
        ("POST", "/api/bunker/identities") => request.json(&serde_json::json!({ "label": "x" })),
        ("POST", path) if path.ends_with("/sign") => request.json(&serde_json::json!({
            "kind": 0, "created_at": chrono::Utc::now().timestamp(), "tags": [], "content": "{}"
        })),
        ("PATCH", path) if path.starts_with("/api/bunker/identities/") => request.json(&serde_json::json!({ "label": "x" })),
        ("PATCH", _) => request.json(&serde_json::json!({ "role": "signer" })),
        ("PUT", "/api/bunker/relays") => request.json(&serde_json::json!({ "relays": [] })),
        ("PUT", "/api/bunker/logs/retention") => request.json(&serde_json::json!({ "max_age_days": null, "max_rows": null })),
        ("POST", path) if path.ends_with("/approve") => request.json(&serde_json::json!({ "event_id": "00" })),
        ("POST", path) if path.ends_with("/reject") => request.json(&serde_json::json!({})),
        ("POST", path) if path.starts_with("/api/bunker/connections/nostrconnect") => request.json(&serde_json::json!({
            "uri": format!("nostrconnect://{}?relay=wss%3A%2F%2Frelay.example.com&secret=s", Keys::generate().public_key().to_hex()),
            "kinds": [1]
        })),
        ("POST", "/api/bunker/connections/tokens" | "/api/bunker/connections/own-tokens") => {
            request.json(&serde_json::json!({ "label": "x", "kinds": [1] }))
        }
        _ => request,
    }
}

async fn body(res: reqwest::Response) -> Value {
    res.json().await.unwrap_or(Value::Null)
}

/// A valid POST body, so an allowed POST is not refused for its payload.
fn member_body() -> Value {
    serde_json::json!({ "name": "New", "pubkey": Keys::generate().public_key().to_bech32().unwrap(), "role": "signer" })
}

#[tokio::test]
async fn every_api_route_is_401_without_a_signature() {
    let app = common::spawn(true).await;
    for (method, path) in all_routes(&app) {
        let res = app.unsigned(method.clone(), &path).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{} {}", method, path);
        let body = body(res).await;
        assert_eq!(body["error"], "not_authenticated", "{} {}", method, path);
        assert_eq!(body["reason"], "missing");
    }
}

/// #158: the proxy's credentials are read from headers only. A valid signature moved from the
/// headers into the query string, where proxy logs, history and `Referer` would keep it, is no
/// credential at all.
#[tokio::test]
async fn every_api_route_is_401_with_its_signature_in_the_query_string() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();
    for route in ROUTES {
        let mut request = request_for(&app, route, &admin).build();
        let credentials: Vec<(String, String)> = request
            .headers()
            .iter()
            .filter(|(name, _)| name.as_str().starts_with("x-bancwr-"))
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_string()))
            .collect();
        assert_eq!(credentials.len(), 4, "{} {}", route.method, route.path);
        for (name, _) in &credentials {
            request.headers_mut().remove(name.as_str());
        }
        request.url_mut().query_pairs_mut().extend_pairs(&credentials);

        let res = app.client.execute(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{} {}", route.method, route.path);
        let body = body(res).await;
        assert_eq!(body["error"], "not_authenticated", "{} {}", route.method, route.path);
        assert_eq!(body["reason"], "missing", "{} {}", route.method, route.path);
    }
}

#[tokio::test]
async fn a_signature_under_another_secret_or_for_another_request_is_401() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();
    let now = chrono::Utc::now().timestamp();

    let wrong_secret = app.signed_with(Method::GET, "/api/bunker/team", &admin, "not-the-secret-not-the-secret-000", now);
    assert_eq!(body(wrong_secret.send().await.unwrap()).await["reason"], "bad_signature");

    // Signed for GET /api/bunker/status, sent to /api/bunker/team.
    let mut moved = app.signed(Method::GET, "/api/bunker/status", &admin).build();
    *moved.url_mut() = format!("{}/api/bunker/team", app.address).parse().unwrap();
    let moved = app.client.execute(moved).await.unwrap();
    assert_eq!(moved.status(), StatusCode::UNAUTHORIZED);

    let stale = app.signed_with(Method::GET, "/api/bunker/team", &admin, common::SECRET, now - 31);
    assert_eq!(body(stale.send().await.unwrap()).await["reason"], "stale");

    let npub_identity = app.signed(Method::GET, "/api/bunker/team", &app.admin.public_key().to_bech32().unwrap());
    assert_eq!(body(npub_identity.send().await.unwrap()).await["reason"], "malformed");
}

#[tokio::test]
async fn an_unregistered_key_is_403_not_registered_with_its_npub() {
    let app = common::spawn(true).await;
    let stranger = Keys::generate();
    for (method, path) in all_routes(&app) {
        let res = app.signed(method.clone(), &path, &stranger.public_key().to_hex()).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{} {}", method, path);
        let body = body(res).await;
        assert_eq!(body["error"], "not_registered", "{} {}", method, path);
        assert_eq!(body["npub"], stranger.public_key().to_bech32().unwrap());
    }
}

/// The access matrix (#77, #147), every route for every role: an allowed caller gets past the guard
/// and the department checks (whatever the handler then answers), a refused one gets 403
/// `forbidden`. The lead leads a department of their own, not the one the paths name.
#[tokio::test]
async fn each_role_reaches_exactly_its_routes() {
    let app = common::spawn_with_identities(true, None, &[("Sales", Keys::generate())]).await;
    let sales = app.db.list_identities().unwrap().into_iter().find(|i| i.label == "Sales").unwrap().pubkey;
    for (name, role) in [("administrator", Some(A)), ("signer", Some(S)), ("lead", None)] {
        let member = match role {
            Some(A) => app.admin.public_key().to_hex(),
            Some(role) => app.register(role).public_key().to_hex(),
            None => {
                let lead = app.register(S).public_key().to_hex();
                app.db.grant_identity_as(Some(&sales), &lead, bunker::registry::DepartmentRole::Lead, None, chrono::Utc::now()).unwrap();
                lead
            }
        };
        for route in ROUTES {
            let res = request_for(&app, route, &member).send().await.unwrap();
            let status = res.status();
            let allowed = match role {
                Some(role) => route.roles.contains(&role),
                None => route.lead,
            };
            if allowed {
                // A refusal of this request's payload, such as `not_your_department`, is the
                // handler's answer: only `forbidden` refuses the route itself.
                let error = body(res).await["error"].clone();
                assert!(
                    status != StatusCode::UNAUTHORIZED && !(status == StatusCode::FORBIDDEN && error == "forbidden"),
                    "{} should reach {} {}, got {} {}",
                    name, route.method, route.path, status, error
                );
            } else {
                assert_eq!(status, StatusCode::FORBIDDEN, "{} on {} {}", name, route.method, route.path);
                assert_eq!(body(res).await["error"], "forbidden", "{} on {} {}", name, route.method, route.path);
            }
        }
    }
}

#[tokio::test]
async fn an_administrator_reaches_every_route() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();
    for route in ROUTES {
        let status = request_for(&app, route, &admin).send().await.unwrap().status();
        // DELETE or PATCH of an unknown id, or deciding an unknown approval, is 404 from the
        // handler, and a token or a nostrconnect:// connection with NIP-46 off is 409: either way the guard let it through.
        let expected = match route.method {
            "DELETE" | "PATCH" => StatusCode::NOT_FOUND,
            "POST" if route.path.contains("/approvals/") => StatusCode::NOT_FOUND,
            // The administrator's key is no identity: 404 from the handler.
            "PUT" if route.path.contains("/identities/") => StatusCode::NOT_FOUND,
            "POST" if route.path.ends_with("/sign") => StatusCode::NOT_FOUND,
            "POST" if route.path.ends_with("tokens") || route.path.ends_with("/nostrconnect") => StatusCode::CONFLICT,
            "POST" if route.path == "/api/bunker/identities" => StatusCode::CREATED,
            _ => StatusCode::OK,
        };
        assert_eq!(status, expected, "{} {}", route.method, route.path);
    }
}

#[tokio::test]
async fn the_service_identity_may_only_read_status_and_look_a_key_up() {
    let app = common::spawn(true).await;
    let service = bunker::proxy_auth::SERVICE_IDENTITY;
    for route in ROUTES {
        let res = request_for(&app, route, service).send().await.unwrap();
        if route.service {
            assert_eq!(res.status(), StatusCode::OK, "service on {} {}", route.method, route.path);
        } else {
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "service on {} {}", route.method, route.path);
        }
    }
    let lookup = LOOKUP.replace("{admin}", &app.admin.public_key().to_hex());
    let found = app.signed(Method::GET, &lookup, service).send().await.unwrap();
    assert_eq!(body(found).await["role"], "administrator");
}

#[tokio::test]
async fn a_signer_cannot_read_or_change_the_team() {
    // The team list and member profiles are the administrator's (#143).
    let app = common::spawn(true).await;
    let signer = app.register(S).public_key().to_hex();

    let team = app.signed(Method::GET, "/api/bunker/team", &signer).send().await.unwrap();
    assert_eq!(team.status(), StatusCode::FORBIDDEN);
    assert_eq!(body(team).await["error"], "forbidden");
    let lookup = LOOKUP.replace("{admin}", &app.admin.public_key().to_hex());
    assert_eq!(app.signed(Method::GET, &lookup, &signer).send().await.unwrap().status(), StatusCode::FORBIDDEN);

    let added = app.signed(Method::POST, "/api/bunker/team", &signer).json(&member_body()).send().await.unwrap();
    assert_eq!(added.status(), StatusCode::FORBIDDEN);
    let admin_id = app.db.find_member_by_pubkey(&app.admin.public_key().to_hex()).unwrap().unwrap().id;
    let removed = app.signed(Method::DELETE, &format!("/api/bunker/team/{}", admin_id), &signer).send().await.unwrap();
    assert_eq!(removed.status(), StatusCode::FORBIDDEN);
    let signer_id = app.db.find_member_by_pubkey(&signer).unwrap().unwrap().id;
    let promoted = app
        .signed(Method::PATCH, &format!("/api/bunker/team/{}", signer_id), &signer)
        .json(&serde_json::json!({ "role": "administrator" }))
        .send()
        .await
        .unwrap();
    assert_eq!(promoted.status(), StatusCode::FORBIDDEN, "a signer cannot promote themselves (#99)");
    assert_eq!(app.db.get_team_members().unwrap().len(), 2, "nothing changed");
    assert_eq!(app.db.find_member_by_pubkey(&signer).unwrap().unwrap().role(), Some(S));
}

#[tokio::test]
async fn a_demoted_administrator_loses_administration_on_the_next_request() {
    // The role is read from the registry on every request (T4), so a role changed through the
    // route (#99) applies at once.
    let app = common::spawn(true).await;
    let second_admin = app.register(Role::Administrator).public_key().to_hex();
    assert_eq!(app.signed(Method::GET, "/api/bunker/metrics", &second_admin).send().await.unwrap().status(), StatusCode::OK);

    let id = app.db.find_member_by_pubkey(&second_admin).unwrap().unwrap().id;
    let changed = app
        .signed(Method::PATCH, &format!("/api/bunker/team/{}", id), &app.admin.public_key().to_hex())
        .json(&serde_json::json!({ "role": "signer" }))
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), StatusCode::OK);

    let res = app.signed(Method::GET, "/api/bunker/metrics", &second_admin).send().await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(body(res).await["error"], "forbidden");
}

#[tokio::test]
async fn a_removed_member_loses_access_on_the_next_request() {
    let app = common::spawn(true).await;
    let second_admin = app.register(Role::Administrator);
    let key = second_admin.public_key().to_hex();
    assert_eq!(app.signed(Method::GET, "/api/bunker/team", &key).send().await.unwrap().status(), StatusCode::OK);

    let member = app.db.find_member_by_pubkey(&key).unwrap().unwrap();
    let removed = app.request(Method::DELETE, &format!("/api/bunker/team/{}", member.id)).send().await.unwrap();
    assert_eq!(removed.status(), StatusCode::OK);

    // No cached role: the very next request is refused.
    let res = app.signed(Method::GET, "/api/bunker/team", &key).send().await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(body(res).await["error"], "not_registered");
}

#[tokio::test]
async fn health_and_unknown_routes_need_no_credentials() {
    let app = common::spawn(true).await;
    assert_eq!(app.unsigned(Method::GET, "/health").send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(app.unsigned(Method::POST, "/sign").send().await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn there_are_no_cors_headers() {
    // Browsers only call the frontend's server; the bunker answers no cross-origin request.
    let app = common::spawn(true).await;
    let res = app
        .unsigned(Method::OPTIONS, "/api/bunker/status")
        .header("Origin", "https://evil.example")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert!(res.headers().get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn a_signed_request_is_accepted_once() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();

    let read = app.signed(Method::GET, "/api/bunker/team", &admin).build();
    assert_eq!(app.client.execute(read.try_clone().unwrap()).await.unwrap().status(), StatusCode::OK);
    let again = app.client.execute(read).await.unwrap();
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body(again).await["reason"], "replayed");

    // A write sent twice acts once.
    let before = app.db.get_team_members().unwrap().len();
    let add = app.signed(Method::POST, "/api/bunker/team", &admin).json(&member_body()).build();
    assert_eq!(app.client.execute(add.try_clone().unwrap()).await.unwrap().status(), StatusCode::OK);
    let again = app.client.execute(add).await.unwrap();
    assert_eq!(body(again).await["reason"], "replayed");
    assert_eq!(app.db.get_team_members().unwrap().len(), before + 1);

    // Each request the proxy signs has a fresh nonce, so identical requests in a row both pass.
    for _ in 0..2 {
        assert_eq!(app.signed(Method::GET, "/api/bunker/team", &admin).send().await.unwrap().status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn a_signature_does_not_carry_over_to_another_body() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();
    let intended = member_body();
    let substituted = serde_json::json!({ "name": "Intruder", "pubkey": Keys::generate().public_key().to_bech32().unwrap(), "role": "administrator" });

    let mut add = app.signed(Method::POST, "/api/bunker/team", &admin).json(&intended).build();
    *add.body_mut() = Some(serde_json::to_vec(&substituted).unwrap().into());
    let res = app.client.execute(add).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body(res).await["reason"], "bad_signature");
    assert_eq!(app.db.get_team_members().unwrap().len(), 1, "only the administrator");
}

#[tokio::test]
async fn a_body_over_the_limit_is_413() {
    let app = common::spawn(true).await;
    let admin = app.admin.public_key().to_hex();
    let huge = vec![b' '; bunker::proxy_auth::MAX_BODY_BYTES + 1];
    let res = app.signed(Method::POST, "/api/bunker/team", &admin).body(huge).send().await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body(res).await["error"], "payload_too_large");
}
