//! Requests held for an administrator's approval before signing (#102).
//!
//! A token may mark some of its kinds as needing approval. A `sign_event` for one of them is not
//! signed. A token may also carry `ask_ungranted` (#163): then a `sign_event` for a kind its
//! connection isn't granted, or a call to an encryption method it isn't granted, is held rather
//! than refused. Either way the request is not run: `Nip46Handler` parks it here and answers the app at once with a NIP-46 auth challenge
//! (`auth_url`) pointing at the console, when the console's address is known. The real answer is
//! sent later, under the same request id, when an administrator approves or rejects it, when it
//! times out, or when its connection ends.
//!
//! The queue is in memory only, so event content and an encryption call's payload are never
//! written to disk or into a backup. A
//! restart drops every request still waiting: the app gets no answer, and the audit log keeps the
//! `approval_requested` with no outcome. It is bounded, per connection and in total.
//!
//! A request is held once (#155). A copy that arrives while it waits, with the same request id,
//! method and params on the same connection, is that request: it adds nothing and gets no second
//! answer. A request that reuses a waiting request's id with anything else is refused. While a
//! request is out of the queue for a decision, its id stays reserved (`Deciding`), so a copy
//! arriving then is still that request.
use crate::db::Nip46Connection;
use chrono::{DateTime, Duration, Utc};
use nostr::hashes::{sha256, Hash};
use nostr::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use uuid::Uuid;

/// At most this many requests wait for one connection, and for the whole bunker.
pub const MAX_PENDING_PER_CONNECTION: usize = 20;
pub const MAX_PENDING: usize = 200;

/// The longest note an administrator may give with a decision.
pub const MAX_NOTE_CHARS: usize = 280;

/// How a request reached the bunker, so its later answer is encrypted the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Nip44,
    Nip04,
}

/// What a held request would do once approved.
#[derive(Debug, Clone)]
pub enum Held {
    /// A `sign_event`: the event as it will be signed, under the identity's key, with the app's
    /// `created_at`, kind, tags and content, and its id computed.
    Sign { event: UnsignedEvent, event_id: EventId },
    /// An encryption call (#163): one of `nip46::ENCRYPTION_METHODS`, the other party and the
    /// payload, as the app sent them. `digest` binds an approval to them (`crypto_digest`).
    Crypto { method: String, peer: PublicKey, payload: String, digest: String },
}

/// What an approval of an encryption call names (#163, amendment 2 to the signing approval ADR,
/// change 4): the hex SHA-256 over the method, the other party's key (hex) and the payload, each on
/// a line of its own. The payload is last, so nothing it contains can move the other two.
pub fn crypto_digest(method: &str, peer: &PublicKey, payload: &str) -> String {
    sha256::Hash::hash(format!("{}\n{}\n{}", method, peer.to_hex(), payload).as_bytes()).to_string()
}

/// What tells a resent request from a new one (#155): the hex SHA-256 over the method and the
/// params as the app sent them, the method on the first line and the params as a JSON array on the
/// second, so the content is not kept a second time.
pub fn request_digest(method: &str, params: &[String]) -> String {
    let params = serde_json::to_string(params).unwrap_or_default();
    sha256::Hash::hash(format!("{}\n{}", method, params).as_bytes()).to_string()
}

/// A request waiting for a decision.
#[derive(Debug, Clone)]
pub struct Pending {
    pub id: Uuid,
    /// The NIP-46 request id, which the eventual answer reuses.
    pub request_id: String,
    /// `request_digest` of the request as it arrived (#155).
    pub request_digest: String,
    pub client_pubkey: PublicKey,
    pub scheme: Scheme,
    /// The connection as it was when the request arrived.
    pub connection: Nip46Connection,
    pub held: Held,
    /// Held because the connection isn't granted it and has `ask_ungranted` (#163), rather than
    /// for an approval kind (#102).
    pub ungranted: bool,
    pub requested_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl Pending {
    /// The kind of a `sign_event`. None for an encryption call.
    pub fn kind(&self) -> Option<u16> {
        match &self.held {
            Held::Sign { event, .. } => Some(event.kind.as_u16()),
            Held::Crypto { .. } => None,
        }
    }

    /// The event of a `sign_event`, as it will be signed. None for an encryption call.
    pub fn event(&self) -> Option<&UnsignedEvent> {
        match &self.held {
            Held::Sign { event, .. } => Some(event),
            Held::Crypto { .. } => None,
        }
    }

    /// The NIP-46 method: `sign_event`, or the encryption method.
    pub fn method(&self) -> &str {
        match &self.held {
            Held::Sign { .. } => "sign_event",
            Held::Crypto { method, .. } => method,
        }
    }

    /// The permission it needs, as a connection's `perms` names it: `sign_event:<kind>`, or the
    /// encryption method.
    pub fn permission(&self) -> String {
        match &self.held {
            Held::Sign { event, .. } => crate::nip46::sign_permission(event.kind.as_u16()),
            Held::Crypto { method, .. } => method.clone(),
        }
    }

    /// What an approval must name: the event id (hex) of a `sign_event`, or an encryption call's
    /// digest.
    pub fn binding(&self) -> String {
        match &self.held {
            Held::Sign { event_id, .. } => event_id.to_hex(),
            Held::Crypto { digest, .. } => digest.clone(),
        }
    }

    /// Whether approve always may be offered and accepted (#163): only for an ungranted request,
    /// and never for kind 27235, a login (amendment 2, change 5).
    pub fn grantable(&self) -> bool {
        self.ungranted && self.kind() != Some(crate::nip46::LOGIN_KIND)
    }

    /// The fixed part of every audit event about this request: never the content or payload.
    pub fn audit_detail(&self) -> String {
        let mut detail = match &self.held {
            Held::Sign { event, event_id } => format!("request={};kind={};event_id={}", self.id, event.kind.as_u16(), event_id.to_hex()),
            Held::Crypto { method, digest, .. } => format!("request={};method={};digest={}", self.id, method, digest),
        };
        if self.ungranted {
            detail.push_str(";ungranted=true");
        }
        detail
    }

    /// What it would do, for a log line: `sign kind 1`, `call nip44_encrypt`.
    pub fn describe(&self) -> String {
        match self.kind() {
            Some(kind) => format!("sign kind {}", kind),
            None => format!("call {}", self.method()),
        }
    }

    /// What the app is told when nobody decided in time.
    pub fn timed_out_message(&self, timeout: Duration) -> String {
        match self.held {
            Held::Sign { .. } => timed_out_message(timeout),
            Held::Crypto { .. } => format!("Approval timed out after {}: nothing was encrypted or decrypted", describe_timeout(timeout)),
        }
    }

    /// What the app is told when its connection ended while the request waited.
    pub fn connection_ended_message(&self) -> &'static str {
        match self.held {
            Held::Sign { .. } => CONNECTION_ENDED,
            Held::Crypto { .. } => CRYPTO_CONNECTION_ENDED,
        }
    }
}

/// Why `hold` refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldRefused {
    /// The connection already has as many waiting as allowed.
    Connection,
    /// The bunker already has as many waiting as allowed.
    Bunker,
    /// A request with the same request id already waits on the connection (#155): `same` when it is
    /// the same request, resent.
    Waiting { pending_id: Uuid, same: bool },
}

/// A request already waiting under a request id (#155).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    pub pending_id: Uuid,
    /// The same method and params: a resend.
    pub same: bool,
}

/// The requests waiting, by id, and those out of the queue while they are decided.
#[derive(Debug, Default)]
pub struct ApprovalQueue {
    inner: Mutex<Inner>,
    next_token: AtomicU64,
}

#[derive(Debug, Default)]
struct Inner {
    pending: HashMap<Uuid, Pending>,
    /// Requests taken for a decision, by id (#155): what tells a copy of one from another request,
    /// and the token of the `Deciding` that reserved it. Never the content.
    deciding: HashMap<Uuid, Reserved>,
}

#[derive(Debug)]
struct Reserved {
    token: u64,
    connection_id: String,
    client_pubkey: PublicKey,
    request_id: String,
    request_digest: String,
}

/// Keeps the request id of a request taken for a decision reserved until it is dropped (#155), so
/// a copy that arrives while it is decided is not held as a new request. Putting the request back
/// (`ApprovalQueue::restore`) ends the reservation too.
#[must_use = "the request id stays reserved only while this is kept"]
#[derive(Debug)]
pub struct Deciding<'a> {
    queue: &'a ApprovalQueue,
    id: Uuid,
    token: u64,
}

impl Drop for Deciding<'_> {
    fn drop(&mut self) {
        let mut inner = self.queue.lock();
        // Only its own reservation: the request may have been put back and taken again since.
        if inner.deciding.get(&self.id).is_some_and(|r| r.token == self.token) {
            inner.deciding.remove(&self.id);
        }
    }
}

impl ApprovalQueue {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Removes `id` from the queue and reserves its request id, under the lock already held.
    fn reserve(&self, inner: &mut Inner, id: Uuid) -> Option<(Pending, Deciding<'_>)> {
        let pending = inner.pending.remove(&id)?;
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        inner.deciding.insert(
            id,
            Reserved {
                token,
                connection_id: pending.connection.id.clone(),
                client_pubkey: pending.client_pubkey,
                request_id: pending.request_id.clone(),
                request_digest: pending.request_digest.clone(),
            },
        );
        Some((pending, Deciding { queue: self, id, token }))
    }

    /// Parks `pending`, unless a request with its request id already waits on its connection
    /// (#155), or its connection or the bunker already has as many waiting as allowed. The check and
    /// the insert are one step, so two copies arriving together are not both held.
    pub fn hold(&self, pending: Pending) -> Result<(), HoldRefused> {
        let mut inner = self.lock();
        if let Some(waiting) = find_waiting(&inner, &pending.connection.id, &pending.client_pubkey, &pending.request_id, &pending.request_digest) {
            return Err(HoldRefused::Waiting { pending_id: waiting.pending_id, same: waiting.same });
        }
        let queue = &mut inner.pending;
        if queue.len() >= MAX_PENDING {
            return Err(HoldRefused::Bunker);
        }
        if queue.values().filter(|p| p.connection.id == pending.connection.id).count() >= MAX_PENDING_PER_CONNECTION {
            return Err(HoldRefused::Connection);
        }
        queue.insert(pending.id, pending);
        Ok(())
    }

    /// Returns `pending`, taken for a decision that could not be recorded, so it still waits, and
    /// ends the reservation of its request id. Its id was reserved while it was out (#155), so no
    /// copy was held meanwhile. Only the bounds can refuse it.
    pub fn restore(&self, pending: Pending) -> Result<(), HoldRefused> {
        let mut inner = self.lock();
        inner.deciding.remove(&pending.id);
        let queue = &mut inner.pending;
        if queue.len() >= MAX_PENDING {
            return Err(HoldRefused::Bunker);
        }
        if queue.values().filter(|p| p.connection.id == pending.connection.id).count() >= MAX_PENDING_PER_CONNECTION {
            return Err(HoldRefused::Connection);
        }
        queue.insert(pending.id, pending);
        Ok(())
    }

    /// The request waiting on `connection_id` from `client_pubkey` under `request_id`, if any, and
    /// whether `request_digest` is its digest (#155).
    /// A request out of the queue for a decision counts as waiting.
    pub fn waiting(&self, connection_id: &str, client_pubkey: &PublicKey, request_id: &str, request_digest: &str) -> Option<Waiting> {
        find_waiting(&self.lock(), connection_id, client_pubkey, request_id, request_digest)
    }

    /// A copy of one waiting request.
    pub fn get(&self, id: Uuid) -> Option<Pending> {
        self.lock().pending.get(&id).cloned()
    }

    /// Removes and returns one waiting request: whoever takes it decides it, so it is decided once.
    /// Its request id stays reserved while the `Deciding` is kept (#155).
    pub fn take(&self, id: Uuid) -> Option<(Pending, Deciding<'_>)> {
        let mut inner = self.lock();
        self.reserve(&mut inner, id)
    }

    /// Removes one waiting request without deciding it, such as one whose hold could not be
    /// recorded. Its request id is free at once.
    pub fn remove(&self, id: Uuid) -> Option<Pending> {
        self.lock().pending.remove(&id)
    }

    /// Every request waiting, oldest first, or only those for `for_pubkey`.
    pub fn list(&self, for_pubkey: Option<&str>) -> Vec<Pending> {
        let mut pending: Vec<Pending> = self.lock().pending.values().filter(|p| for_pubkey.is_none_or(|key| p.connection.for_pubkey == key)).cloned().collect();
        pending.sort_by(|a, b| a.requested_at.cmp(&b.requested_at).then(a.id.cmp(&b.id)));
        pending
    }

    /// Removes and returns every request that has reached its expiry at `now`.
    pub fn take_expired(&self, now: DateTime<Utc>) -> Vec<(Pending, Deciding<'_>)> {
        self.take_where(|p| p.expires_at <= now)
    }

    /// Removes and returns every request for which `ended` is true, oldest first, each with its
    /// request id reserved while its `Deciding` is kept.
    pub fn take_where(&self, ended: impl Fn(&Pending) -> bool) -> Vec<(Pending, Deciding<'_>)> {
        let mut inner = self.lock();
        let ids: Vec<Uuid> = inner.pending.values().filter(|p| ended(p)).map(|p| p.id).collect();
        let mut taken: Vec<(Pending, Deciding<'_>)> = ids.into_iter().filter_map(|id| self.reserve(&mut inner, id)).collect();
        taken.sort_by(|a, b| a.0.requested_at.cmp(&b.0.requested_at));
        taken
    }

    /// How many requests wait, not counting those being decided.
    pub fn len(&self) -> usize {
        self.lock().pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn find_waiting(inner: &Inner, connection_id: &str, client_pubkey: &PublicKey, request_id: &str, request_digest: &str) -> Option<Waiting> {
    let waiting = inner
        .pending
        .values()
        .find(|p| p.connection.id == connection_id && p.client_pubkey == *client_pubkey && p.request_id == request_id)
        .map(|p| Waiting { pending_id: p.id, same: p.request_digest == request_digest });
    waiting.or_else(|| {
        inner
            .deciding
            .iter()
            .find(|(_, r)| r.connection_id == connection_id && r.client_pubkey == *client_pubkey && r.request_id == request_id)
            .map(|(id, r)| Waiting { pending_id: *id, same: r.request_digest == request_digest })
    })
}

/// A decision's note: trimmed, on one line, at most `MAX_NOTE_CHARS`. None when empty.
pub fn clean_note(note: Option<&str>) -> Option<String> {
    let note: String = note?.split_whitespace().collect::<Vec<_>>().join(" ");
    let note: String = note.chars().filter(|c| !c.is_control()).take(MAX_NOTE_CHARS).collect();
    (!note.is_empty()).then_some(note)
}

/// "30 minutes", "1 minute", "45 seconds": how long a request waited before it timed out.
pub fn describe_timeout(timeout: Duration) -> String {
    let seconds = timeout.num_seconds().max(0);
    let (value, unit) = if seconds >= 60 && seconds % 60 == 0 { (seconds / 60, "minute") } else { (seconds, "second") };
    format!("{} {}{}", value, unit, if value == 1 { "" } else { "s" })
}

/// What the app is told when an administrator or a lead of its department (#147) rejects its
/// request.
pub fn rejected_message(note: Option<&str>) -> String {
    match note {
        Some(note) => format!("Rejected by an approver: {}", note),
        None => "Rejected by an approver".to_string(),
    }
}

/// What the app is told when nobody decided in time.
pub fn timed_out_message(timeout: Duration) -> String {
    format!("Approval timed out after {}: nothing was signed", describe_timeout(timeout))
}

/// What the app is told when its connection ended while the request waited.
pub const CONNECTION_ENDED: &str = "This connection ended: nothing was signed";

/// What the app is told when the connection of its held encryption call ended (#163).
pub const CRYPTO_CONNECTION_ENDED: &str = "This connection ended: nothing was encrypted or decrypted";

/// What the app is told when it reuses the request id of a request still waiting, for another
/// request (#155).
pub const ALREADY_WAITING: &str = "A request with this id is already waiting for approval";

/// What the app is told when too many of its, or the bunker's, requests are already waiting.
pub const QUEUE_FULL: &str = "Too many requests are waiting for approval";
