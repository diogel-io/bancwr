use bunker::backup;
use bunker::bunker_relays::{self, EffectiveRelays, RelaySource};
use bunker::config::{Config, MemberProofMode};
use bunker::member_proof::MemberProof;
use bunker::db::{Database, SeedOutcome};
use bunker::key_store::{self, Unlock};
use bunker::relay::RelayClient;
use bunker::setup;
use bunker::server::{create_locked_router, create_router, shutdown_signal, LockedState};
use bunker::state::AppState;
use bunker::signer::Signer;
use nostr::prelude::*;
use std::net::SocketAddr;
use tracing::{error, info, warn};

fn main() -> anyhow::Result<()> {
    // `bunker healthcheck`: the container's probe (#16). Handled before anything else, so it needs
    // neither the signing key nor a runtime.
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        match bunker::healthcheck::check(bunker::healthcheck::port_from_env()) {
            Ok(()) => std::process::exit(0),
            Err(reason) => {
                eprintln!("{}", reason);
                std::process::exit(1);
            }
        }
    }
    // `bunker init`: prepares a new installation, for setup.sh. Starts nothing.
    if std::env::args().nth(1).as_deref() == Some("init") {
        std::process::exit(init());
    }
    // `bunker import-key`: encrypts the plain key once (#94). Needs no runtime and starts nothing.
    if std::env::args().nth(1).as_deref() == Some("import-key") {
        std::process::exit(import_key());
    }
    // `bunker remove-key --identity`: retires a member's own key at the command line (#138).
    if std::env::args().nth(1).as_deref() == Some("remove-key") {
        std::process::exit(remove_key());
    }
    // `bunker backup` and `bunker restore` (#95): an encrypted archive on standard output, and a
    // restore from standard input. Neither needs a runtime or starts the bunker.
    if std::env::args().nth(1).as_deref() == Some("backup") {
        std::process::exit(backup());
    }
    if std::env::args().nth(1).as_deref() == Some("restore") {
        std::process::exit(restore());
    }
    serve()
}

fn database_path() -> String {
    std::env::var("DATABASE_PATH").unwrap_or_else(|_| "./data/bancwr.db".to_string())
}

fn backup_failed(action: &str, error: &backup::BackupError) -> i32 {
    eprintln!("Could not {}: {}", action, error.reason());
    eprintln!("Detail: {}", error);
    1
}

/// Writes an encrypted archive of the database and the key file to standard output, under
/// BANCWR_BACKUP_KEY_FILE and tagged under BANCWR_ROOT_KEY_FILE. Safe while the bunker runs.
/// Returns the exit code.
fn backup() -> i32 {
    use std::io::{IsTerminal, Write};
    let _ = dotenvy::dotenv();
    if std::io::stdout().is_terminal() {
        return backup_failed("back up", &backup::BackupError::StdoutIsTerminal);
    }
    let db_path = database_path();
    let result = backup::Passphrase::from_env().and_then(|passphrase| {
        let root = key_store::RootKey::from_env().map_err(backup::BackupError::RootKey)?;
        let (contents, counts) =
            backup::snapshot(std::path::Path::new(&db_path), &key_store::key_path(&db_path), chrono::Utc::now())?;
        // The archive is tagged under the root credential, so it must be the one the key is under.
        key_store::decrypt(&root, &contents.key_file).map_err(backup::BackupError::RootKey)?;
        let archive = backup::seal(&passphrase, &root, &contents, backup::Cost::DEFAULT)?;
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(&archive).and_then(|_| stdout.flush()).map_err(backup::BackupError::WriteArchive)?;
        Ok((contents, counts))
    });
    match result {
        Ok((contents, counts)) => {
            eprintln!("Backed up the bunker, encrypted under the backup passphrase.");
            eprintln!("Public key: {}", contents.public_key.to_bech32().unwrap_or_default());
            eprintln!(
                "Schema version {}; {} members, {} connections, {} signing log entries.",
                contents.schema_version, counts.members, counts.connections, counts.signatures
            );
            0
        }
        Err(error) => backup_failed("back up", &error),
    }
}

/// Restores an archive from standard input into an empty data directory, revoking every NIP-46
/// connection and unused token before the database is placed there. Checks the whole archive, that
/// BANCWR_ROOT_KEY_FILE decrypts its key, and that the archive verifies under it, before writing
/// anything. Returns the exit code.
fn restore() -> i32 {
    use std::io::{IsTerminal, Read};
    let _ = dotenvy::dotenv();
    if std::io::stdin().is_terminal() {
        return backup_failed("restore", &backup::BackupError::StdinIsTerminal);
    }
    let db_path = database_path();
    let result = backup::Passphrase::from_env().and_then(|passphrase| {
        let mut archive = Vec::new();
        std::io::stdin().lock().read_to_end(&mut archive).map_err(backup::BackupError::ReadArchive)?;
        let root = key_store::RootKey::from_env().map_err(backup::BackupError::RootKey)?;
        let contents = backup::open(&passphrase, &root, &archive)?;
        let restored = backup::place(&contents, Ok(root), std::path::Path::new(&db_path), &key_store::key_path(&db_path), chrono::Utc::now())?;
        Ok((contents, restored))
    });
    match result {
        Ok((contents, backup::Restored { connections, tokens, members })) => {
            println!("Restored the bunker from the backup taken at {}.", contents.created_at.to_rfc3339());
            println!("Public key: {}", contents.public_key.to_bech32().unwrap_or_default());
            println!("{} members, with their roles, are back.", members);
            println!(
                "Revoked {} connected apps and {} unused connection tokens: each app needs a new token to connect again.",
                connections, tokens
            );
            println!("Next: start the bunker, sign in, and check Team for anyone removed since the backup.");
            0
        }
        Err(error) => backup_failed("restore", &error),
    }
}

/// `bunker init` (`bunker::setup`): creates the root credential, the backup passphrase and the
/// bunker's key where they are missing, at BANCWR_ROOT_KEY_FILE, BANCWR_BACKUP_KEY_FILE and beside
/// DATABASE_PATH, and checks the ones that exist. Safe to run again.
///
/// - `--admin <npub or hex>` checks the first administrator's key.
/// - `--import` reads an existing key from standard input instead of generating one.
/// - `--uid <uid>` hands the files and their directories to that user, for a run as the container's
///   root. `--sessions <dir>` hands over the frontend's session directory too.
///
/// The last line on standard output is `Public key: <npub>`, which setup.sh reads. Returns the exit
/// code.
fn init() -> i32 {
    let _ = dotenvy::dotenv();
    let args: Vec<String> = std::env::args().skip(2).collect();
    match init_with(&args) {
        Ok(outcome) => {
            let state = |created: bool| if created { "created" } else { "already there, checked" };
            println!("Root credential: {}", state(outcome.created_root_key));
            println!("Backup passphrase: {}", state(outcome.created_backup_key));
            println!("Bunker key: {}", state(outcome.created_key));
            println!("Public key: {}", outcome.public_key.to_bech32().unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("Could not set up the bunker: {}", e.reason());
            eprintln!("Detail: {}", e);
            1
        }
    }
}

fn init_with(args: &[String]) -> Result<setup::Outcome, setup::SetupError> {
    use std::io::Read;
    use std::path::{Path, PathBuf};
    if key_store::plain_key_configured() {
        return Err(setup::SetupError::PlainKeyConfigured);
    }
    let path_from = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).map(PathBuf::from);
    let root_key_path = path_from(key_store::ROOT_KEY_FILE_ENV).ok_or(key_store::KeyStoreError::RootKeyNotSet)?;
    let backup_key_path = path_from(backup::BACKUP_KEY_FILE_ENV).ok_or(backup::BackupError::PassphraseNotSet)?;
    let uid = match named_argument(args, "--uid") {
        Some(uid) => Some(uid.parse::<u32>().map_err(|e| setup::SetupError::Ownership(std::io::Error::other(e)))?),
        None => None,
    };
    let import = if args.iter().any(|a| a == "--import") {
        let mut text = zeroize::Zeroizing::new(String::new());
        // Far more than a key needs, so the wrong file is refused rather than read whole.
        std::io::stdin().lock().take(4096).read_to_string(&mut text).map_err(key_store::KeyStoreError::PlainKeyUnreadable)?;
        Some(key_store::parse_plain_key(&text)?)
    } else {
        None
    };
    let db_path = database_path();
    let key_path = key_store::key_path(&db_path);
    let outcome = setup::run(setup::Plan {
        db_path: PathBuf::from(&db_path),
        key_path: key_path.clone(),
        root_key_path: root_key_path.clone(),
        backup_key_path: backup_key_path.clone(),
        admin: named_argument(args, "--admin"),
        import,
    })?;
    if let Some(uid) = uid {
        let sessions = named_argument(args, "--sessions").map(PathBuf::from);
        let directories: Vec<&Path> =
            [Path::new(&db_path).parent(), root_key_path.parent(), sessions.as_deref()].into_iter().flatten().collect();
        setup::hand_over(uid, &[&root_key_path, &backup_key_path], &[&key_path], &directories)?;
    }
    Ok(outcome)
}

/// `--label <text>` or `--label=<text>` among the command's arguments.
fn label_argument(args: &[String]) -> Option<String> {
    named_argument(args, "--label")
}

/// `<name> <value>` or `<name>=<value>` among the command's arguments.
fn named_argument(args: &[String], name: &str) -> Option<String> {
    let prefix = format!("{}=", name);
    args.iter().enumerate().find_map(|(i, arg)| match arg.strip_prefix(prefix.as_str()) {
        Some(value) => Some(value.to_string()),
        None if arg == name => args.get(i + 1).cloned(),
        None => None,
    })
}

/// The command's flags, in order, as (name, value): a `--label` and its value are read together,
/// so a label that looks like a flag (`--label --owner`, `--label --admin-only`) is only ever a
/// label (#138, #147). `--owner` takes the next argument as its value; any other flag takes none.
fn flags(args: &[String]) -> Vec<(&str, Option<&str>)> {
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some((name, value)) = arg.split_once('=').filter(|(name, _)| name.starts_with("--")) {
            flags.push((name, Some(value)));
        } else if arg == "--label" || arg == "--owner" {
            flags.push((arg, args.get(i + 1).map(String::as_str)));
            i += 1;
        } else {
            flags.push((arg, None));
        }
        i += 1;
    }
    flags
}

/// `--owner <npub or hex>` among the command's arguments (#138), as hex. Ok(None) when absent;
/// Err when it is given but is not a key. Never read from a label (`flags`).
fn owner_argument(args: &[String]) -> Result<Option<String>, ()> {
    let Some((_, value)) = flags(args).into_iter().find(|(name, _)| *name == "--owner") else { return Ok(None) };
    bunker::registry::canonical_pubkey(value.unwrap_or_default().trim()).map(Some).map_err(|_| ())
}

/// Whether `--admin-only` is among the command's arguments (#147): the identity belongs to no
/// department, and only administrators use it, as the company root does. Never read from a label
/// (`flags`), so `--label --admin-only` is a label, not a mark. It takes no value: `--admin-only=…`
/// is not the flag, so `--admin-only=false` never marks anything.
fn admin_only_argument(args: &[String]) -> bool {
    flags(args).iter().any(|(name, value)| *name == "--admin-only" && value.is_none())
}

/// `bunker import-key --add --label <label>` (#103): encrypts BUNKER_NSEC_FILE (or BUNKER_NSEC)
/// under BANCWR_ROOT_KEY_FILE and adds it as another identity, in the database beside the primary.
/// With `--admin-only` (#147) it is marked administrator only. With `--owner <npub or hex>` (#138)
/// it is that member's own key, which only they may use: the owner is named by the key they sign in
/// to the console with, and must be a member who can sign. A running bunker loads it when it
/// restarts. Never prints the key. Returns the exit code.
fn add_identity(args: &[String]) -> i32 {
    let db_path = database_path();
    let label = label_argument(args).map(|l| l.trim().to_string()).unwrap_or_default();
    if label.is_empty() || label.chars().count() > bunker::db::MAX_IDENTITY_LABEL_CHARS {
        eprintln!("Could not add the identity: give it a label of up to 100 characters with --label, such as --label \"Brand B\".");
        return 1;
    }
    let Ok(owner) = owner_argument(args) else {
        eprintln!("Could not add the identity: --owner must be the npub or hex key the member signs in to the console with.");
        return 1;
    };
    if owner.is_some() && admin_only_argument(args) {
        eprintln!("Could not add the identity: a member's own key (--owner) is never administrator only (--admin-only).");
        return 1;
    }
    let result = key_store::RootKey::from_env().and_then(|root| {
        let secret_key = key_store::read_plain_key()?;
        Ok((key_store::encrypt(&root, &secret_key), Keys::new(secret_key).public_key()))
    });
    let (key_file, public_key) = match result {
        Ok(added) => added,
        Err(e) => {
            eprintln!("Could not add the identity: {}", e.reason());
            eprintln!("Detail: {}", e);
            return 1;
        }
    };
    // Never the primary: its key is the key file.
    let primary = key_store::read_key_file(&key_store::key_path(&db_path)).ok().and_then(|text| key_store::recorded_public_key(&text).ok());
    if primary == Some(public_key) {
        eprintln!("Could not add the identity: that key is already this bunker's primary identity.");
        return 1;
    }
    let admin_only = admin_only_argument(args);
    let added = Database::new(&db_path).and_then(|db| {
        let new = bunker::db::NewIdentity { admin_only, lead: None, owner: owner.as_deref() };
        db.add_identity_with(&public_key.to_hex(), &label, &key_file, None, new, chrono::Utc::now())
    });
    match added {
        Ok(Ok(())) if owner.is_some() => {
            println!("Added \"{}\", a member's own key, encrypted at rest. Only that member may use it.", label);
            println!("Public key: {}", public_key.to_bech32().unwrap_or_default());
            println!(
                "Next: remove BUNKER_NSEC_FILE and BUNKER_NSEC, delete every plain copy of the key while the \
                 member watches, and restart the bunker, which loads the key then. The member issues their \
                 own tokens for it in the console, under My key, and signs in there with their other key."
            );
            0
        }
        Ok(Ok(())) => {
            println!("Added the identity \"{}\", encrypted at rest.", label);
            if admin_only {
                println!("It is administrator only: it belongs to no department, and only administrators use it.");
            }
            println!("Public key: {}", public_key.to_bech32().unwrap_or_default());
            println!(
                "Next: remove BUNKER_NSEC_FILE and BUNKER_NSEC, delete every plain copy of the key, and \
                 restart the bunker, which loads the identity then. Grant members the identity on their \
                 team page."
            );
            0
        }
        Ok(Err(bunker::db::AddIdentityRefusal::AlreadyAnIdentity)) => {
            eprintln!("Could not add the identity: that key is already one of this bunker's identities.");
            1
        }
        Ok(Err(bunker::db::AddIdentityRefusal::IsAMember)) => {
            eprintln!("Could not add the identity: that key is a team member's, and an identity's key can never sign in.");
            1
        }
        Ok(Err(bunker::db::AddIdentityRefusal::NotALead)) => {
            eprintln!("Could not add the identity: the member who would lead it leads no department.");
            1
        }
        Ok(Err(bunker::db::AddIdentityRefusal::OwnerCannotSign)) => {
            eprintln!("Could not add the identity: --owner must be a team member who can sign, an administrator or a signer.");
            1
        }
        Err(e) => {
            eprintln!("Could not add the identity: the database could not be updated.");
            eprintln!("Detail: {}", e);
            1
        }
    }
}

/// `bunker remove-key --identity <npub or hex>` (#138): retires a member's own key, as the console
/// retires an identity (#146). Every connection and unused token on it is revoked, its encrypted
/// key is destroyed, and its signing log and audit events stay, recorded as `identity_retired` with
/// no console actor. Only a member's own key: the bunker's own identities are retired in the
/// console. A running bunker stops signing as it once restarted; meanwhile its connections are
/// already revoked and nobody may use it. Returns the exit code.
fn remove_key() -> i32 {
    let _ = dotenvy::dotenv();
    let args: Vec<String> = std::env::args().skip(2).collect();
    let Some(hex) = named_argument(&args, "--identity").and_then(|value| bunker::registry::canonical_pubkey(value.trim()).ok()) else {
        eprintln!("Could not remove the key: name it with --identity <npub or hex>.");
        return 1;
    };
    let db_path = database_path();
    let db = match Database::new(&db_path) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("Could not remove the key: the database could not be opened.");
            eprintln!("Detail: {}", e);
            return 1;
        }
    };
    let found = match db.find_identity(&hex) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("Could not remove the key: the database could not be read.");
            eprintln!("Detail: {}", e);
            return 1;
        }
    };
    match found {
        Some(identity) if identity.retired_at.is_some() => {
            eprintln!("Could not remove the key: \"{}\" was removed already.", identity.label);
            return 1;
        }
        Some(identity) if identity.owner_pubkey.is_none() => {
            eprintln!(
                "Could not remove the key: \"{}\" is one of the bunker's own identities, not a member's own key. Retire it in the console, under Identities.",
                identity.label
            );
            return 1;
        }
        Some(_) => {}
        None => {
            eprintln!("Could not remove the key: no identity has that key.");
            return 1;
        }
    }
    match db.retire_identity(&hex, None, chrono::Utc::now()) {
        Ok(bunker::db::RetireOutcome::Retired { connections, tokens }) => {
            println!("Removed the member's own key. Its encrypted key is destroyed; its signing log stays.");
            println!("Revoked {} connected apps and {} unused connection tokens.", connections, tokens);
            println!("Next: restart the bunker, so it stops listening for requests to the key.");
            0
        }
        Ok(_) => {
            eprintln!("Could not remove the key: it is no longer a key that can be removed.");
            1
        }
        Err(e) => {
            eprintln!("Could not remove the key: the database could not be updated.");
            eprintln!("Detail: {}", e);
            1
        }
    }
}

/// What to do when `import-key --admin-only` imported the key but could not mark it (#147). The
/// key file exists, so running the command again stops before marking: the mark is finished in
/// the console, and the plain key is still removed first.
const ADMIN_ONLY_RECOVERY: &str = "To finish: remove BUNKER_NSEC_FILE and BUNKER_NSEC from the bunker's configuration and \
     delete every plain copy of the key, as after any import. Register nobody but administrators yet. Start the bunker, \
     sign in as an administrator, open Departments, remove anyone listed on the primary's card, and select Make \
     administrator only on it. Running import-key again does not mark it, because the key file already exists.";

/// Encrypts BUNKER_NSEC_FILE (or BUNKER_NSEC) under BANCWR_ROOT_KEY_FILE into the key file. Never
/// replaces an existing key file, and never prints the key. Returns the exit code. With `--add`,
/// adds another identity instead (#103).
fn import_key() -> i32 {
    let _ = dotenvy::dotenv();
    let args: Vec<String> = std::env::args().skip(2).collect();
    if args.iter().any(|a| a == "--add") {
        return add_identity(&args);
    }
    let db_path = database_path();
    let path = key_store::key_path(&db_path);
    let result = key_store::RootKey::from_env().and_then(|root| {
        let secret_key = key_store::read_plain_key()?;
        key_store::import(&root, &secret_key, &path)
    });
    match result {
        Ok(public_key) => {
            println!("Imported the bunker's key, encrypted at rest.");
            println!("Public key: {}", public_key.to_bech32().unwrap_or_default());
            // The primary's row is recorded here rather than at the next start, so it can be marked.
            if admin_only_argument(&args) {
                let marked = Database::new(&db_path).and_then(|db| {
                    let now = chrono::Utc::now();
                    db.ensure_primary_identity(&public_key.to_hex(), now)?;
                    db.set_identity_admin_only(None, true, None, now)
                });
                match marked {
                    Ok(bunker::db::AdminOnlyOutcome::Changed | bunker::db::AdminOnlyOutcome::Unchanged) => {
                        println!("It is administrator only: it belongs to no department, and only administrators use it.");
                    }
                    Ok(_) => {
                        eprintln!("The key was imported, but it could not be marked administrator only: signers may still use it.");
                        eprintln!("{}", ADMIN_ONLY_RECOVERY);
                        return 1;
                    }
                    Err(e) => {
                        eprintln!("The key was imported, but it could not be marked administrator only: the database could not be updated.");
                        eprintln!("Detail: {}", e);
                        eprintln!("{}", ADMIN_ONLY_RECOVERY);
                        return 1;
                    }
                }
            }
            println!(
                "Next: remove BUNKER_NSEC_FILE and BUNKER_NSEC from the bunker's configuration, delete \
                 every plain copy of the key (the secret file, .env, editor backups), and restart. \
                 The bunker will not sign while either is still set."
            );
            0
        }
        Err(e) => {
            eprintln!("Could not import the key: {}", e.reason());
            eprintln!("Detail: {}", e);
            1
        }
    }
}

/// Why the bunker runs locked: fixed wording, the public key its key file records, and the error
/// for the log.
struct Locked {
    reason: String,
    public_key: Option<PublicKey>,
    error: Option<String>,
}

/// Records the primary identity, then decrypts every identity added beside it (#103). Each must
/// unlock under the root credential and may never be `BANCWR_ADMIN_PUBKEY`; otherwise the bunker
/// stays locked, naming the identity by its label and never its key.
fn unlock_identities(db: &Database, primary: SecretKey, config: &Config) -> Result<(SecretKey, Vec<Signer>), Locked> {
    let primary_key = Keys::new(primary.clone()).public_key();
    let locked = |reason: String, error: Option<String>| Locked { reason, public_key: Some(primary_key), error };
    if let Err(e) = db.ensure_primary_identity(&primary_key.to_hex(), chrono::Utc::now()) {
        return Err(locked("The bunker's database could not record its primary identity.".to_string(), Some(e.to_string())));
    }
    let stored = db.stored_identities().map_err(|e| locked("The bunker's identities could not be read from its database.".to_string(), Some(e.to_string())))?;
    if stored.is_empty() {
        return Ok((primary, Vec::new()));
    }
    let root = key_store::RootKey::from_env().map_err(|e| locked(e.reason().to_string(), Some(e.to_string())))?;
    let mut others = Vec::with_capacity(stored.len());
    for identity in stored {
        match key_store::decrypt_identity(&root, &identity.pubkey, &identity.key_file) {
            Ok(secret_key) => {
                if config.check_admin_pubkey(&identity.pubkey).is_err() {
                    return Err(locked(format!("The identity \"{}\" is BANCWR_ADMIN_PUBKEY, which can never be an identity's key.", identity.label), None));
                }
                others.push(Signer::new(secret_key));
            }
            Err(e) => {
                return Err(locked(format!("The identity \"{}\" cannot be unlocked. {}", identity.label, e.reason()), Some(e.to_string())));
            }
        }
    }
    Ok((primary, others))
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt::init();

    let config = Config::load()?;
    // Before touching the database: sign-in (#11) signs every proxied request, so the API is never
    // left unauthenticated.
    config.require_proxy_secret()?;
    info!("Bancwr Diogel {} starting...", config.version);

    // The key, encrypted at rest (#94). The plain key never unlocks the bunker: while it is set, or
    // when the root credential or key file is missing, wrong or altered, the bunker runs locked.
    let unlock = key_store::unlock_from_env(&config.db_path);
    let bunker_pubkey = match &unlock {
        Unlock::Unlocked(secret_key) => Some(Keys::new(secret_key.clone()).public_key()),
        Unlock::Locked { public_key, .. } => *public_key,
    };
    if let Some(public_key) = &bunker_pubkey {
        config.check_admin_pubkey(&public_key.to_hex())?;
    }

    let db = Database::new(&config.db_path)?;

    // Earlier versions stored a key submitted on the Config page in SQLite, in plain text, and
    // never used it (#42). Remove it on every start.
    if db.purge_stored_key_config()? {
        warn!(
            "Deleted an nsec stored in the database by an earlier version's Config page. It was never \
             used: the signing key is the encrypted key file (#94). It was stored in plain \
             text, so if this database was ever copied or backed up, rotate that key."
        );
    }

    // First-administrator bootstrap (#24). Nobody can administer the bunker until someone holds
    // the administrator role, and once #25 enforces roles only an administrator can add members.
    match &config.admin_pubkey {
        Some(pubkey) => match db.seed_administrator(pubkey)? {
            SeedOutcome::AdministratorExists => {}
            SeedOutcome::Added => info!("Registered BANCWR_ADMIN_PUBKEY as the first administrator"),
            SeedOutcome::Promoted => info!("Promoted BANCWR_ADMIN_PUBKEY to administrator: there was none"),
        },
        None if db.administrator_count()? == 0 => warn!(
            "No administrator is registered, so nobody can administer this bunker. Set \
             BANCWR_ADMIN_PUBKEY to the first administrator's npub and restart. It cannot be the \
             bunker's own key: the bunker signs for others, so that key never signs in."
        ),
        None => {}
    }

    let port = config.port;
    let addr = SocketAddr::from(([0, 0, 0, 0], port));

    // The primary key (#94), then every identity added beside it (#103), each under the same
    // root credential. Any that does not unlock leaves the whole bunker locked, as the primary does.
    let unlocked = match unlock {
        Unlock::Unlocked(secret_key) => unlock_identities(&db, secret_key, &config),
        Unlock::Locked { reason, public_key, error } => Err(Locked { reason: reason.to_string(), public_key, error: error.map(|e| e.to_string()) }),
    };
    let (secret_key, others) = match unlocked {
        Ok(keys) => keys,
        Err(Locked { reason, public_key, error }) => {
            match error {
                Some(error) => error!("The bunker is locked and will not sign: {} ({})", reason, error),
                None => error!("The bunker is locked and will not sign: {}", reason),
            }
            let state = LockedState {
                reason,
                pubkey: public_key.and_then(|key| key.to_bech32().ok()).unwrap_or_default(),
                version: config.version.clone(),
                nip46_enabled: config.nip46_enabled,
                member_proof: None,
                db: std::sync::Arc::new(db),
            };
            let state = match (config.member_proof, &config.console_url) {
                (MemberProofMode::Required, Some(console_url)) => LockedState {
                    member_proof: Some(std::sync::Arc::new(MemberProof::new(console_url, state.db.clone()))),
                    ..state
                },
                _ => state,
            };
            info!("HTTP API listening, locked, on http://{}", addr);
            let app = create_locked_router(state, config.proxy_secret.clone());
            let listener = tokio::net::TcpListener::bind(addr).await?;
            axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;
            return Ok(());
        }
    };

    let signer = Signer::new(secret_key);
    info!("Key decrypted. Public key: {}", signer.public_key_bech32());
    for other in &others {
        info!("Identity decrypted. Public key: {}", other.public_key_bech32());
    }

    let mut state = AppState::with_identities(signer.clone(), others, db, config.clone());
    // Member proof (#151): each member reaches this bunker only after their own sign-in to it.
    // `Config::load` has already refused `required` without BANCWR_CONSOLE_URL.
    if let (MemberProofMode::Required, Some(console_url)) = (config.member_proof, &config.console_url) {
        state = state.with_member_proof(console_url);
        info!("Member proof is required: a member reaches this bunker only with a session from their own sign-in");
    } else {
        info!("Member proof is off: the console's proxy secret alone decides who is calling");
    }

    // The log retention policy (#96) and connection lifetimes (#98): applied at start, then hourly.
    // Unset keeps everything. An expired connection is refused on its next request regardless;
    // this marks it, so the console and the audit log show it ended. The rate limiter's idle
    // buckets (#101) are dropped too, which only bounds memory. So are handled NIP-46 request ids
    // older than the largest window any configuration accepts (#157), which no restart needs.
    let prune_db = state.db.clone();
    let prune_handler = state.nip46_handler.clone();
    tokio::spawn(async move {
        let mut hourly = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
        loop {
            hourly.tick().await;
            bunker::nip46::expire_connections(&prune_db);
            bunker::logs_api::prune(&prune_db);
            prune_handler.sweep_rate_limits();
            if let Err(e) = prune_db.prune_nip46_events(bunker::relay::oldest_claim_kept(chrono::Utc::now().timestamp())) {
                warn!("Failed to prune handled NIP-46 request ids: {}", e);
            }
        }
    });

    // Requests held for approval (#102) that time out, or whose connection ended, are answered
    // within a few seconds.
    let approvals_state = state.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(bunker::approvals_api::SWEEP_SECONDS));
        loop {
            every.tick().await;
            bunker::approvals_api::sweep(&approvals_state).await;
        }
    });

    // Apps connected from their own nostrconnect:// codes (#148): the bunker stops listening on
    // their relays within a few seconds of their connections ending, however they end.
    let app_relays_state = state.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(bunker::approvals_api::SWEEP_SECONDS));
        loop {
            every.tick().await;
            bunker::relay::sync_app_relays(&app_relays_state).await;
        }
    });

    info!("HTTP API listening on http://{}", addr);

    let http_state = state.clone();
    let http_task = tokio::spawn(async move {
        let app = create_router(http_state);
        let listener = tokio::net::TcpListener::bind(addr).await?;
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .map_err(|e| anyhow::anyhow!("HTTP server error: {}", e))
    });

    // Start NIP-46 relay client (if enabled), on the relays in force (#78): NIP46_RELAYS when set,
    // otherwise the list saved in the console. It starts with none too, so the first list an
    // administrator saves takes effect without a restart.
    let relay_task = if config.nip46_enabled {
        let relay_state = state.clone();
        Some(tokio::spawn(async move {
            info!("Starting NIP-46 relay client...");
            let client = {
                // Held until the client's handle is in the state, so a list saved meanwhile is not
                // stored without being applied.
                let _update = relay_state.relays_update.lock().await;
                let relays = bunker_relays::effective_relays(&relay_state).await?;
                log_relay_source(&relays, &relay_state.db);
                RelayClient::new(relays.urls, relay_state.clone()).await?
            };
            client.run().await
        }))
    } else {
        None
    };

    // Wait for shutdown signal or tasks
    tokio::select! {
        result = http_task => {
            if let Ok(Err(e)) = result {
                error!("HTTP server error: {}", e);
            }
        }
        result = async {
            if let Some(task) = relay_task {
                task.await
            } else {
                std::future::pending().await
            }
        } => {
            if let Ok(Err(e)) = result {
                error!("Relay client error: {}", e);
            }
        }
        _ = shutdown_signal() => {
            info!("Shutdown signal received");
        }
    }

    Ok(())
}

/// Says which relays the bunker starts on, and where they come from (#78).
fn log_relay_source(relays: &EffectiveRelays, db: &Database) {
    match relays.source {
        RelaySource::Environment => {
            info!("NIP-46 relays from NIP46_RELAYS: {}", relays.urls.join(", "));
            match db.list_bunker_relays() {
                Ok(stored) if !stored.is_empty() => warn!(
                    "NIP46_RELAYS is set, so the {} relays saved in the console are ignored. Unset it \
                     and restart to use them.",
                    stored.len()
                ),
                Ok(_) => {}
                Err(e) => warn!("Could not read the relays saved in the console: {}", e),
            }
        }
        RelaySource::Console if relays.urls.is_empty() => warn!(
            "NIP-46 is on but no relays are configured, so no app can reach the bunker yet. An \
             administrator sets them under Config, Bunker relays, or set NIP46_RELAYS."
        ),
        RelaySource::Console => info!("NIP-46 relays from the console: {}", relays.urls.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::{admin_only_argument, owner_argument};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn owner_is_read_from_its_flag_and_never_from_a_labels_value() {
        let owner = "a".repeat(64);
        assert_eq!(owner_argument(&args(&["--add", "--label", "Mine", "--owner", &owner])), Ok(Some(owner.clone())));
        assert_eq!(owner_argument(&args(&["--add", "--label", "Mine", &format!("--owner={owner}")])), Ok(Some(owner.clone())));
        assert_eq!(owner_argument(&args(&["--add", "--label", "Mine"])), Ok(None));
        assert_eq!(owner_argument(&args(&["--add", "--owner", "not a key"])), Err(()));
        // A label that looks like the flag is a label (#138), as for --admin-only.
        assert_eq!(owner_argument(&args(&["--add", "--label", "--owner", &owner])), Ok(None));
        assert_eq!(owner_argument(&args(&["--add", "--label", &format!("--owner={owner}")])), Ok(None));
        assert_eq!(owner_argument(&args(&["--add", "--label", "--owner", "--owner", &owner])), Ok(Some(owner.clone())));
        // A label of `--label` is read with its flag too, so the `--owner` after it still counts.
        assert_eq!(owner_argument(&args(&["--add", "--label", "--label", "--owner", &owner])), Ok(Some(owner.clone())));
        assert_eq!(owner_argument(&args(&["--add", "--label=--label", "--owner", &owner])), Ok(Some(owner)));
        assert!(!admin_only_argument(&args(&["--add", "--label", "--admin-only"])));
        assert!(admin_only_argument(&args(&["--add", "--label", "--label", "--admin-only"])));
        assert!(admin_only_argument(&args(&["--add", "--admin-only", "--label", "Root"])));
        // The flag takes no value, so a made-up `=value` form is not it.
        assert!(!admin_only_argument(&args(&["--admin-only=false"])));
        assert!(!admin_only_argument(&args(&["--add", "--label", "X", "--admin-only=no"])));
    }
}
