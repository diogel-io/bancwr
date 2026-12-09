//! The approval routes (#102), behind #25's guard:
//!
//! | Route | Who |
//! |-------|-----|
//! | `GET /api/bunker/approvals` | administrator and signer: administrators see all but those on another member's own key (#138), signers their own, and a lead also their department's (#147) |
//! | `POST /api/bunker/approvals/:id/approve` | administrator, and a lead of the department whose identity the connection signs as (#147); on a member's own key, its owner alone (#138) |
//! | `POST /api/bunker/approvals/:id/reject` | administrator, and a lead of that department (#147); on a member's own key, its owner alone (#138) |
//!
//! A request waiting for approval shows what will be signed: its kind, content, tags, `created_at`
//! and event id. Approving names that event id, so an approver approves exactly what they saw.
//!
//! A connection with `ask_ungranted` (#163) also holds what it isn't granted: a `sign_event`, shown
//! as above, or an encryption call, shown as its method, the other party and the payload, and
//! approved by naming its digest. Such a request may be approved once, or always (`scope`), which
//! adds its kind or method to the connection and settles the connection's other requests waiting
//! for it. Never always for kind 27235. A decrypt's result is never returned here.
//!
//! Who decides is amendment 1 to the signing approval ADR (departments ADR, #147): administrators,
//! and the leads of the department whose identity the connection signs as, their own requests
//! included. On an administrator only identity, administrators alone decide. Signers list their own
//! requests waiting, but don't decide them.
//!
//! On a member's own key (#138), amendment 3 to the signing approval ADR: its owner alone lists and
//! decides its held requests, their own apps' included. Administrators and leads neither list nor
//! decide them, and don't see their events.
use crate::approvals::{Held, Pending};
use crate::connections_api::{api_error, caller, ApiError};
use crate::nip46::{ApprovalError, ApprovalScope};
use crate::proxy_auth::Caller;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

/// How often requests that timed out, or whose connection ended, are answered.
pub const SWEEP_SECONDS: u64 = 15;

/// A request waiting for approval, as the console shows it.
#[derive(Serialize, Deserialize, Debug)]
pub struct ApprovalResponse {
    pub id: String,
    /// The member the connection is for (hex), and their name while they are in the vault.
    pub member_pubkey: String,
    pub member_name: Option<String>,
    pub connection_id: String,
    /// The app's NIP-46 key (hex), and the name it gave itself: never verified.
    pub client_pubkey: String,
    pub client_name: Option<String>,
    /// The identity it would be signed as (#103), hex. None: the primary.
    pub identity_pubkey: Option<String>,
    /// `sign_event`, or the encryption method (#163).
    pub method: String,
    /// Held because the connection isn't granted it (#163), not for an approval kind.
    pub ungranted: bool,
    /// Whether approve always may be chosen (#163): an ungranted request, other than kind 27235.
    pub can_approve_always: bool,
    /// The event that will be signed, as the app sent it, under the bunker's key. None for an
    /// encryption call.
    pub kind: Option<u16>,
    pub content: Option<String>,
    pub tags: Option<Vec<Vec<String>>>,
    /// Unix seconds, as the app set it.
    pub created_at: Option<u64>,
    pub event_id: Option<String>,
    /// An encryption call (#163): the other party (hex), the payload as the app sent it (an
    /// encrypt's plaintext, a decrypt's ciphertext) and the digest an approval names. None for a
    /// `sign_event`.
    pub peer_pubkey: Option<String>,
    pub payload: Option<String>,
    pub digest: Option<String>,
    pub requested_at: String,
    pub expires_at: String,
}

impl ApprovalResponse {
    fn of(pending: Pending, member_name: Option<String>) -> Self {
        let (kind, content, tags, created_at, event_id, peer_pubkey, payload, digest) = match &pending.held {
            Held::Sign { event, event_id } => (
                Some(event.kind.as_u16()),
                Some(event.content.clone()),
                Some(event.tags.iter().map(|tag| tag.as_slice().to_vec()).collect()),
                Some(event.created_at.as_u64()),
                Some(event_id.to_hex()),
                None,
                None,
                None,
            ),
            Held::Crypto { peer, payload, digest, .. } => (None, None, None, None, None, Some(peer.to_hex()), Some(payload.clone()), Some(digest.clone())),
        };
        Self {
            id: pending.id.to_string(),
            member_pubkey: pending.connection.for_pubkey.clone(),
            member_name,
            connection_id: pending.connection.id.clone(),
            client_pubkey: pending.connection.client_pubkey.clone(),
            client_name: pending.connection.client_name.clone(),
            identity_pubkey: pending.connection.identity_pubkey.clone(),
            method: pending.method().to_string(),
            ungranted: pending.ungranted,
            can_approve_always: pending.grantable(),
            kind,
            content,
            tags,
            created_at,
            event_id,
            peer_pubkey,
            payload,
            digest,
            requested_at: pending.requested_at.to_rfc3339(),
            expires_at: pending.expires_at.to_rfc3339(),
        }
    }
}

#[derive(Deserialize)]
pub struct ApproveRequest {
    /// The id of the event the approver was shown, for a `sign_event`.
    #[serde(default)]
    pub event_id: Option<String>,
    /// The digest of the encryption call the approver was shown (#163).
    #[serde(default)]
    pub digest: Option<String>,
    /// `once` (the default) or `always` (#163).
    #[serde(default)]
    pub scope: ApprovalScope,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct RejectRequest {
    #[serde(default)]
    pub note: Option<String>,
}

fn pending_id(id: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(id).map_err(|_| not_found())
}

fn not_found() -> ApiError {
    api_error(StatusCode::NOT_FOUND, "not_found", "No request with that id is waiting for approval.")
}

/// Requests waiting for approval, oldest first: an administrator sees all, anyone else their own,
/// and a lead also those that would sign as their department's identity (#147). Those on a member's
/// own key (#138) are its owner's alone: nobody else sees them, administrators included.
/// GET /api/bunker/approvals
pub async fn list_approvals(State(state): State<AppState>, who: Option<Extension<Caller>>) -> Result<Json<Vec<ApprovalResponse>>, ApiError> {
    let (pubkey, administrator) = caller(who);
    let mut pending = state.nip46_handler.pending_approvals(None);
    // A member's own key (#138): its owner's alone, administrators' and leads' views included.
    let mut owners = std::collections::HashMap::new();
    for request in &pending {
        if let Some(identity) = request.connection.identity_pubkey.as_deref() {
            if !owners.contains_key(identity) {
                let owner = state.db.identity_owner(Some(identity)).map_err(crate::connections_api::database_error)?;
                owners.insert(identity.to_string(), owner);
            }
        }
    }
    let owner_of = |request: &Pending| request.connection.identity_pubkey.as_deref().and_then(|identity| owners.get(identity).cloned().flatten());
    pending.retain(|request| owner_of(request).is_none_or(|owner| owner == pubkey));
    if !administrator {
        let led = state.db.led_identities(&pubkey).map_err(crate::connections_api::database_error)?;
        pending.retain(|request| {
            request.connection.for_pubkey == pubkey || led.iter().any(|key| key.as_str() == request.connection.identity_pubkey.as_deref().unwrap_or(""))
        });
    }
    let mut names = std::collections::HashMap::new();
    let mut listed = Vec::with_capacity(pending.len());
    for request in pending {
        let member = request.connection.for_pubkey.clone();
        if !names.contains_key(&member) {
            let name = state.db.find_member_by_pubkey(&member).ok().flatten().map(|m| m.name);
            names.insert(member.clone(), name);
        }
        listed.push(ApprovalResponse::of(request, names.get(&member).cloned().flatten()));
    }
    Ok(Json(listed))
}

/// Whether the caller may decide the waiting request `id` (#147): an administrator, or a lead of
/// the department whose identity its connection signs as, read from the database now. A request
/// on a member's own key (#138) is its owner's alone: anyone else is told nothing waits. The
/// request is looked up once, so every rule below reads the same request. Otherwise, anyone who
/// leads no department is a 403. A lead is refused someone else's request outside their
/// departments with a 404, as an unknown one is, and their own with a 403.
fn may_decide(state: &AppState, id: Uuid, pubkey: &str, administrator: bool) -> Result<(), ApiError> {
    let waiting = state.nip46_handler.pending_approval(id);
    if let Some(waiting) = &waiting {
        if let Some(owner) = state.db.identity_owner(waiting.connection.identity_pubkey.as_deref()).map_err(crate::connections_api::database_error)? {
            return if !pubkey.is_empty() && owner == pubkey { Ok(()) } else { Err(not_found()) };
        }
    }
    if administrator {
        // Nothing waits under this id, so there's nothing to decide. It may be in an owner's hands
        // and be put back if their decision fails; it's still theirs then.
        return waiting.map(|_| ()).ok_or_else(not_found);
    }
    let forbidden = || api_error(StatusCode::FORBIDDEN, "forbidden", "Only an administrator or a lead of this department can decide this request.");
    if !state.db.leads_any_department(pubkey).map_err(crate::connections_api::database_error)? {
        return Err(forbidden());
    }
    let waiting = waiting.ok_or_else(not_found)?;
    if state.db.may_lead(pubkey, waiting.connection.identity_pubkey.as_deref()).map_err(crate::connections_api::database_error)? {
        return Ok(());
    }
    if waiting.connection.for_pubkey == pubkey {
        return Err(forbidden());
    }
    Err(not_found())
}

/// Approve a waiting request: the bunker signs the event, or runs the encryption call, and sends
/// the answer to the app. With `scope` `always` (#163), it also adds the kind or method to the
/// connection and answers the connection's other requests waiting for it.
/// POST /api/bunker/approvals/:id/approve
pub async fn approve(
    State(state): State<AppState>,
    who: Option<Extension<Caller>>,
    Path(id): Path<String>,
    Json(request): Json<ApproveRequest>,
) -> Result<Json<Value>, ApiError> {
    let id = pending_id(&id)?;
    let (actor, administrator) = caller(who);
    let Some(binding) = request.event_id.as_deref().or(request.digest.as_deref()).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string) else {
        return Err(api_error(StatusCode::BAD_REQUEST, "invalid_request", "Name the event id, or the digest, of the request you were shown."));
    };
    may_decide(&state, id, &actor, administrator)?;
    match state.nip46_handler.approve_with(id, &binding, request.scope, crate::audit::actor(&actor), request.note.as_deref()).await {
        Ok(approved) => {
            let done = approved.reply.response.result.is_some();
            let settled = approved.settled.len();
            crate::relay::deliver(&state, approved.into_replies()).await;
            if done {
                Ok(Json(json!({ "success": true, "settled": settled })))
            } else {
                Err(api_error(StatusCode::INTERNAL_SERVER_ERROR, "signing_error", "The request could not be signed or run; the app was told."))
            }
        }
        Err(ApprovalError::NotFound) => Err(not_found()),
        Err(ApprovalError::EventMismatch) => {
            Err(api_error(StatusCode::CONFLICT, "event_changed", "That is not the event waiting for approval. Reload and check it again."))
        }
        Err(ApprovalError::DigestMismatch) => {
            Err(api_error(StatusCode::CONFLICT, "request_changed", "That is not the request waiting for approval. Reload and check it again."))
        }
        Err(ApprovalError::NotGrantable) => Err(api_error(
            StatusCode::BAD_REQUEST,
            "not_grantable",
            "Approve always is only for a request the app isn't granted, and never for a login (kind 27235). Approve it once instead.",
        )),
        Err(ApprovalError::ConnectionEnded(reply)) => {
            crate::relay::deliver(&state, vec![*reply]).await;
            Err(api_error(StatusCode::CONFLICT, "connection_ended", "The app's connection has ended, or may no longer ask for this, so nothing was run."))
        }
        Err(ApprovalError::PeerRefused(reply)) => {
            crate::relay::deliver(&state, vec![*reply]).await;
            Err(api_error(StatusCode::CONFLICT, "peer_refused", "The other party is now a NIP-46 app's key, so nothing was run; the app was told."))
        }
        Err(ApprovalError::Internal) => Err(api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error", "Database error")),
    }
}

/// Reject a waiting request: nothing is signed, and the app is told, with the note when given.
/// POST /api/bunker/approvals/:id/reject
pub async fn reject(
    State(state): State<AppState>,
    who: Option<Extension<Caller>>,
    Path(id): Path<String>,
    request: Option<Json<RejectRequest>>,
) -> Result<Json<Value>, ApiError> {
    let id = pending_id(&id)?;
    let (actor, administrator) = caller(who);
    may_decide(&state, id, &actor, administrator)?;
    let request = request.map(|Json(r)| r).unwrap_or_default();
    match state.nip46_handler.reject(id, crate::audit::actor(&actor), request.note.as_deref()) {
        Ok(reply) => {
            crate::relay::deliver(&state, vec![reply]).await;
            Ok(Json(json!({ "success": true })))
        }
        Err(ApprovalError::NotFound) => Err(not_found()),
        Err(_) => Err(api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error", "Database error")),
    }
}

/// Answers every request that timed out or whose connection ended (#102). Run every
/// `SWEEP_SECONDS` by `main.rs`.
pub async fn sweep(state: &AppState) {
    let replies = state.nip46_handler.sweep_approvals(Utc::now());
    crate::relay::deliver(state, replies).await;
}
