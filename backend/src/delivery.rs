//! Whether each of the bunker's relays is still delivering NIP-46 requests (#157).
//!
//! A relay can keep its WebSocket open and stop sending events. The pool then reports it
//! connected while no request arrives. So every few minutes the relay client sends each connected
//! relay a delivery check: a kind 24133 event from a key made for this run, addressed to the
//! bunker and tagged `["t", "bancwr-delivery-check"]`, and expects it back through its own
//! subscription. This module only keeps the score. `relay.rs` sends the checks and reports the
//! echoes.
//!
//! A relay that has echoed before and then misses `MISSES_BEFORE_RESUBSCRIBE` checks in a row is
//! sent the subscription again, and counts as not delivering until it echoes. A relay that has
//! never echoed may refuse events from keys it doesn't know (a NIP-42 relay that wants the author
//! authenticated, say), so it is reported as unconfirmed, not as failing.
use chrono::{DateTime, Utc};
use nostr::prelude::*;
use std::collections::HashMap;

/// The `t` tag that marks a delivery check. An event carrying it is never handled as a request,
/// whoever sent it: it is either the bunker's own check, or one from before a restart.
pub const DELIVERY_CHECK_TAG: &str = "bancwr-delivery-check";

/// Missed checks in a row, after a relay has echoed, before it is sent the subscription again.
pub const MISSES_BEFORE_RESUBSCRIBE: u32 = 2;

/// Whether `event` is a delivery check: a `t` tag of `DELIVERY_CHECK_TAG`.
pub fn is_delivery_check(event: &Event) -> bool {
    event.tags.hashtags().any(|tag| tag == DELIVERY_CHECK_TAG)
}

/// One relay's delivery, as the health check reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryStatus {
    /// When a check last came back from this relay. None: never, this run.
    pub last_echo: Option<DateTime<Utc>>,
    /// None: never echoed, so not known. Some(false): it echoed before, and has since missed
    /// `MISSES_BEFORE_RESUBSCRIBE` checks in a row.
    pub delivering: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct RelayDelivery {
    last_echo: Option<DateTime<Utc>>,
    /// Checks missed in a row since the last echo.
    misses: u32,
    /// The check sent last and not yet back.
    outstanding: Option<EventId>,
}

impl RelayDelivery {
    fn status(&self) -> DeliveryStatus {
        DeliveryStatus {
            last_echo: self.last_echo,
            delivering: self.last_echo.map(|_| self.misses < MISSES_BEFORE_RESUBSCRIBE),
        }
    }
}

/// Each relay's checks and echoes.
#[derive(Debug, Default)]
pub struct DeliveryTracker {
    relays: HashMap<RelayUrl, RelayDelivery>,
    /// Which relay each outstanding check was sent to.
    checks: HashMap<EventId, RelayUrl>,
}

impl DeliveryTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a round of checks over the relays `connected` now. A relay whose last check never
    /// came back has missed it. Returns the relays to send the subscription again: those that have
    /// echoed before and have now missed `MISSES_BEFORE_RESUBSCRIBE` in a row (and every further
    /// `MISSES_BEFORE_RESUBSCRIBE`, while they stay quiet).
    ///
    /// A relay not connected now has its outstanding check dropped, without a miss: the pool
    /// already reports it disconnected. A relay no longer in `known` (removed from the list) is
    /// forgotten.
    pub fn start_round(&mut self, connected: &[RelayUrl], known: &[RelayUrl]) -> Vec<RelayUrl> {
        self.relays.retain(|url, _| known.contains(url));
        let mut resubscribe = Vec::new();
        for (url, relay) in self.relays.iter_mut() {
            let Some(check) = relay.outstanding.take() else {
                continue;
            };
            self.checks.remove(&check);
            if !connected.contains(url) {
                continue;
            }
            relay.misses += 1;
            if relay.last_echo.is_some() && relay.misses % MISSES_BEFORE_RESUBSCRIBE == 0 {
                resubscribe.push(url.clone());
            }
        }
        self.checks.retain(|_, url| known.contains(url));
        resubscribe.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        resubscribe
    }

    /// Records that `check` is being sent to `relay`. Call it before sending, because the echo can
    /// arrive before the send returns.
    pub fn sent(&mut self, relay: RelayUrl, check: EventId) {
        let entry = self.relays.entry(relay.clone()).or_default();
        if let Some(previous) = entry.outstanding.replace(check) {
            self.checks.remove(&previous);
        }
        self.checks.insert(check, relay);
    }

    /// Records the echo of `check`, received from `from` at `now`. False when it isn't a check this
    /// tracker is waiting for from that relay: one from before a restart, one already answered, or
    /// a copy of another relay's check that someone published here. A copy leaves the check
    /// outstanding, so its own relay still misses it.
    pub fn echoed(&mut self, check: EventId, from: &RelayUrl, now: DateTime<Utc>) -> bool {
        if self.checks.get(&check) != Some(from) {
            return false;
        }
        self.checks.remove(&check);
        if let Some(relay) = self.relays.get_mut(from) {
            relay.last_echo = Some(now);
            relay.misses = 0;
            relay.outstanding = None;
        }
        true
    }

    /// One relay's delivery. None: no check has been sent to it this run.
    pub fn status(&self, relay: &RelayUrl) -> Option<DeliveryStatus> {
        self.relays.get(relay).map(RelayDelivery::status)
    }

    /// Every relay checked this run, with its delivery.
    pub fn statuses(&self) -> HashMap<RelayUrl, DeliveryStatus> {
        self.relays.iter().map(|(url, relay)| (url.clone(), relay.status())).collect()
    }
}
