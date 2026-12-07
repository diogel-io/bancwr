use std::env;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("BANCWR_PROXY_SECRET must be at least 32 characters; generate one with `openssl rand -hex 32`")]
    ProxySecretTooShort,
    #[error("BANCWR_PROXY_SECRET must be set, to the same value as the frontend's NUXT_PROXY_SECRET; generate one with `openssl rand -hex 32`")]
    MissingProxySecret,
    #[error("BANCWR_ADMIN_PUBKEY is not a valid npub or hex public key")]
    InvalidAdminPubkey,
    #[error("BANCWR_ADMIN_PUBKEY is the bunker's own public key, which can never be registered; set it to the first administrator's key")]
    AdminPubkeyIsBunkerKey,
    #[error("BANCWR_APPROVAL_TIMEOUT_MINUTES must be a whole number of minutes from 1 to 1440")]
    InvalidApprovalTimeout,
    #[error("BANCWR_CONSOLE_URL must be an https:// address, or http:// on localhost, with no path")]
    InvalidConsoleUrl,
    #[error("BANCWR_RELAY_CHECK_SECONDS must be a whole number of seconds from 60 to 3600")]
    InvalidRelayCheck,
    #[error("BANCWR_NIP46_WINDOW_MINUTES must be a whole number of minutes from 1 to 60")]
    InvalidNip46Window,
    #[error("BANCWR_MEMBER_PROOF must be `required` or `off`")]
    InvalidMemberProof,
    #[error("BANCWR_MEMBER_PROOF=required needs BANCWR_CONSOLE_URL, the console's origin, to check each member's sign-in; set it, or set BANCWR_MEMBER_PROOF=off")]
    MemberProofNeedsConsoleUrl,
    #[error("set BANCWR_PROXY_SECRET or BANCWR_PROXY_SECRET_FILE, not both")]
    ProxySecretSetTwice,
    #[error("could not read the file BANCWR_PROXY_SECRET_FILE names: {0}")]
    ProxySecretFileUnreadable(String),
}

/// How long a request waiting for approval (#102) waits, by default and at most.
pub const DEFAULT_APPROVAL_TIMEOUT_MINUTES: u32 = 30;
pub const MAX_APPROVAL_TIMEOUT_MINUTES: u32 = 1440;

/// BANCWR_APPROVAL_TIMEOUT_MINUTES: unset or blank is the default, anything else 1 to 1440.
pub fn approval_timeout_minutes(value: Option<String>) -> Result<u32, ConfigError> {
    match value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        None => Ok(DEFAULT_APPROVAL_TIMEOUT_MINUTES),
        Some(v) => v.parse::<u32>().ok().filter(|m| (1..=MAX_APPROVAL_TIMEOUT_MINUTES).contains(m)).ok_or(ConfigError::InvalidApprovalTimeout),
    }
}

/// How often each relay's delivery is checked (#157), by default and within these bounds.
pub const DEFAULT_RELAY_CHECK_SECONDS: u32 = 180;
pub const RELAY_CHECK_SECONDS: std::ops::RangeInclusive<u32> = 60..=3600;

/// How far back a NIP-46 subscription starts, and the oldest `created_at` a request may have
/// (#157), by default and within these bounds.
pub const DEFAULT_NIP46_WINDOW_MINUTES: u32 = 10;
pub const NIP46_WINDOW_MINUTES: std::ops::RangeInclusive<u32> = 1..=60;

/// A whole number from an environment variable: unset or blank is `default`, anything else must
/// parse and fall in `range`.
fn bounded(value: Option<String>, default: u32, range: std::ops::RangeInclusive<u32>, error: ConfigError) -> Result<u32, ConfigError> {
    match value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(v) => v.parse::<u32>().ok().filter(|n| range.contains(n)).ok_or(error),
    }
}

/// BANCWR_RELAY_CHECK_SECONDS (#157): unset or blank is the default, anything else 60 to 3600.
pub fn relay_check_seconds(value: Option<String>) -> Result<u32, ConfigError> {
    bounded(value, DEFAULT_RELAY_CHECK_SECONDS, RELAY_CHECK_SECONDS, ConfigError::InvalidRelayCheck)
}

/// BANCWR_NIP46_WINDOW_MINUTES (#157): unset or blank is the default, anything else 1 to 60.
pub fn nip46_window_minutes(value: Option<String>) -> Result<u32, ConfigError> {
    bounded(value, DEFAULT_NIP46_WINDOW_MINUTES, NIP46_WINDOW_MINUTES, ConfigError::InvalidNip46Window)
}

/// BANCWR_CONSOLE_URL (#102): the console's origin, so a request held for approval can point the
/// app at it. Unset or blank is none. A trailing slash is dropped.
pub fn console_url(value: Option<String>) -> Result<Option<String>, ConfigError> {
    let Some(v) = value.map(|v| v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let local = |rest: &str| ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| rest == *h || rest.starts_with(&format!("{}:", h)));
    let ok = match (v.strip_prefix("https://"), v.strip_prefix("http://")) {
        (Some(rest), _) => !rest.is_empty() && !rest.contains('/'),
        (None, Some(rest)) => local(rest),
        _ => false,
    };
    if ok { Ok(Some(v)) } else { Err(ConfigError::InvalidConsoleUrl) }
}

/// BANCWR_MEMBER_PROOF (#151): whether a member identity on `/api/bunker/*` also needs a bunker
/// session started from the member's own sign-in (`member_proof`), or the console's HMAC alone
/// decides, as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberProofMode {
    Required,
    Off,
}

/// The default while the console in this release sends no member session. The several-bunkers ADR
/// makes `required` the default once the console starts member sessions (#151, the console's PR).
pub const DEFAULT_MEMBER_PROOF: MemberProofMode = MemberProofMode::Off;

/// BANCWR_MEMBER_PROOF: unset or blank is the default, otherwise `required` or `off`. Anything else
/// stops the bunker at start, so a typo never leaves member proof off unnoticed.
pub fn member_proof_mode(value: Option<String>) -> Result<MemberProofMode, ConfigError> {
    match value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).as_deref() {
        None => Ok(DEFAULT_MEMBER_PROOF),
        Some("required") => Ok(MemberProofMode::Required),
        Some("off") => Ok(MemberProofMode::Off),
        Some(_) => Err(ConfigError::InvalidMemberProof),
    }
}

/// The proxy secret from BANCWR_PROXY_SECRET, or from the file BANCWR_PROXY_SECRET_FILE names
/// (#151), so each bunker's secret can be a secret file of its own. Both set is refused, so it is
/// never unclear which one is in force. Surrounding whitespace is dropped; a blank value is none.
/// At least 32 characters.
pub fn proxy_secret(value: Option<String>, file: Option<String>) -> Result<Option<String>, ConfigError> {
    let value = value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let file = file.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    let secret = match (value, file) {
        (Some(_), Some(_)) => return Err(ConfigError::ProxySecretSetTwice),
        (Some(value), None) => Some(value),
        (None, Some(path)) => {
            let read = std::fs::read_to_string(&path).map_err(|e| ConfigError::ProxySecretFileUnreadable(format!("{}: {}", path, e)))?;
            Some(read.trim().to_string()).filter(|v| !v.is_empty())
        }
        (None, None) => None,
    };
    match secret {
        Some(secret) if secret.len() < 32 => Err(ConfigError::ProxySecretTooShort),
        other => Ok(other),
    }
}

/// The version reported when BANCWR_VERSION is unset or blank, as under `cargo run`. Matches the
/// `ARG BANCWR_VERSION` default in the Dockerfile.
pub const DEFAULT_VERSION: &str = "0.0.0";

/// The running version from a BANCWR_VERSION value. The release workflows set it to the
/// GitVersion semVer (see docs/releasing.md); unset or blank means an unversioned build.
pub fn version_or_default(value: Option<String>) -> String {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_VERSION.to_string())
}

/// The bunker's settings. The signing key is not one of them: it is encrypted at rest and unlocked
/// by `key_store` (#94).
#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub db_path: String,
    /// NIP46_RELAYS, as given. When non-empty it overrides the relays saved in the console, which
    /// are then read-only (#78). Read the relays in force with `bunker_relays::effective_relays`,
    /// never this field alone.
    pub relay_urls: Vec<String>,
    pub nip46_enabled: bool,      // Enable NIP-46 protocol
    pub version: String,          // BANCWR_VERSION, reported by /api/bunker/status (#35)
    /// BANCWR_ADMIN_PUBKEY as canonical hex: the first administrator, seeded when there is none
    /// (#24). Never the bunker's own key: `check_admin_pubkey` once the key's public key is known.
    pub admin_pubkey: Option<String>,
    /// BANCWR_PROXY_SECRET, or the file BANCWR_PROXY_SECRET_FILE names (#151): shared with the
    /// frontend (NUXT_PROXY_SECRET) to sign the caller's identity on /api/bunker/* (#25). Required
    /// to start (#11, `require_proxy_secret`); optional here only so tests can build the router
    /// without it.
    pub proxy_secret: Option<String>,
    /// BANCWR_APPROVAL_TIMEOUT_MINUTES (#102): how long a request held for approval waits.
    pub approval_timeout_minutes: u32,
    /// BANCWR_CONSOLE_URL (#102): the console's origin, for the `auth_url` of a held request. Compose
    /// sets it from NUXT_SITE_ORIGIN. None: no `auth_url` is sent.
    pub console_url: Option<String>,
    /// BANCWR_RELAY_CHECK_SECONDS (#157): how often each relay is sent a delivery check.
    pub relay_check_seconds: u32,
    /// BANCWR_NIP46_WINDOW_MINUTES (#157): how far back a NIP-46 subscription starts, and the
    /// oldest `created_at` a request may have.
    pub nip46_window_minutes: u32,
    /// BANCWR_MEMBER_PROOF (#151): whether a member also needs a bunker session from their own
    /// sign-in. `Required` needs `console_url` (`check_member_proof`).
    pub member_proof: MemberProofMode,
}

impl Config {
    pub fn load() -> Result<Self, ConfigError> {
        let db_path = env::var("DATABASE_PATH").unwrap_or_else(|_| "./data/bancwr.db".to_string());

        let port = env::var("BUNKER_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(3000);

        let nip46_enabled = env::var("NIP46_ENABLED")
            .map(|v| v.to_lowercase() == "true")
            .unwrap_or(false);

        let relay_urls = env::var("NIP46_RELAYS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let version = version_or_default(env::var("BANCWR_VERSION").ok());

        let admin_pubkey = match env::var("BANCWR_ADMIN_PUBKEY") {
            Ok(value) if !value.trim().is_empty() => {
                let hex = crate::registry::canonical_pubkey(&value).map_err(|_| ConfigError::InvalidAdminPubkey)?;
                Some(hex)
            }
            _ => None,
        };

        let proxy_secret = proxy_secret(env::var("BANCWR_PROXY_SECRET").ok(), env::var("BANCWR_PROXY_SECRET_FILE").ok())?;

        let approval_timeout_minutes = approval_timeout_minutes(env::var("BANCWR_APPROVAL_TIMEOUT_MINUTES").ok())?;
        let console_url = console_url(env::var("BANCWR_CONSOLE_URL").ok())?;
        let relay_check_seconds = relay_check_seconds(env::var("BANCWR_RELAY_CHECK_SECONDS").ok())?;
        let nip46_window_minutes = nip46_window_minutes(env::var("BANCWR_NIP46_WINDOW_MINUTES").ok())?;
        let member_proof = member_proof_mode(env::var("BANCWR_MEMBER_PROOF").ok())?;

        let config = Config {
            port,
            db_path,
            relay_urls,
            nip46_enabled,
            version,
            admin_pubkey,
            proxy_secret,
            approval_timeout_minutes,
            console_url,
            relay_check_seconds,
            nip46_window_minutes,
            member_proof,
        };
        config.check_member_proof()?;
        Ok(config)
    }
}

impl Config {
    /// The bunker does not start without BANCWR_PROXY_SECRET (#11): without it, /api/bunker/* would
    /// have no authentication at all.
    pub fn require_proxy_secret(&self) -> Result<(), ConfigError> {
        match self.proxy_secret {
            Some(_) => Ok(()),
            None => Err(ConfigError::MissingProxySecret),
        }
    }

    /// Member proof checks that each sign-in event was signed for this console's login URL, so it
    /// cannot run without BANCWR_CONSOLE_URL (#151).
    pub fn check_member_proof(&self) -> Result<(), ConfigError> {
        match (self.member_proof, &self.console_url) {
            (MemberProofMode::Required, None) => Err(ConfigError::MemberProofNeedsConsoleUrl),
            _ => Ok(()),
        }
    }

    /// BANCWR_ADMIN_PUBKEY is never the bunker's own key (#24): that key signs for others, so it
    /// never signs in. Checked at start against the decrypted key, or, while the bunker is locked,
    /// the public key its key file records.
    pub fn check_admin_pubkey(&self, bunker_pubkey_hex: &str) -> Result<(), ConfigError> {
        match &self.admin_pubkey {
            Some(admin) if admin == bunker_pubkey_hex => Err(ConfigError::AdminPubkeyIsBunkerKey),
            _ => Ok(()),
        }
    }
}
