#[path = "../support/ports.rs"]
mod ports;

use bunker::db::Database;
use bunker::relay::RelayClient;
use bunker::signer::Signer;
use bunker::state::AppState;
use bunker::config::Config;
use nostr::prelude::*;

#[tokio::test]
async fn test_relay_client_new() {
    let keys = Keys::generate();
    let signer = Signer::new(keys.secret_key().clone());
    let db = Database::new(":memory:").unwrap();
    let relays = vec!["ws://relay.threenine.services ".to_string()];
    
    let config = Config {
        port: 3000,
        db_path: ":memory:".to_string(),
        relay_urls: relays.clone(),
        nip46_enabled: true,
        version: "0.0.0".to_string(),
        admin_pubkey: None,
        proxy_secret: None,
        approval_timeout_minutes: bunker::config::DEFAULT_APPROVAL_TIMEOUT_MINUTES,
        console_url: None,
        relay_check_seconds: bunker::config::DEFAULT_RELAY_CHECK_SECONDS,
        nip46_window_minutes: bunker::config::DEFAULT_NIP46_WINDOW_MINUTES,
        member_proof: bunker::config::MemberProofMode::Off,
    };
    let state = AppState::new(signer, db, config);
    let client = RelayClient::new(relays, state).await;
    assert!(client.is_ok());
}

#[tokio::test]
async fn test_relay_client_empty_relays() {
    let keys = Keys::generate();
    let signer = Signer::new(keys.secret_key().clone());
    let db = Database::new(":memory:").unwrap();
    let relays = vec![];
    
    let config = Config {
        port: 3000,
        db_path: ":memory:".to_string(),
        relay_urls: relays.clone(),
        nip46_enabled: true,
        version: "0.0.0".to_string(),
        admin_pubkey: None,
        proxy_secret: None,
        approval_timeout_minutes: bunker::config::DEFAULT_APPROVAL_TIMEOUT_MINUTES,
        console_url: None,
        relay_check_seconds: bunker::config::DEFAULT_RELAY_CHECK_SECONDS,
        nip46_window_minutes: bunker::config::DEFAULT_NIP46_WINDOW_MINUTES,
        member_proof: bunker::config::MemberProofMode::Off,
    };
    let state = AppState::new(signer, db, config);
    let client = RelayClient::new(relays, state).await;
    assert!(client.is_ok());
}

// set_relays (#78): an administrator's new list applies to the running client without a restart.
mod set_relays {
    use super::*;
    use bunker::relay::NIP46_KIND;
    use nostr_sdk::{Client, RelayPoolNotification, RelayStatus};
    use std::time::Duration;

    /// NIP-46 on, with no relays from NIP46_RELAYS: as a bunker managed from the console starts.
    fn state() -> (AppState, Keys) {
        let keys = Keys::generate();
        let config = Config {
            port: 0,
            db_path: ":memory:".to_string(),
            relay_urls: vec![],
            nip46_enabled: true,
            version: "0.0.0".to_string(),
            admin_pubkey: None,
            proxy_secret: None,
            approval_timeout_minutes: bunker::config::DEFAULT_APPROVAL_TIMEOUT_MINUTES,
            console_url: None,
            relay_check_seconds: bunker::config::DEFAULT_RELAY_CHECK_SECONDS,
            nip46_window_minutes: bunker::config::DEFAULT_NIP46_WINDOW_MINUTES,
            member_proof: bunker::config::MemberProofMode::Off,
        };
        (AppState::new(Signer::new(keys.secret_key().clone()), Database::new(":memory:").unwrap(), config), keys)
    }

    /// The relays the pool holds, and which of them are connected, once `done` holds (or 10 s).
    async fn pool_until(state: &AppState, done: impl Fn(&[(String, bool)]) -> bool) -> Vec<(String, bool)> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let pool = state.relay_pool().await.expect("the client registered its pool");
            let mut relays: Vec<(String, bool)> = pool
                .relays()
                .await
                .into_iter()
                .map(|(url, relay)| (url.to_string(), relay.status() == RelayStatus::Connected))
                .collect();
            relays.sort();
            if done(&relays) || tokio::time::Instant::now() > deadline {
                return relays;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Whether a NIP-46 request sent through `relay` is answered by the bunker: proof the
    /// subscription reached that relay. Unconnected, so the answer is an error, but an answer.
    async fn answered_through(relay: &str, bunker: PublicKey) -> bool {
        let keys = Keys::generate();
        let client = Client::builder().signer(keys.clone()).build();
        client.add_relay(relay).await.unwrap();
        client.connect().await;
        client.wait_for_connection(Duration::from_secs(5)).await;
        client.subscribe(Filter::new().kind(Kind::from(NIP46_KIND)).pubkey(keys.public_key()), None).await.unwrap();
        let mut notifications = client.notifications();
        let body = serde_json::json!({ "id": "p", "method": "ping", "params": [] }).to_string();
        let content = nip44::encrypt(keys.secret_key(), &bunker, body, nip44::Version::V2).unwrap();
        let request = EventBuilder::new(Kind::from(NIP46_KIND), content).tag(Tag::public_key(bunker)).sign_with_keys(&keys).unwrap();
        client.send_event(request).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Ok(notification) = notifications.recv().await {
                if let RelayPoolNotification::Event { event, .. } = notification {
                    if event.kind == Kind::from(NIP46_KIND) && event.pubkey == bunker {
                        return true;
                    }
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    #[tokio::test]
    async fn adds_and_removes_relays_on_a_running_client_and_answers_through_the_new_ones() {
        let first = crate::ports::run_mock_relay().await;
        let second = crate::ports::run_mock_relay().await;
        let (state, keys) = state();

        // Started with no relays (NIP-46 on, nothing configured yet): it must still run.
        let client = RelayClient::new(vec![], state.clone()).await.unwrap();
        let handle = client.handle();
        let running = tokio::spawn(async move { client.run().await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!running.is_finished(), "the client keeps running with no relays");
        assert!(state.relay_handle().await.is_some(), "the handle is in the state for the API");

        handle.set_relays(&[first.url()]).await.unwrap();
        let relays = pool_until(&state, |r| r.iter().all(|(_, up)| *up)).await;
        assert_eq!(relays, vec![(first.url(), true)]);
        assert!(answered_through(&first.url(), keys.public_key()).await, "subscribed on the relay added");

        // Replaced: the first is dropped, the second added.
        handle.set_relays(&[second.url()]).await.unwrap();
        let relays = pool_until(&state, |r| r.len() == 1 && r.iter().all(|(_, up)| *up)).await;
        assert_eq!(relays, vec![(second.url(), true)]);
        assert!(answered_through(&second.url(), keys.public_key()).await, "subscribed on the relay that replaced it");
        assert!(!answered_through(&first.url(), keys.public_key()).await, "no longer listening on the relay removed");

        // Both, then none.
        handle.set_relays(&[first.url(), second.url()]).await.unwrap();
        let relays = pool_until(&state, |r| r.len() == 2 && r.iter().all(|(_, up)| *up)).await;
        assert_eq!(relays.len(), 2);
        handle.set_relays(&[]).await.unwrap();
        assert!(pool_until(&state, |r| r.is_empty()).await.is_empty());
        assert!(!running.is_finished());
    }
}

// Requests and the replay guard (#157): delivery checks never handled, the created_at window, a
// request handled once from any number of relays and across a restart, and an event that can't be
// decrypted not remembered.
mod requests {
    use super::*;
    use bunker::delivery::DELIVERY_CHECK_TAG;
    use bunker::nip46::{hash_secret, sign_permission, Nip46Request};
    use bunker::registry::Role;
    use bunker::relay::NIP46_KIND;
    use chrono::Utc;

    struct Bunker {
        state: AppState,
        client: RelayClient,
    }

    /// A bunker on the database at `path`, with no relays: requests are fed to it directly.
    async fn bunker(path: &str, keys: &Keys) -> Bunker {
        let config = Config {
            port: 0,
            db_path: path.to_string(),
            relay_urls: vec![],
            nip46_enabled: true,
            version: "0.0.0".to_string(),
            admin_pubkey: None,
            proxy_secret: None,
            approval_timeout_minutes: bunker::config::DEFAULT_APPROVAL_TIMEOUT_MINUTES,
            console_url: None,
            relay_check_seconds: bunker::config::DEFAULT_RELAY_CHECK_SECONDS,
            nip46_window_minutes: bunker::config::DEFAULT_NIP46_WINDOW_MINUTES,
            member_proof: bunker::config::MemberProofMode::Off,
        };
        let state = AppState::new(Signer::new(keys.secret_key().clone()), Database::new(path).unwrap(), config);
        let client = RelayClient::new(vec![], state.clone()).await.unwrap();
        Bunker { state, client }
    }

    /// An app connected to `b` that may sign kind 1.
    async fn connected_app(b: &Bunker, bunker_keys: &Keys) -> Keys {
        let member = Keys::generate();
        b.state.db.add_team_member("Member", &member.public_key().to_hex(), Role::Signer).unwrap();
        let secret = format!("secret-{}", uuid::Uuid::new_v4());
        let now = Utc::now();
        b.state
            .db
            .create_nip46_token(&hash_secret(&secret), &member.public_key().to_hex(), "admin", "test", &[sign_permission(1)], now, now + chrono::Duration::hours(1))
            .unwrap();
        let app = Keys::generate();
        let connect = Nip46Request { id: "c".into(), method: "connect".into(), params: vec![bunker_keys.public_key().to_hex(), secret] };
        let answer = b.state.nip46_handler.handle_request(connect, app.public_key()).await;
        assert_eq!(answer.result.as_deref(), Some("ack"), "{:?}", answer.error);
        app
    }

    /// A kind 24133 request from `app` to `bunker`, NIP-44 encrypted, created `age_secs` ago
    /// (negative: in the future).
    fn request_event(app: &Keys, bunker: &PublicKey, method: &str, params: Vec<String>, age_secs: i64) -> Event {
        let body = serde_json::json!({ "id": "r1", "method": method, "params": params }).to_string();
        let content = nip44::encrypt(app.secret_key(), bunker, body, nip44::Version::V2).unwrap();
        let created_at = Timestamp::from((Timestamp::now().as_u64() as i64 - age_secs) as u64);
        EventBuilder::new(Kind::from(NIP46_KIND), content).tag(Tag::public_key(*bunker)).custom_created_at(created_at).sign_with_keys(app).unwrap()
    }

    fn sign_request(app: &Keys, bunker: &PublicKey, age_secs: i64) -> Event {
        let unsigned = EventBuilder::new(Kind::TextNote, "hello").build(app.public_key());
        request_event(app, bunker, "sign_event", vec![serde_json::to_string(&unsigned).unwrap()], age_secs)
    }

    #[tokio::test]
    async fn the_same_request_from_several_relays_is_signed_once() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let app = connected_app(&b, &keys).await;
        let request = sign_request(&app, &keys.public_key(), 0);

        // No relay takes the answer, so each call reports that; the request is still handled.
        let _ = b.client.handle_nip46_request(request.clone(), false, None).await;
        let _ = b.client.handle_nip46_request(request.clone(), false, None).await;
        let _ = b.client.handle_nip46_request(request, true, None).await;
        assert_eq!(b.state.db.signature_count().unwrap(), 1);
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 1);
    }

    #[tokio::test]
    async fn one_app_claims_no_faster_than_the_highest_rate_limit_and_another_is_unaffected() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let app = connected_app(&b, &keys).await;
        let burst = i64::from(bunker::relay::CLAIM_LIMIT.burst);
        let started = std::time::Instant::now();

        // A copy of a handled request costs nothing, however often a relay sends it.
        let first = request_event(&app, &keys.public_key(), "ping", vec![], 0);
        for _ in 0..burst * 2 {
            let _ = b.client.handle_nip46_request(first.clone(), false, None).await;
        }
        // `ping` is not counted by the connection's own rate limit; it is still claimed, up to the
        // burst and what the bucket refilled meanwhile.
        let sent = burst * 5;
        for _ in 0..sent {
            let _ = b.client.handle_nip46_request(request_event(&app, &keys.public_key(), "ping", vec![], 0), false, None).await;
        }
        let refilled = (started.elapsed().as_secs_f64() * f64::from(bunker::relay::CLAIM_LIMIT.per_minute) / 60.0).ceil() as i64;
        let claimed = b.state.db.nip46_handled_event_count().unwrap();
        assert!(claimed >= burst, "{}", claimed);
        assert!(claimed <= burst + refilled, "{} claimed, with {} refilled", claimed, refilled);
        // Holds unless this machine took most of a minute over the loop.
        assert!(claimed < sent || refilled >= sent - burst, "{} of {} claimed", claimed, sent);

        let other = connected_app(&b, &keys).await;
        let _ = b.client.handle_nip46_request(sign_request(&other, &keys.public_key(), 0), false, None).await;
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), claimed + 1);
        assert_eq!(b.state.db.signature_count().unwrap(), 1, "another app is still answered");
    }

    #[tokio::test]
    async fn a_request_answered_before_a_restart_is_not_answered_again_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.db").to_str().unwrap().to_string();
        let keys = Keys::generate();
        let first = bunker(&path, &keys).await;
        let app = connected_app(&first, &keys).await;
        let answered = sign_request(&app, &keys.public_key(), 60);
        let _ = first.client.handle_nip46_request(answered.clone(), false, None).await;
        assert_eq!(first.state.db.signature_count().unwrap(), 1);
        drop(first);

        // The restarted bunker's look-back brings the same event back, and a new one sent while it
        // was down.
        let second = bunker(&path, &keys).await;
        let _ = second.client.handle_nip46_request(answered, false, None).await;
        assert_eq!(second.state.db.signature_count().unwrap(), 1, "not signed a second time");
        let sent_meanwhile = sign_request(&app, &keys.public_key(), 120);
        let _ = second.client.handle_nip46_request(sent_meanwhile, false, None).await;
        assert_eq!(second.state.db.signature_count().unwrap(), 2, "a request inside the window is answered after the restart");
    }

    #[tokio::test]
    async fn requests_outside_the_created_at_window_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let app = connected_app(&b, &keys).await;
        let window = i64::from(bunker::config::DEFAULT_NIP46_WINDOW_MINUTES) * 60;
        let ahead = bunker::relay::MAX_CLOCK_AHEAD_SECS as i64;

        for age in [window + 30, -(ahead + 30)] {
            let _ = b.client.handle_nip46_request(sign_request(&app, &keys.public_key(), age), false, None).await;
        }
        assert_eq!(b.state.db.signature_count().unwrap(), 0);
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 0, "ignored before anything is recorded");

        for age in [window - 30, -(ahead - 30)] {
            let _ = b.client.handle_nip46_request(sign_request(&app, &keys.public_key(), age), false, None).await;
        }
        assert_eq!(b.state.db.signature_count().unwrap(), 2, "just inside the window, both ends");
    }

    #[tokio::test]
    async fn a_delivery_check_is_never_handled_as_a_request_or_recorded_as_a_sender() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let stranger = Keys::generate();
        let body = serde_json::json!({ "id": "x", "method": "ping", "params": [] }).to_string();
        let content = nip44::encrypt(stranger.secret_key(), &keys.public_key(), body, nip44::Version::V2).unwrap();
        // Even a readable request is dropped when it carries the tag: from an earlier run, say.
        let check = EventBuilder::new(Kind::from(NIP46_KIND), content)
            .tag(Tag::public_key(keys.public_key()))
            .tag(Tag::hashtag(DELIVERY_CHECK_TAG))
            .sign_with_keys(&stranger)
            .unwrap();

        b.client.handle_nip46_request(check, false, None).await.unwrap();
        assert!(!b.state.db.is_nip46_client(&stranger.public_key().to_hex()).unwrap(), "its key is never recorded as a sender");
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 0);
        assert_eq!(b.state.db.signature_count().unwrap(), 0);
    }

    #[tokio::test]
    async fn a_request_from_a_key_with_no_connection_is_never_claimed_so_no_stranger_can_fill_the_table() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let stranger = Keys::generate();
        for _ in 0..5 {
            let _ = b.client.handle_nip46_request(sign_request(&stranger, &keys.public_key(), 0), false, None).await;
        }
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 0);
        assert_eq!(b.state.db.signature_count().unwrap(), 0, "refused: not connected");

        // A connected app's requests are still claimed and answered.
        let app = connected_app(&b, &keys).await;
        let _ = b.client.handle_nip46_request(sign_request(&app, &keys.public_key(), 0), false, None).await;
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 1);
        assert_eq!(b.state.db.signature_count().unwrap(), 1);
    }

    #[test]
    fn claims_are_kept_for_the_largest_window_whatever_window_is_in_force() {
        let now = 1_800_000_000;
        let largest = i64::from(*bunker::config::NIP46_WINDOW_MINUTES.end()) * 60;
        assert_eq!(bunker::relay::oldest_claim_kept(now), now - largest - bunker::relay::MAX_CLOCK_AHEAD_SECS as i64);
    }

    #[tokio::test]
    async fn an_event_that_cannot_be_decrypted_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::generate();
        let b = bunker(dir.path().join("b.db").to_str().unwrap(), &keys).await;
        let app = Keys::generate();
        let garbled = EventBuilder::new(Kind::from(NIP46_KIND), "not ciphertext").tag(Tag::public_key(keys.public_key())).sign_with_keys(&app).unwrap();

        b.client.handle_nip46_request(garbled, false, None).await.unwrap();
        assert_eq!(b.state.db.nip46_handled_event_count().unwrap(), 0, "not claimed, so a readable copy would still be handled");
    }
}

// The delivery tracker (#157), on its own: misses counted per round, a fresh subscription after 2,
// an echo resetting it, and relays never confirmed reported as unknown.
mod delivery_tracker {
    use bunker::delivery::{DeliveryTracker, MISSES_BEFORE_RESUBSCRIBE};
    use chrono::Utc;
    use nostr::prelude::*;

    fn url(s: &str) -> RelayUrl {
        RelayUrl::parse(s).unwrap()
    }

    fn check(n: u8) -> EventId {
        EventId::from_hex(&format!("{:02x}", n).repeat(32)).unwrap()
    }

    #[test]
    fn a_relay_that_echoed_then_misses_two_checks_is_sent_the_subscription_again() {
        assert_eq!(MISSES_BEFORE_RESUBSCRIBE, 2);
        let a = url("wss://a.example");
        let relays = vec![a.clone()];
        let mut tracker = DeliveryTracker::new();

        assert!(tracker.start_round(&relays, &relays).is_empty());
        tracker.sent(a.clone(), check(1));
        assert_eq!(tracker.status(&a).unwrap().delivering, None, "not known until it echoes");
        assert!(tracker.echoed(check(1), &a, Utc::now()));
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(true));

        // Two rounds without an echo.
        assert!(tracker.start_round(&relays, &relays).is_empty());
        tracker.sent(a.clone(), check(2));
        assert!(tracker.start_round(&relays, &relays).is_empty(), "one miss");
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(true));
        tracker.sent(a.clone(), check(3));
        assert_eq!(tracker.start_round(&relays, &relays), vec![a.clone()], "the second miss");
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(false));
        assert!(tracker.status(&a).unwrap().last_echo.is_some());

        // A late echo of a check already given up on doesn't count; a new one does.
        tracker.sent(a.clone(), check(4));
        assert!(!tracker.echoed(check(2), &a, Utc::now()));
        assert!(tracker.echoed(check(4), &a, Utc::now()));
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(true));
    }

    #[test]
    fn a_copy_of_a_check_through_another_relay_does_not_count_for_the_relay_it_was_sent_to() {
        let (a, b) = (url("wss://a.example"), url("wss://b.example"));
        let relays = vec![a.clone(), b.clone()];
        let mut tracker = DeliveryTracker::new();
        tracker.start_round(&relays, &relays);
        tracker.sent(a.clone(), check(1));
        tracker.echoed(check(1), &a, Utc::now());

        // A's next check is silent on A, but someone republishes it on B.
        tracker.start_round(&relays, &relays);
        tracker.sent(a.clone(), check(2));
        assert!(!tracker.echoed(check(2), &b, Utc::now()), "not A's echo");
        tracker.start_round(&relays, &relays);
        tracker.sent(a.clone(), check(3));
        assert!(!tracker.echoed(check(3), &b, Utc::now()));
        assert_eq!(tracker.start_round(&relays, &relays), vec![a.clone()], "A still missed both");
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(false));
    }

    #[test]
    fn a_relay_that_never_echoed_is_never_resubscribed_or_reported_failing() {
        let a = url("wss://a.example");
        let relays = vec![a.clone()];
        let mut tracker = DeliveryTracker::new();
        for n in 1..=6 {
            assert!(tracker.start_round(&relays, &relays).is_empty());
            tracker.sent(a.clone(), check(n));
        }
        assert_eq!(tracker.status(&a).unwrap().delivering, None);
    }

    #[test]
    fn a_disconnected_relay_misses_nothing_and_a_removed_one_is_forgotten() {
        let a = url("wss://a.example");
        let mut tracker = DeliveryTracker::new();
        tracker.start_round(std::slice::from_ref(&a), std::slice::from_ref(&a));
        tracker.sent(a.clone(), check(1));
        tracker.echoed(check(1), &a, Utc::now());
        for n in 2..=5 {
            tracker.sent(a.clone(), check(n));
            assert!(tracker.start_round(&[], std::slice::from_ref(&a)).is_empty(), "the pool already reports it down");
        }
        assert_eq!(tracker.status(&a).unwrap().delivering, Some(true));

        tracker.start_round(&[], &[]);
        assert!(tracker.status(&a).is_none());
        assert!(tracker.statuses().is_empty());
    }
}

// The delivery check over a real relay (#157): checks come back, a relay that keeps its socket
// open and stops delivering is marked and sent the subscription again, and recovers.
mod delivery_over_a_relay {
    use super::*;
    use bunker::health::{check_relays, CheckStatus};
    use nostr::util::BoxedFuture;
    use nostr_relay_builder::prelude::*;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Accepts events while `open` is true; otherwise refuses them, with the socket still up.
    #[derive(Debug)]
    struct Valve(Arc<AtomicBool>);

    impl WritePolicy for Valve {
        fn admit_event<'a>(&'a self, _event: &'a Event, _addr: &'a SocketAddr) -> BoxedFuture<'a, PolicyResult> {
            let open = self.0.load(Ordering::SeqCst);
            Box::pin(async move { if open { PolicyResult::Accept } else { PolicyResult::Reject("quiet".into()) } })
        }
    }

    async fn relay_with_valve() -> (LocalRelay, Arc<AtomicBool>) {
        let open = Arc::new(AtomicBool::new(true));
        for _ in 0..crate::ports::ATTEMPTS {
            let builder = RelayBuilder::default().port(crate::ports::free_port()).write_policy(Valve(open.clone()));
            if let Ok(relay) = LocalRelay::run(builder).await {
                return (relay, open);
            }
        }
        panic!("the test relay did not start");
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {}", what);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn a_quiet_relay_is_marked_resubscribed_and_recovers() {
        let (relay, open) = relay_with_valve().await;
        let keys = Keys::generate();
        let config = Config {
            port: 0,
            db_path: ":memory:".to_string(),
            relay_urls: vec![],
            nip46_enabled: true,
            version: "0.0.0".to_string(),
            admin_pubkey: None,
            proxy_secret: None,
            approval_timeout_minutes: bunker::config::DEFAULT_APPROVAL_TIMEOUT_MINUTES,
            console_url: None,
            relay_check_seconds: bunker::config::DEFAULT_RELAY_CHECK_SECONDS,
            nip46_window_minutes: bunker::config::DEFAULT_NIP46_WINDOW_MINUTES,
            member_proof: bunker::config::MemberProofMode::Off,
        };
        let state = AppState::new(Signer::new(keys.secret_key().clone()), Database::new(":memory:").unwrap(), config);
        let client = RelayClient::new(vec![], state.clone()).await.unwrap();
        let handle = client.handle();
        let running = tokio::spawn(async move { client.run().await });
        // Saved, as the console saves them, so the health check reads them; then applied.
        state.db.replace_bunker_relays(&[relay.url()], "admin", chrono::Utc::now()).unwrap();
        handle.set_relays(&[relay.url()]).await.unwrap();
        let url = RelayUrl::parse(&relay.url()).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !bunker::health::connected_relays(&state).await.contains(&url) {
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for the relay to connect");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The subscription goes out once the relay connects.
        tokio::time::sleep(Duration::from_millis(300)).await;

        // A check comes back.
        handle.check_delivery().await;
        until("the first echo", || handle.delivery().get(&url).and_then(|s| s.delivering) == Some(true)).await;
        assert_eq!(check_relays(&state).await.status, CheckStatus::Pass);
        assert_eq!(state.db.nip46_handled_event_count().unwrap(), 0, "checks are never handled as requests");
        assert_eq!(state.db.signature_count().unwrap(), 0);

        // The relay stops delivering with its socket open: 2 rounds without an echo.
        open.store(false, Ordering::SeqCst);
        handle.check_delivery().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        handle.check_delivery().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        handle.check_delivery().await;
        let status = handle.delivery()[&url];
        assert_eq!(status.delivering, Some(false));
        let check = check_relays(&state).await;
        assert_eq!(check.status, CheckStatus::Fail, "{}", check.detail);
        assert!(check.detail.contains("Connected but not delivering"), "{}", check.detail);
        assert!(check.relays.unwrap()[0].connected, "the pool still reports it connected");

        // It delivers again.
        open.store(true, Ordering::SeqCst);
        handle.check_delivery().await;
        until("an echo after recovering", || handle.delivery().get(&url).and_then(|s| s.delivering) == Some(true)).await;
        assert_eq!(check_relays(&state).await.status, CheckStatus::Pass);
        running.abort();
        relay.shutdown();
    }
}
