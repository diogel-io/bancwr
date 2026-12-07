use std::env;
use std::sync::Mutex;
use bunker::config::{member_proof_mode, proxy_secret, version_or_default, Config, ConfigError, MemberProofMode, DEFAULT_MEMBER_PROOF, DEFAULT_VERSION};
use nostr::prelude::*;

static ENV_MUTEX: Mutex<()> = Mutex::new(());

/// Holds the environment for one test, with member proof off unless the test sets it: member proof,
/// on by default, needs BANCWR_CONSOLE_URL, which most tests here don't set (#151).
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    let lock = ENV_MUTEX.lock().unwrap_or_else(|p| p.into_inner());
    env::set_var("BANCWR_MEMBER_PROOF", "off");
    lock
}

#[test]
fn test_load_needs_no_key() {
    // The signing key is not configuration since #94: it is encrypted at rest and unlocked by
    // key_store. Loading never reads BUNKER_NSEC or BUNKER_NSEC_FILE.
    let _lock = lock_env();
    env::remove_var("BUNKER_NSEC");
    env::remove_var("BUNKER_NSEC_FILE");
    assert!(Config::load().is_ok());

    env::set_var("BUNKER_NSEC", "not a key");
    assert!(Config::load().is_ok(), "an invalid plain key is not Config's to judge");
    env::remove_var("BUNKER_NSEC");
}

#[test]
fn test_load_port_from_env() {
    let _lock = lock_env();
    env::set_var("BUNKER_PORT", "4000");

    let config = Config::load().expect("Should load config");
    assert_eq!(config.port, 4000);

    env::remove_var("BUNKER_PORT");
}

#[test]
fn test_default_port() {
    let _lock = lock_env();
    env::remove_var("BUNKER_PORT");

    let config = Config::load().expect("Should load config");
    assert_eq!(config.port, 3000);
}

#[test]
fn test_version_or_default() {
    assert_eq!(version_or_default(Some("0.1.0-49".to_string())), "0.1.0-49");
    assert_eq!(version_or_default(Some(" 0.1.0 \n".to_string())), "0.1.0");
    assert_eq!(version_or_default(None), DEFAULT_VERSION);
    assert_eq!(version_or_default(Some("  ".to_string())), DEFAULT_VERSION);
    assert_eq!(DEFAULT_VERSION, "0.0.0");
}

#[test]
fn test_load_version_from_env() {
    let _lock = lock_env();
    env::set_var("BANCWR_VERSION", "0.1.0-49");

    let config = Config::load().expect("Should load config from env");
    assert_eq!(config.version, "0.1.0-49");

    env::remove_var("BANCWR_VERSION");
}

#[test]
fn test_default_version_when_unset() {
    let _lock = lock_env();
    env::remove_var("BANCWR_VERSION");

    let config = Config::load().expect("Should load config from env");
    assert_eq!(config.version, "0.0.0");
}

#[test]
fn test_admin_pubkey_is_canonicalised() {
    let _lock = lock_env();
    let admin = Keys::generate();
    env::set_var("BANCWR_ADMIN_PUBKEY", admin.public_key().to_bech32().unwrap());

    let config = Config::load().expect("Should load config");
    assert_eq!(config.admin_pubkey, Some(admin.public_key().to_hex()));

    env::set_var("BANCWR_ADMIN_PUBKEY", "  ");
    assert_eq!(Config::load().unwrap().admin_pubkey, None, "blank means unset");

    env::remove_var("BANCWR_ADMIN_PUBKEY");
    assert_eq!(Config::load().unwrap().admin_pubkey, None);
}

#[test]
fn test_admin_pubkey_must_be_a_key_and_not_the_bunkers() {
    let _lock = lock_env();
    let bunker = Keys::generate();

    env::set_var("BANCWR_ADMIN_PUBKEY", "npub1notakey");
    assert!(matches!(Config::load(), Err(ConfigError::InvalidAdminPubkey)));

    // Checked once the key is unlocked, or against the key file's public key while locked.
    env::set_var("BANCWR_ADMIN_PUBKEY", bunker.public_key().to_bech32().unwrap());
    let config = Config::load().expect("a valid key loads");
    assert!(matches!(
        config.check_admin_pubkey(&bunker.public_key().to_hex()),
        Err(ConfigError::AdminPubkeyIsBunkerKey)
    ));
    assert!(config.check_admin_pubkey(&Keys::generate().public_key().to_hex()).is_ok());

    env::remove_var("BANCWR_ADMIN_PUBKEY");
    assert!(Config::load().unwrap().check_admin_pubkey(&bunker.public_key().to_hex()).is_ok(), "unset is fine");
}

#[test]
fn test_proxy_secret_is_required_to_start() {
    let _lock = lock_env();

    env::remove_var("BANCWR_PROXY_SECRET");
    let config = Config::load().expect("loads without it");
    assert!(matches!(config.require_proxy_secret(), Err(ConfigError::MissingProxySecret)));

    env::set_var("BANCWR_PROXY_SECRET", "short");
    assert!(matches!(Config::load(), Err(ConfigError::ProxySecretTooShort)));

    env::set_var("BANCWR_PROXY_SECRET", "s".repeat(32));
    assert!(Config::load().unwrap().require_proxy_secret().is_ok());

    env::remove_var("BANCWR_PROXY_SECRET");
}

#[test]
fn the_approval_timeout_defaults_to_30_minutes_and_must_be_1_to_1440() {
    use bunker::config::approval_timeout_minutes;
    assert_eq!(approval_timeout_minutes(None).unwrap(), 30);
    assert_eq!(approval_timeout_minutes(Some("  ".into())).unwrap(), 30);
    assert_eq!(approval_timeout_minutes(Some("1".into())).unwrap(), 1);
    assert_eq!(approval_timeout_minutes(Some(" 1440 ".into())).unwrap(), 1440);
    for bad in ["0", "1441", "-5", "ten", "1.5"] {
        assert!(approval_timeout_minutes(Some(bad.into())).is_err(), "{}", bad);
    }
}

#[test]
fn the_console_url_is_an_https_origin_or_http_on_this_machine() {
    use bunker::config::console_url;
    assert_eq!(console_url(None).unwrap(), None);
    assert_eq!(console_url(Some("".into())).unwrap(), None);
    assert_eq!(console_url(Some("https://bancwr.example/".into())).unwrap().as_deref(), Some("https://bancwr.example"));
    assert_eq!(console_url(Some("https://bancwr.example:8443".into())).unwrap().as_deref(), Some("https://bancwr.example:8443"));
    assert_eq!(console_url(Some("http://localhost:3001".into())).unwrap().as_deref(), Some("http://localhost:3001"));
    for bad in ["http://bancwr.example", "bancwr.example", "https://bancwr.example/console", "ftp://x", "https://"] {
        assert!(console_url(Some(bad.into())).is_err(), "{}", bad);
    }
}

#[test]
fn relay_checks_default_to_every_180_seconds_and_must_be_60_to_3600() {
    use bunker::config::relay_check_seconds;
    assert_eq!(relay_check_seconds(None).unwrap(), 180);
    assert_eq!(relay_check_seconds(Some(" ".into())).unwrap(), 180);
    assert_eq!(relay_check_seconds(Some("60".into())).unwrap(), 60);
    assert_eq!(relay_check_seconds(Some(" 3600 ".into())).unwrap(), 3600);
    for bad in ["59", "3601", "0", "-1", "three", "90.5"] {
        assert!(relay_check_seconds(Some(bad.into())).is_err(), "{}", bad);
    }
}

#[test]
fn the_nip46_window_defaults_to_10_minutes_and_must_be_1_to_60() {
    use bunker::config::nip46_window_minutes;
    assert_eq!(nip46_window_minutes(None).unwrap(), 10);
    assert_eq!(nip46_window_minutes(Some("".into())).unwrap(), 10);
    assert_eq!(nip46_window_minutes(Some("1".into())).unwrap(), 1);
    assert_eq!(nip46_window_minutes(Some("60".into())).unwrap(), 60);
    for bad in ["0", "61", "-10", "ten", "2.5"] {
        assert!(nip46_window_minutes(Some(bad.into())).is_err(), "{}", bad);
    }
}

// Member proof (#151): on by default; `off` only for an older console during an upgrade.
#[test]
fn member_proof_is_on_by_default_and_takes_required_or_off() {
    assert_eq!(DEFAULT_MEMBER_PROOF, MemberProofMode::Required);
    assert_eq!(member_proof_mode(None).unwrap(), DEFAULT_MEMBER_PROOF);
    assert_eq!(member_proof_mode(Some("  ".into())).unwrap(), DEFAULT_MEMBER_PROOF);
    assert_eq!(member_proof_mode(Some("required".into())).unwrap(), MemberProofMode::Required);
    assert_eq!(member_proof_mode(Some(" off ".into())).unwrap(), MemberProofMode::Off);
    for bad in ["on", "Required", "true", "optional"] {
        assert!(matches!(member_proof_mode(Some(bad.into())), Err(ConfigError::InvalidMemberProof)), "{bad}");
    }
}

#[test]
fn member_proof_required_needs_the_console_url() {
    let _lock = lock_env();
    env::remove_var("BANCWR_CONSOLE_URL");
    env::set_var("BANCWR_MEMBER_PROOF", "required");
    assert!(matches!(Config::load(), Err(ConfigError::MemberProofNeedsConsoleUrl)));

    env::set_var("BANCWR_CONSOLE_URL", "http://localhost:3001");
    assert_eq!(Config::load().unwrap().member_proof, MemberProofMode::Required);

    env::set_var("BANCWR_MEMBER_PROOF", "sometimes");
    assert!(matches!(Config::load(), Err(ConfigError::InvalidMemberProof)));

    // Unset is the default, required, which needs the console's address.
    env::remove_var("BANCWR_MEMBER_PROOF");
    env::remove_var("BANCWR_CONSOLE_URL");
    assert!(matches!(Config::load(), Err(ConfigError::MemberProofNeedsConsoleUrl)));

    env::set_var("BANCWR_MEMBER_PROOF", "off");
    assert_eq!(Config::load().unwrap().member_proof, MemberProofMode::Off);
}

#[test]
fn the_proxy_secret_can_come_from_a_file() {
    let long = "a".repeat(64);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("proxy-secret");
    std::fs::write(&path, format!("{long}\n")).unwrap();
    let file = Some(path.to_string_lossy().to_string());

    assert_eq!(proxy_secret(None, file.clone()).unwrap(), Some(long.clone()));
    assert_eq!(proxy_secret(Some(long.clone()), None).unwrap(), Some(long.clone()));
    assert_eq!(proxy_secret(None, None).unwrap(), None);
    assert!(matches!(proxy_secret(Some(long.clone()), file), Err(ConfigError::ProxySecretSetTwice)));
    let missing = dir.path().join("missing").to_string_lossy().to_string();
    assert!(matches!(proxy_secret(None, Some(missing)), Err(ConfigError::ProxySecretFileUnreadable(_))));

    std::fs::write(&path, "short").unwrap();
    assert!(matches!(proxy_secret(None, Some(path.to_string_lossy().to_string())), Err(ConfigError::ProxySecretTooShort)));
}
