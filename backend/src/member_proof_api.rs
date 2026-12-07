//! The routes that start and end a member's bunker session (#151, see `member_proof`).
//!
//! - `POST /api/bunker/auth/challenge` and `POST /api/bunker/auth/proof` are the service
//!   identity's: the console calls them before the member has a session here.
//! - `POST /api/bunker/auth/logout` is the member's own, with their session, which it ends.
//!
//! With member proof off, the first 2 answer 404 `member_proof_off` and logout does nothing. They
//! are on the locked router too (#94), so an administrator can still sign in to read why a bunker
//! is locked.

use std::sync::Arc;

use axum::{extract::State, http::HeaderMap, http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{error, info};

use crate::db::Database;
use crate::member_proof::{MemberProof, SESSION_HEADER};
use crate::registry::npub;
use crate::server::LockedState;
use crate::state::AppState;

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn refuse(status: StatusCode, body: Value) -> (StatusCode, Json<Value>) {
    (status, Json(body))
}

fn not_enabled() -> (StatusCode, Json<Value>) {
    refuse(StatusCode::NOT_FOUND, json!({ "error": "member_proof_off" }))
}

fn database_error(e: anyhow::Error) -> (StatusCode, Json<Value>) {
    error!("Member proof: {}", e);
    refuse(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": "database_error" }))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn challenge_for(proof: Option<&Arc<MemberProof>>) -> ApiResult {
    let proof = proof.ok_or_else(not_enabled)?;
    let challenge = proof
        .issue_challenge(now())
        .map_err(|_| refuse(StatusCode::TOO_MANY_REQUESTS, json!({ "error": "too_many_challenges" })))?;
    Ok(Json(json!({ "challenge": challenge })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProofRequest {
    /// The `Authorization` header the console received, `Nostr <base64 event>`.
    authorization: String,
    /// The exact sign-in body the console received: its SHA-256 is the event's `payload` tag.
    body: String,
}

/// Checks the sign-in and starts a session. `held` is every key this bunker holds as an identity,
/// none of which may sign in (rule 10).
fn proof_for(proof: Option<&Arc<MemberProof>>, db: &Database, held: &[String], request: ProofRequest) -> ApiResult {
    let proof = proof.ok_or_else(not_enabled)?;
    let now = now();
    let pubkey = proof
        .verify(&request.authorization, &request.body, now)
        .map_err(|e| refuse(StatusCode::UNAUTHORIZED, json!({ "error": "not_authenticated", "reason": e.reason() })))?;

    let identities = db.list_identities().map_err(database_error)?;
    if held.contains(&pubkey) || identities.iter().any(|i| i.pubkey == pubkey) {
        return Err(refuse(StatusCode::FORBIDDEN, json!({ "error": "forbidden", "reason": "bunker_key" })));
    }
    let Some(member) = db.find_member_by_pubkey(&pubkey).map_err(database_error)? else {
        return Err(refuse(StatusCode::FORBIDDEN, json!({ "error": "not_registered", "npub": npub(&pubkey) })));
    };

    let (session, expires_at) = proof.start_session(&pubkey, now).map_err(database_error)?;
    info!("Started a bunker session for {} from their own sign-in", npub(&pubkey).unwrap_or_default());
    Ok(Json(json!({ "session": session, "expires_at": expires_at, "pubkey": pubkey, "role": member.role })))
}

fn logout_for(proof: Option<&Arc<MemberProof>>, headers: &HeaderMap) -> ApiResult {
    let ended = match (proof, headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok())) {
        (Some(proof), Some(token)) => proof.end_session(token).map_err(database_error)?,
        _ => false,
    };
    Ok(Json(json!({ "ended": ended })))
}

/// POST /api/bunker/auth/challenge: a single-use challenge for the next sign-in, for 300 s.
/// 429 `too_many_challenges` past `MAX_CHALLENGES` waiting.
pub async fn challenge(State(state): State<AppState>) -> ApiResult {
    challenge_for(state.member_proof.as_ref())
}

/// POST /api/bunker/auth/proof: checks the member's NIP-98 sign-in and starts a session on this
/// bunker. 401 for an event that fails a rule or carries none of this bunker's live challenges;
/// 403 `bunker_key` for one of this bunker's identities (rule 10); 403 `not_registered` for a key
/// not in this bunker's team (rule 11).
pub async fn proof(State(state): State<AppState>, Json(request): Json<ProofRequest>) -> ApiResult {
    let held: Vec<String> = state.keyring.public_keys().await.iter().map(|key| key.to_hex()).collect();
    proof_for(state.member_proof.as_ref(), &state.db, &held, request)
}

/// POST /api/bunker/auth/logout: ends the caller's own bunker session, the one their request
/// carries. `{"ended": false}` when there was none.
pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult {
    logout_for(state.member_proof.as_ref(), &headers)
}

pub async fn locked_challenge(State(state): State<LockedState>) -> ApiResult {
    challenge_for(state.member_proof.as_ref())
}

pub async fn locked_proof(State(state): State<LockedState>, Json(request): Json<ProofRequest>) -> ApiResult {
    proof_for(state.member_proof.as_ref(), &state.db, &[], request)
}

pub async fn locked_logout(State(state): State<LockedState>, headers: HeaderMap) -> ApiResult {
    logout_for(state.member_proof.as_ref(), &headers)
}
