//! The NIP-46 relay client: listens for requests addressed to the bunker and answers them.
//!
//! Requests and responses are both kind 24133 (NIP-46; #52 found responses sent as 24134, which
//! no standard client reads). Requests may be encrypted with NIP-44, as NIP-46 now specifies and
//! nostr-tools does, or NIP-04, as older clients (rust-nostr 0.39 among them) still do; each is
//! answered in the scheme it used. The client is configured with the bunker's keys, so relays
//! that challenge with NIP-42 AUTH are answered.
//!
//! The relays can change while it runs (#78): an administrator saves a new list in the console and
//! `RelayHandle::set_relays` applies it to the running client, without a restart. With NIP-46 on
//! and no relays yet, the client still starts, so the first list saved takes effect at once.
//!
//! A bunker may hold several identities (#103). The subscription asks for requests to any of them,
//! and each request is decrypted, handled and answered as the identity its `p` tag names. When an
//! administrator creates or retires one (#146), `RelayHandle::set_identities` sends the
//! subscription again for the new set, on the running client.
//!
//! A request held for approval (#102) is not awaited here, which would stop every other request:
//! the handler parks it and the relay sends its auth challenge, if any. The real answer is sent
//! later through `RelayHandle::respond`, from the approval routes and the sweep.
//!
//! An app connected from its own `nostrconnect://` code (#148) chose its relays, which may not be
//! the bunker's. While its connection lasts the bunker also listens there, for that app's requests
//! only, and answers there as well as on its own relays. Those relays are held by a second client,
//! `apps`, with no signer and NIP-42 AUTH off: the bunker authenticates only to relays an
//! administrator chose, and an app's relay learns nothing but the NIP-46 traffic it carries
//! anyway (B4). `sync_app_relays` makes them match the active connections; a relay that is also
//! one of the bunker's is used through the bunker's own client. A request that reaches the bunker
//! through both clients is handled once.
//!
//! Requests sent while the bunker was restarting or a relay was reconnecting (#157): every
//! subscription starts `BANCWR_NIP46_WINDOW_MINUTES` back, so a relay that keeps kind 24133 events
//! for a while hands them over. Kind 24133 is ephemeral (NIP-01), so many relays keep nothing, and
//! a request sent to one of those during a restart is still lost. The look-back comes with a
//! replay guard. A request whose `created_at` is older than the window, or more than
//! `MAX_CLOCK_AHEAD_SECS` ahead, is ignored. Every other request is claimed in the database
//! (`Database::claim_nip46_event`) before it is handled, so it is handled once, whichever relay
//! delivers it and however often, before or after a restart.
//!
//! Each of the bunker's relays is also sent a delivery check every `BANCWR_RELAY_CHECK_SECONDS`
//! (#157, `delivery.rs`). A relay that stops echoing is sent the subscription again, and the
//! health check reports it as connected but not delivering.
use crate::approvals::Scheme;
use crate::db::Claim;
use crate::delivery::{self, DeliveryStatus, DeliveryTracker};
use crate::nip46::{LaterReply, Nip46Outcome, Nip46Request, Nip46Response};
use crate::rate_limit::{Decision, RateLimit, RateLimiter};
use crate::signer::Signer;
use crate::state::AppState;
use nostr_sdk::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn};

/// NIP-46 request and response kind.
pub const NIP46_KIND: u16 = 24133;

/// One fixed id for the NIP-46 subscription, so re-subscribing after a relay change replaces it
/// on every relay rather than adding a second one.
const SUBSCRIPTION_ID: &str = "bancwr-nip46";
/// The subscription on apps' own relays (#148), for the requests of the apps routed there.
const APP_SUBSCRIPTION_ID: &str = "bancwr-nip46-apps";
/// How long connecting to an app's relay may take before the `connect` response is sent anyway.
const APP_RELAY_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How many recent request ids are remembered in memory, so one that arrives through both
/// clients, or from several relays, is dropped before it is decrypted again. The database claim
/// (#157) is what makes a request handled once; this only saves the work.
const SEEN_EVENTS: usize = 4096;
/// How far ahead of the bunker's clock a request's `created_at` may be (#157). Further ahead, it
/// is ignored.
pub const MAX_CLOCK_AHEAD_SECS: u64 = 5 * 60;
/// How long the delivery checker may take to connect to a relay before a round goes on without it.
const CHECKER_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How fast one connected app's requests are claimed as handled (#157): the highest rate limit a
/// connection can have (#101), so no app within its limit is slowed. A request beyond it is
/// ignored before it is claimed, so one app can claim no more in the time claims are kept than
/// `db::MAX_NIP46_HANDLED_PER_SENDER` allows.
pub const CLAIM_LIMIT: RateLimit = RateLimit { per_minute: *RateLimit::PER_MINUTE.end(), burst: *RateLimit::BURST.end() };
/// How many senders' claim buckets are held before the idle ones are dropped.
const CLAIM_BUCKETS_SWEPT_AT: usize = 4_096;

/// The oldest `created_at` (Unix seconds) whose claim must still be kept at `now` (#157): the
/// largest window any configuration accepts, not the one in force, plus the clock allowance. A
/// restart with a larger window then still finds every claim it could need.
pub fn oldest_claim_kept(now: i64) -> i64 {
    let largest_window = i64::from(*crate::config::NIP46_WINDOW_MINUTES.end()) * 60;
    now - largest_window - MAX_CLOCK_AHEAD_SECS as i64
}

pub struct RelayClient {
    client: Client,
    state: AppState,
    handle: RelayHandle,
}

/// A cheap, cloneable handle on the running client's relays (#78), kept in `AppState` so
/// `PUT /api/bunker/relays` can change them. It holds the client, not the state, so the state
/// never owns itself.
#[derive(Clone)]
pub struct RelayHandle {
    client: Client,
    /// Every identity the bunker signs as (#103): requests to any of them are answered. Changes
    /// while the bunker runs (#146); the lock is never held across an await.
    identities: Arc<std::sync::RwLock<Vec<PublicKey>>>,
    /// Serialises changes, so two saves cannot interleave their adds and removes.
    changing: Arc<Mutex<()>>,
    /// Apps' own relays (#148): no signer, and no NIP-42 AUTH.
    apps: Client,
    /// Each app connected from a `nostrconnect://` code, with the relays it chose. The lock is never
    /// held across an await.
    routes: Arc<std::sync::RwLock<HashMap<PublicKey, Vec<RelayUrl>>>>,
    /// Recent request ids, oldest first.
    seen: Arc<std::sync::Mutex<(HashSet<EventId>, VecDeque<EventId>)>>,
    /// How fast each connected sender's requests are claimed (`CLAIM_LIMIT`), keyed by its key.
    claims: Arc<RateLimiter>,
    /// How far back each subscription starts, and the oldest `created_at` a request may have
    /// (#157), in seconds.
    window_secs: u64,
    /// The key this run signs its delivery checks with (#157). Never one of the bunker's.
    check_keys: Keys,
    /// Sends the delivery checks (#157), on a connection of its own to each of the bunker's relays.
    /// The bunker's client can't: it remembers every event it sends, so it would drop the echo as
    /// one it has seen. No signer, and NIP-42 AUTH off, so it never authenticates as the bunker.
    checker: Client,
    /// Each relay's delivery checks and echoes (#157). The lock is never held across an await.
    delivery: Arc<std::sync::Mutex<DeliveryTracker>>,
}

impl RelayHandle {
    fn new(client: Client, identities: Vec<PublicKey>, window_secs: u64) -> Self {
        let apps = Client::builder().opts(Options::new().automatic_authentication(false)).build();
        Self {
            window_secs,
            check_keys: Keys::generate(),
            checker: Client::builder().opts(Options::new().automatic_authentication(false)).build(),
            delivery: Arc::new(std::sync::Mutex::new(DeliveryTracker::new())),
            client,
            identities: Arc::new(std::sync::RwLock::new(identities)),
            changing: Arc::new(Mutex::new(())),
            apps,
            routes: Arc::new(std::sync::RwLock::new(HashMap::new())),
            seen: Arc::new(std::sync::Mutex::new((HashSet::new(), VecDeque::new()))),
            claims: Arc::new(RateLimiter::new()),
        }
    }

    /// Sends `response` to `client`, encrypted as its request was, signed by `signer`: the identity
    /// the request was addressed to. It goes to the bunker's relays and, for an app connected from
    /// its own code (#148), to that app's relays too. An error only when no relay took it.
    pub async fn respond(&self, signer: &Signer, client: PublicKey, scheme: Scheme, response: &Nip46Response) -> anyhow::Result<()> {
        let response_json = serde_json::to_string(response)?;
        let encrypted = match scheme {
            Scheme::Nip04 => signer.nip04_encrypt(&client, &response_json)?,
            Scheme::Nip44 => signer.encrypt(&client, &response_json)?,
        };
        let response_event = signer.build_event(Kind::from(NIP46_KIND), encrypted, vec![Tag::public_key(client)]).await?;
        let own = self.client.send_event(response_event.clone()).await;
        let app_relays = self.route(&client);
        if app_relays.is_empty() {
            own?;
            return Ok(());
        }
        let theirs = self.send_to(&app_relays, response_event).await;
        match (own, theirs) {
            (Ok(_), _) | (_, Ok(())) => Ok(()),
            (Err(e), Err(_)) => Err(e.into()),
        }
    }

    /// Sends the `connect` response for an app's `nostrconnect://` code (#148): from `signer`, the
    /// identity the member chose, to `client`, NIP-44 encrypted, with `secret` as its result and a
    /// fresh id, on the app's `relays` only. An error when none of them took it.
    pub async fn send_connect(&self, signer: &Signer, client: PublicKey, secret: &str, relays: &[String]) -> anyhow::Result<()> {
        let response = Nip46Response { id: uuid::Uuid::new_v4().simple().to_string(), result: Some(secret.to_string()), error: None };
        let encrypted = signer.encrypt(&client, &serde_json::to_string(&response)?)?;
        let event = signer.build_event(Kind::from(NIP46_KIND), encrypted, vec![Tag::public_key(client)]).await?;
        let relays: Vec<RelayUrl> = relays.iter().map(|url| RelayUrl::parse(url)).collect::<Result<_, _>>()?;
        self.send_to(&relays, event).await
    }

    /// Sends `event` to `relays`: through the bunker's own client for those it holds, and through
    /// `apps` for the rest. Ok when at least one took it.
    async fn send_to(&self, relays: &[RelayUrl], event: Event) -> anyhow::Result<()> {
        let own = self.client.relays().await;
        let (shared, theirs): (Vec<RelayUrl>, Vec<RelayUrl>) = relays.iter().cloned().partition(|url| own.contains_key(url));
        let mut sent = false;
        let mut last_error = None;
        if !shared.is_empty() {
            match self.client.send_event_to(shared, event.clone()).await {
                Ok(_) => sent = true,
                Err(e) => last_error = Some(anyhow::Error::from(e)),
            }
        }
        if !theirs.is_empty() {
            match self.apps.send_event_to(theirs, event).await {
                Ok(_) => sent = true,
                Err(e) => last_error = Some(anyhow::Error::from(e)),
            }
        }
        match (sent, last_error) {
            (true, _) => Ok(()),
            (false, Some(e)) => Err(e),
            (false, None) => Err(anyhow::anyhow!("no relays to send to")),
        }
    }

    /// The relays `client` chose (#148), if it connected from its own code.
    fn route(&self, client: &PublicKey) -> Vec<RelayUrl> {
        self.routes.read().unwrap_or_else(|poisoned| poisoned.into_inner()).get(client).cloned().unwrap_or_default()
    }

    /// Whether `client` connected from its own code, so may be heard on apps' relays.
    fn is_routed(&self, client: &PublicKey) -> bool {
        self.routes.read().unwrap_or_else(|poisoned| poisoned.into_inner()).contains_key(client)
    }

    /// Takes one claim from `sender`'s bucket (`CLAIM_LIMIT`). False when it is empty, and then
    /// `report` is set at most once a minute per sender.
    fn may_claim(&self, sender: &str, report: &mut bool) -> bool {
        if self.claims.len() >= CLAIM_BUCKETS_SWEPT_AT {
            self.claims.sweep();
        }
        match self.claims.check(sender, CLAIM_LIMIT) {
            Decision::Allowed => true,
            Decision::Limited { report: first, .. } => {
                *report = first;
                false
            }
        }
    }

    /// Whether `id` was remembered by `remember`.
    fn seen_before(&self, id: EventId) -> bool {
        self.seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).0.contains(&id)
    }

    /// Remembers `id`, once it was read: an event that couldn't be decrypted isn't remembered, so a
    /// later valid copy of it is still handled (#157).
    fn remember(&self, id: EventId) {
        let mut seen = self.seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (set, order) = &mut *seen;
        if !set.insert(id) {
            return;
        }
        order.push_back(id);
        if order.len() > SEEN_EVENTS {
            if let Some(oldest) = order.pop_front() {
                set.remove(&oldest);
            }
        }
    }

    /// The `since` of every NIP-46 subscription (#157): the window back from now.
    fn since(&self) -> Timestamp {
        Timestamp::from(Timestamp::now().as_u64().saturating_sub(self.window_secs))
    }

    /// The bunker's NIP-46 subscription, for the identities it holds now.
    fn filter(&self) -> Filter {
        Filter::new().kind(Kind::from(NIP46_KIND)).pubkeys(self.identities()).since(self.since())
    }

    /// Why a request's `created_at` is outside the window (#157), or None when it is inside.
    fn outside_window(&self, created_at: Timestamp) -> Option<&'static str> {
        let now = Timestamp::now().as_u64();
        let created_at = created_at.as_u64();
        if created_at < now.saturating_sub(self.window_secs) {
            Some("older than the window")
        } else if created_at > now + MAX_CLOCK_AHEAD_SECS {
            Some("too far in the future")
        } else {
            None
        }
    }

    /// Each relay's delivery, as the delivery checks found it this run (#157).
    pub fn delivery(&self) -> HashMap<RelayUrl, DeliveryStatus> {
        self.delivery.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).statuses()
    }

    /// Records a delivery check that came back from `from` (#157). False when it isn't one this run
    /// is waiting for from that relay.
    fn check_echoed(&self, check: EventId, from: &RelayUrl) -> bool {
        self.delivery.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).echoed(check, from, chrono::Utc::now())
    }

    /// One round of delivery checks (#157). Relays that have gone quiet are sent the subscription
    /// again, then every connected relay is sent a new check, from this run's own key, addressed to
    /// the bunker's primary identity. A check that can't be sent is simply missed.
    pub async fn check_delivery(&self) {
        let relays = self.client.relays().await;
        let known: Vec<RelayUrl> = relays.keys().cloned().collect();
        let connected: Vec<RelayUrl> = relays.iter().filter(|(_, relay)| relay.status() == RelayStatus::Connected).map(|(url, _)| url.clone()).collect();
        let resubscribe = self.delivery.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).start_round(&connected, &known);
        for url in resubscribe {
            warn!("Relay {} is connected but has stopped returning the bunker's delivery checks; sending the NIP-46 subscription to it again", url);
            self.resubscribe_to(url).await;
        }
        self.sync_checker(&connected).await;
        let Some(bunker) = self.identities().first().copied() else {
            return;
        };
        for url in connected {
            let check = match self.delivery_check(bunker) {
                Ok(check) => check,
                Err(e) => {
                    warn!("Could not build a relay delivery check: {}", e);
                    return;
                }
            };
            self.delivery.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).sent(url.clone(), check.id);
            if let Err(e) = self.checker.send_event_to([url.clone()], check).await {
                debug!("Relay {} did not take the bunker's delivery check: {}", url, e);
            }
        }
    }

    /// Makes the checker's relays exactly `relays` (#157): the bunker's relays connected now.
    /// Each one the checker isn't connected to, new or one an earlier round failed to reach, gets a
    /// few seconds to connect. If it doesn't, its check this round is missed, and a miss counts
    /// only once the relay has echoed before.
    async fn sync_checker(&self, relays: &[RelayUrl]) {
        for url in self.checker.relays().await.keys().filter(|url| !relays.contains(url)) {
            if let Err(e) = self.checker.force_remove_relay(url.clone()).await {
                debug!("Could not drop {} from the delivery checker: {}", url, e);
            }
        }
        let held = self.checker.relays().await;
        for url in relays {
            match held.get(url) {
                Some(relay) if relay.status() == RelayStatus::Connected => continue,
                Some(_) => {}
                None => {
                    if let Err(e) = self.checker.add_relay(url.clone()).await {
                        debug!("Could not add {} to the delivery checker: {}", url, e);
                        continue;
                    }
                }
            }
            if let Err(e) = self.checker.try_connect_relay(url.clone(), CHECKER_CONNECT_TIMEOUT).await {
                debug!("The delivery checker could not connect to {}: {}", url, e);
            }
        }
    }

    /// A delivery check (#157): kind 24133 from this run's key to `bunker`, NIP-44 encrypted as a
    /// request would be, so a relay treats it as NIP-46 traffic, and tagged so it is never handled
    /// as one.
    fn delivery_check(&self, bunker: PublicKey) -> anyhow::Result<Event> {
        let content = nip44::encrypt(self.check_keys.secret_key(), &bunker, "bancwr delivery check", nip44::Version::V2)?;
        Ok(EventBuilder::new(Kind::from(NIP46_KIND), content)
            .tag(Tag::public_key(bunker))
            .tag(Tag::hashtag(delivery::DELIVERY_CHECK_TAG))
            .sign_with_keys(&self.check_keys)?)
    }

    /// Sends the NIP-46 subscription to `url` only, replacing the one it holds (#157).
    async fn resubscribe_to(&self, url: RelayUrl) {
        let _changing = self.changing.lock().await;
        if let Err(e) = self.client.subscribe_with_id_to([url.clone()], SubscriptionId::new(SUBSCRIPTION_ID), self.filter(), None).await {
            warn!("Could not send the NIP-46 subscription to {} again: {}", url, e);
        }
    }

    /// Makes the apps' relays exactly those of `routes` (#148): each app connected from its own
    /// code, with the relays it chose. Relays no app needs any more are dropped, new ones are
    /// connected (waiting a few seconds for each, so a `connect` response sent next can reach it),
    /// and the apps' subscription is sent again for the new set.
    pub async fn set_routes(&self, routes: Vec<(PublicKey, Vec<String>)>) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let mut parsed: HashMap<PublicKey, Vec<RelayUrl>> = HashMap::new();
        for (client, relays) in routes {
            let urls: Vec<RelayUrl> = relays.iter().filter_map(|url| RelayUrl::parse(url).ok()).collect();
            if !urls.is_empty() {
                parsed.insert(client, urls);
            }
        }
        *self.routes.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = parsed;
        self.apply_routes().await
    }

    /// Connects `apps` to the relays the routes need that the bunker's own client does not hold,
    /// and subscribes there. Called with `changing` held.
    async fn apply_routes(&self) -> anyhow::Result<()> {
        let own = self.client.relays().await;
        let routes = self.routes.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let wanted: HashSet<RelayUrl> = routes.values().flatten().filter(|url| !own.contains_key(*url)).cloned().collect();
        let current = self.apps.relays().await;
        for url in current.keys().filter(|url| !wanted.contains(*url)) {
            info!("Leaving an app's relay: {}", url);
            self.apps.force_remove_relay(url.clone()).await?;
        }
        for url in wanted.iter().filter(|url| !current.contains_key(*url)) {
            info!("Connecting to an app's relay: {}", url);
            self.apps.add_relay(url.clone()).await?;
            if let Err(e) = self.apps.try_connect_relay(url.clone(), APP_RELAY_CONNECT_TIMEOUT).await {
                warn!("Could not connect to the app's relay {} yet: {}", url, e);
            }
        }
        self.subscribe_apps().await
    }

    /// The requests of the routed apps, to any identity, on the apps' relays. Nothing when there are
    /// none.
    async fn subscribe_apps(&self) -> anyhow::Result<()> {
        let authors: Vec<PublicKey> = self.routes.read().unwrap_or_else(|poisoned| poisoned.into_inner()).keys().copied().collect();
        let id = SubscriptionId::new(APP_SUBSCRIPTION_ID);
        if authors.is_empty() || self.apps.relays().await.is_empty() {
            self.apps.unsubscribe_all().await;
            return Ok(());
        }
        let filter = Filter::new().kind(Kind::from(NIP46_KIND)).authors(authors).pubkeys(self.identities()).since(self.since());
        if let Err(e) = self.apps.subscribe_with_id(id, filter, None).await {
            warn!("Could not send the NIP-46 subscription to any app's relay yet: {}", e);
        }
        Ok(())
    }

    /// Makes the client's relays exactly `urls`: relays no longer listed are removed (and
    /// disconnected), new ones are added and connected, and the NIP-46 subscription is sent again
    /// so every relay carries it. `urls` are normalised already (`bunker_relays::validate`), or
    /// as `NIP46_RELAYS` gave them.
    pub async fn set_relays(&self, urls: &[String]) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let wanted: Vec<RelayUrl> = urls.iter().map(|url| RelayUrl::parse(url)).collect::<Result<_, _>>()?;
        let current = self.client.relays().await;

        for url in current.keys().filter(|url| !wanted.contains(url)) {
            info!("Removing relay: {}", url);
            // Forced: the bunker uses no gossip relays, and a plain remove would keep one that it did.
            self.client.force_remove_relay(url.clone()).await?;
        }
        for url in wanted.iter().filter(|url| !current.contains_key(*url)) {
            info!("Connecting to relay: {}", url);
            self.client.add_relay(url.clone()).await?;
        }
        // Starts only the relays not yet connecting: the ones just added.
        self.client.connect().await;
        self.subscribe().await?;
        // A relay the bunker now holds, or no longer does, may be one an app chose (#148).
        self.apply_routes().await
    }

    /// Makes the identities the client listens for exactly `identities` (#146), and sends the
    /// subscription again so every relay carries the new set at once.
    pub async fn set_identities(&self, identities: Vec<PublicKey>) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        *self.identities.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = identities;
        self.subscribe().await?;
        self.subscribe_apps().await
    }

    /// The identities the client listens for now.
    pub fn identities(&self) -> Vec<PublicKey> {
        self.identities.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// The NIP-46 requests addressed to the bunker, from the window back (#157). Kept as the pool's subscription,
    /// which relays added later inherit, so it is saved even while there are no relays to send it
    /// to (the client's `subscribe` would refuse with no relays).
    async fn subscribe(&self) -> anyhow::Result<()> {
        let id = SubscriptionId::new(SUBSCRIPTION_ID);
        let filter = self.filter();
        if self.client.relays().await.is_empty() {
            self.client.pool().save_subscription(id, filter).await;
            return Ok(());
        }
        // A relay still connecting has the subscription sent once it connects; only a refusal by
        // every relay is an error.
        if let Err(e) = self.client.subscribe_with_id(id, filter, None).await {
            warn!("Could not send the NIP-46 subscription to any relay yet: {}", e);
        }
        Ok(())
    }
}

impl RelayClient {
    /// Initialize relay connections. `relays` may be empty (#78): the client then waits for a
    /// list saved in the console.
    pub async fn new(relays: Vec<String>, state: AppState) -> anyhow::Result<Self> {
        let keys = state.signer.read().await.keys();
        let identities = state.keyring.public_keys().await;
        let client = Client::builder()
            .signer(keys)
            .opts(Options::new().automatic_authentication(true))
            .build();

        for url in relays {
            info!("Connecting to relay: {}", url);
            client.add_relay(url).await?;
        }

        // So /api/bunker/status can report which relays are connected (#27).
        state.set_relay_pool(client.pool().clone()).await;
        // So a list saved in the console applies at once (#78).
        let window_secs = u64::from(state.config.read().await.nip46_window_minutes) * 60;
        let handle = RelayHandle::new(client.clone(), identities, window_secs);
        state.set_relay_handle(handle.clone()).await;

        Ok(Self { client, state, handle })
    }

    /// The handle `set_relays` is called on.
    pub fn handle(&self) -> RelayHandle {
        self.handle.clone()
    }

    /// As `RelayHandle::set_relays`.
    pub async fn set_relays(&self, urls: &[String]) -> anyhow::Result<()> {
        self.handle.set_relays(urls).await
    }

    /// Start listening for NIP-46 requests
    pub async fn run(&self) -> anyhow::Result<()> {
        self.client.connect().await;

        for identity in &self.handle.identities() {
            info!("Subscribing to NIP-46 requests for: {}", identity.to_bech32()?);
        }
        let mut notifications = self.client.notifications();
        let mut app_notifications = self.handle.apps.notifications();
        self.handle.subscribe().await?;
        // Apps that connected from their own codes before a restart (#148).
        sync_app_relays(&self.state).await;

        // Delivery checks (#157): the first round goes out at once, then every
        // BANCWR_RELAY_CHECK_SECONDS. They stop when this loop does.
        let every = Duration::from_secs(self.state.config.read().await.relay_check_seconds.into());
        let checks = {
            let handle = self.handle.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(every);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    interval.tick().await;
                    handle.check_delivery().await;
                }
            })
        };

        let mut apps_open = true;
        loop {
            let (notification, from_app_relay) = tokio::select! {
                received = notifications.recv() => match received {
                    Ok(notification) => (notification, false),
                    Err(RecvError::Lagged(missed)) => {
                        warn!("The NIP-46 relay client fell behind and missed {} notifications", missed);
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                },
                received = app_notifications.recv(), if apps_open => match received {
                    Ok(notification) => (notification, true),
                    Err(RecvError::Lagged(missed)) => {
                        warn!("The apps' relay client fell behind and missed {} notifications", missed);
                        continue;
                    }
                    Err(RecvError::Closed) => {
                        apps_open = false;
                        continue;
                    }
                },
            };
            match notification {
                RelayPoolNotification::Event { relay_url, event, .. } => {
                    if let Err(e) = self.handle_nip46_request(*event, from_app_relay, Some(&relay_url)).await {
                        error!("Error handling NIP-46 request: {}", e);
                    }
                }
                RelayPoolNotification::Message { relay_url, message: RelayMessage::Notice(msg) } => {
                    info!("Relay notice from {}: {}", relay_url, msg);
                }
                _ => {}
            }
        }

        checks.abort();
        self.handle.checker.shutdown().await;
        Ok(())
    }

    /// Answers one request. Only kind 24133 events from someone else, addressed to one of the
    /// bunker's identities and readable with its key, are requests: the bunker's own responses (the
    /// same kind) are ignored. On an app's relay (#148), only the routed apps are heard, whatever
    /// the relay sends; and a request already handled through the other client is not handled again.
    ///
    /// The order matters (#157). Delivery checks are dropped before anything is recorded, so their
    /// keys never count as senders. The `created_at` window comes before decryption. A request from
    /// a connected app is claimed in the database before it is handled. A request from any other
    /// key isn't claimed, so no stranger can fill the table: the handler refuses it whatever it
    /// asks, except `connect`, whose token is used up by the first. An event is remembered once it
    /// is admitted, so one that couldn't be decrypted or claimed is tried again when it comes back.
    ///
    /// `relay` is the relay it came from, when known: a delivery check counts only from the relay
    /// it was sent to.
    pub async fn handle_nip46_request(&self, event: Event, from_app_relay: bool, relay: Option<&RelayUrl>) -> anyhow::Result<()> {
        if event.kind != Kind::from(NIP46_KIND) || self.state.keyring.identity_of(&event.pubkey).await.is_some() {
            return Ok(());
        }
        if delivery::is_delivery_check(&event) {
            let counted = match relay {
                Some(relay) if !from_app_relay => self.handle.check_echoed(event.id, relay),
                _ => false,
            };
            if !counted {
                debug!("Ignoring a relay delivery check {} that this run did not send to that relay", event.id);
            }
            return Ok(());
        }
        if let Some(why) = self.handle.outside_window(event.created_at) {
            debug!("Ignoring NIP-46 event {} from {}: its created_at ({}) is {}", event.id, event.pubkey, event.created_at, why);
            return Ok(());
        }
        if from_app_relay && !self.handle.is_routed(&event.pubkey) {
            return Ok(());
        }
        if self.handle.seen_before(event.id) {
            return Ok(());
        }
        // The identity addressed (#103): the first `p` tag that is one of the bunker's.
        let mut addressed = None;
        for p in event.tags.public_keys() {
            if let Some(identity) = self.state.keyring.identity_of(p).await {
                addressed = Some(identity);
                break;
            }
        }
        let Some(identity) = addressed else {
            return Ok(());
        };
        let Some(signer) = self.state.keyring.signer(identity.as_deref()).await else {
            return Ok(());
        };
        // NIP-04 ciphertext carries "?iv=" (as nostr-connect tells them apart).
        let nip04 = event.content.contains("?iv=");
        let decrypted = if nip04 { signer.nip04_decrypt(&event.pubkey, &event.content) } else { signer.decrypt(&event.pubkey, &event.content) };
        drop(signer);
        let decrypted = match decrypted {
            Ok(decrypted) => decrypted,
            Err(e) => {
                warn!("Ignoring a NIP-46 event from {} that could not be decrypted: {}", event.pubkey, e);
                return Ok(());
            }
        };
        // Handled once, before or after a restart (#157). A connected app's request is claimed
        // before it is handled: one that can't be claimed isn't handled, and isn't remembered, so
        // a later copy is tried again. Claims are made no faster than `CLAIM_LIMIT` for one app,
        // which bounds how many it can hold; this runs before the request is parsed, so it holds
        // for every method, and for a request the connection's own rate limit will refuse.
        let sender = event.pubkey.to_hex();
        let connected = match self.state.db.active_nip46_connection(&sender) {
            Ok(connection) => connection.is_some(),
            Err(e) => {
                warn!("Failed to read the NIP-46 connection of {}, so its request {} is ignored: {}", event.pubkey, event.id, e);
                return Ok(());
            }
        };
        if connected {
            let now = chrono::Utc::now();
            let mut report = false;
            let claim = self.state.db.claim_nip46_event_if(
                &event.id.to_hex(),
                &sender,
                event.created_at.as_u64() as i64,
                oldest_claim_kept(now.timestamp()),
                now,
                || self.handle.may_claim(&sender, &mut report),
            );
            match claim {
                Ok(Claim::New) => {}
                Ok(Claim::Limited) => {
                    if report {
                        warn!(
                            "Ignoring NIP-46 requests from {}: it sends more than {} a minute, the most any connection may",
                            event.pubkey, CLAIM_LIMIT.per_minute
                        );
                    }
                    return Ok(());
                }
                Ok(Claim::Handled) => {
                    self.handle.remember(event.id);
                    debug!("Ignoring NIP-46 event {}: it was handled already", event.id);
                    return Ok(());
                }
                Ok(Claim::Full) => {
                    warn!("Ignoring NIP-46 event {} from {}: too many of its handled requests are kept to record another", event.id, event.pubkey);
                    return Ok(());
                }
                Err(e) => {
                    warn!("Failed to record NIP-46 event {} as handled, so it is ignored: {}", event.id, e);
                    return Ok(());
                }
            }
        }
        self.handle.remember(event.id);
        info!("Received NIP-46 request event: {}", event.id.to_hex());
        let request: Nip46Request = match serde_json::from_str(&decrypted) {
            Ok(request) => request,
            Err(e) => {
                // Not answered, but its sender is still recorded, as the handler records every
                // sender it answers: the encryption methods refuse that key as a peer.
                if let Err(record_error) = self.state.db.record_nip46_sender(&event.pubkey.to_hex(), chrono::Utc::now()).map(|_| ()) {
                    warn!("Failed to record the sender {} of a NIP-46 request: {}", event.pubkey, record_error);
                }
                return Err(e.into());
            }
        };
        let scheme = if nip04 { Scheme::Nip04 } else { Scheme::Nip44 };
        let logout = request.method == "logout";

        let response = match self.state.nip46_handler.handle_for(request, event.pubkey, scheme, identity.clone()).await {
            Nip46Outcome::Reply(response) => response,
            Nip46Outcome::Held { notice: Some(notice), .. } => notice,
            // Held, and the console's address is unknown: the app just waits for the answer.
            Nip46Outcome::Held { notice: None, .. } => return Ok(()),
            // A copy of a request already held (#155): its answer comes once, when it is decided.
            Nip46Outcome::AlreadyHeld { .. } => return Ok(()),
        };
        let Some(signer) = self.state.keyring.signer(identity.as_deref()).await else {
            return Ok(());
        };
        let sent = self.handle.respond(&signer, event.pubkey, scheme, &response).await;
        drop(signer);
        // A logout ended the connection: once its answer is out, its app's relays may go (#148).
        if logout {
            sync_app_relays(&self.state).await;
        }
        sent
    }
}

/// Makes the relays the bunker listens on for apps connected from their own codes (#148) match the
/// connections still active. Called when one is made or revoked, after a logout, at start, and
/// every few seconds (`main.rs`), which catches every other way a connection ends. A failure is
/// logged: a relay kept too long hears only requests the handler refuses.
pub async fn sync_app_relays(state: &AppState) {
    let Some(handle) = state.relay_handle().await else {
        return;
    };
    let routes = match state.db.nostrconnect_routes(chrono::Utc::now()) {
        Ok(routes) => routes,
        Err(e) => {
            warn!("Failed to read the relays of apps connected from their own codes: {}", e);
            return;
        }
    };
    let routes = routes.into_iter().filter_map(|(client, relays)| PublicKey::from_hex(&client).ok().map(|key| (key, relays))).collect();
    if let Err(e) = handle.set_routes(routes).await {
        warn!("Failed to update the relays of apps connected from their own codes: {}", e);
    }
}

/// Sends answers decided later (#102) through the running relay client. With none (NIP-46 off,
/// or not started yet) they are logged and dropped: the app gets nothing, as after a restart.
pub async fn deliver(state: &AppState, replies: Vec<LaterReply>) {
    if replies.is_empty() {
        return;
    }
    let Some(handle) = state.relay_handle().await else {
        warn!("{} NIP-46 answers could not be sent: the relay client is not running", replies.len());
        return;
    };
    for reply in replies {
        // Answered as the identity the request was addressed to (#103).
        let Some(signer) = state.keyring.signer(reply.identity.as_deref()).await else {
            warn!("A NIP-46 answer to {} could not be sent: its identity is not unlocked", reply.client_pubkey);
            continue;
        };
        if let Err(e) = handle.respond(&signer, reply.client_pubkey, reply.scheme, &reply.response).await {
            warn!("Failed to send a NIP-46 answer to {}: {}", reply.client_pubkey, e);
        }
    }
}
