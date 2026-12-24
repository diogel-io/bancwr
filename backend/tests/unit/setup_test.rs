// `bunker init`: a new installation's secrets and key, made once and never replaced.
use bunker::backup::BackupError;
use bunker::key_store::{self, KeyStoreError, RootKey, Unlock};
use bunker::setup::{hand_over, run, Plan, SetupError};
use nostr::prelude::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

struct Install {
    dir: TempDir,
}

impl Install {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("data")).unwrap();
        fs::create_dir(dir.path().join("secrets")).unwrap();
        Self { dir }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn db(&self) -> PathBuf {
        self.path("data/bancwr.db")
    }
    fn key(&self) -> PathBuf {
        self.path("data/bunker-key.enc")
    }
    fn root(&self) -> PathBuf {
        self.path("secrets/bancwr_root_key")
    }
    fn backup(&self) -> PathBuf {
        self.path("secrets/bancwr_backup_key")
    }
    fn plan(&self) -> Plan {
        Plan { db_path: self.db(), key_path: self.key(), root_key_path: self.root(), backup_key_path: self.backup(), admin: None, import: None }
    }
    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        for dir in ["data", "secrets"] {
            for entry in fs::read_dir(self.path(dir)).unwrap() {
                let path = entry.unwrap().path();
                files.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
        files.sort();
        files
    }
    /// The binary itself, as setup.sh runs it.
    fn init(&self, args: &[&str], stdin: &str, env: &[(&str, &str)]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bunker"))
            .arg("init")
            .args(args)
            .current_dir(self.dir.path())
            .env_remove("BUNKER_NSEC")
            .env_remove("BUNKER_NSEC_FILE")
            .env("DATABASE_PATH", self.db())
            .env("BANCWR_ROOT_KEY_FILE", self.root())
            .env("BANCWR_BACKUP_KEY_FILE", self.backup())
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A refusal may come before standard input is read.
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        child.wait_with_output().unwrap()
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_new_installation_unlocks_with_what_it_made() {
    let install = Install::new();
    let outcome = run(install.plan()).unwrap();
    assert!(outcome.created_root_key && outcome.created_backup_key && outcome.created_key);
    let Unlock::Unlocked(secret_key) = key_store::unlock(false, RootKey::from_file(&install.root()), &install.key()) else {
        panic!("the bunker would start locked");
    };
    assert_eq!(Keys::new(secret_key).public_key(), outcome.public_key);
    for path in [install.root(), install.backup(), install.key()] {
        assert_eq!(mode(&path), 0o600, "{}", path.display());
    }
    assert_ne!(fs::read(install.root()).unwrap(), fs::read(install.backup()).unwrap());
    assert_eq!(install.files().len(), 3, "and no temporary file is left");
}

#[test]
fn every_installation_gets_its_own_secrets_and_key() {
    let (a, b) = (Install::new(), Install::new());
    assert_ne!(run(a.plan()).unwrap().public_key, run(b.plan()).unwrap().public_key);
    assert_ne!(fs::read(a.root()).unwrap(), fs::read(b.root()).unwrap());
    assert_ne!(fs::read(a.backup()).unwrap(), fs::read(b.backup()).unwrap());
}

#[test]
fn running_it_again_changes_nothing() {
    let install = Install::new();
    let first = run(install.plan()).unwrap();
    let before = install.files();
    let again = run(install.plan()).unwrap();
    assert!(!again.created_root_key && !again.created_backup_key && !again.created_key);
    assert_eq!(again.public_key, first.public_key);
    assert_eq!(install.files(), before);
}

#[test]
fn an_interrupted_run_is_finished_with_the_root_credential_it_left() {
    let install = Install::new();
    run(install.plan()).unwrap();
    let root = fs::read(install.root()).unwrap();
    fs::remove_file(install.key()).unwrap();
    fs::remove_file(install.backup()).unwrap();
    let outcome = run(install.plan()).unwrap();
    assert!(!outcome.created_root_key && outcome.created_backup_key && outcome.created_key);
    assert_eq!(fs::read(install.root()).unwrap(), root);
}

#[test]
fn a_lost_root_credential_is_never_replaced() {
    let install = Install::new();
    run(install.plan()).unwrap();
    fs::remove_file(install.root()).unwrap();
    let before = install.files();
    assert!(matches!(run(install.plan()), Err(SetupError::RootKeyLost)));
    assert_eq!(install.files(), before);
}

#[test]
fn a_database_without_its_key_never_gets_a_new_identity() {
    let install = Install::new();
    run(install.plan()).unwrap();
    fs::remove_file(install.key()).unwrap();
    fs::write(install.db(), "a database").unwrap();
    let before = install.files();
    assert!(matches!(run(install.plan()), Err(SetupError::KeyFileLost)));
    assert_eq!(install.files(), before);
}

#[test]
fn the_wrong_root_credential_is_refused() {
    let install = Install::new();
    run(install.plan()).unwrap();
    fs::write(install.root(), "00".repeat(32)).unwrap();
    assert!(matches!(run(install.plan()), Err(SetupError::Key(KeyStoreError::WrongRootKeyOrTampered))));
}

#[test]
fn an_existing_key_is_imported_once() {
    let install = Install::new();
    let keys = Keys::generate();
    let outcome = run(Plan { import: Some(keys.secret_key().clone()), ..install.plan() }).unwrap();
    assert_eq!(outcome.public_key, keys.public_key());
    let before = install.files();
    let other = Plan { import: Some(Keys::generate().secret_key().clone()), ..install.plan() };
    assert!(matches!(run(other), Err(SetupError::Key(KeyStoreError::KeyFileExists))));
    assert_eq!(install.files(), before);
}

#[test]
fn a_refused_administrator_leaves_nothing_behind() {
    let install = Install::new();
    let keys = Keys::generate();
    let nsec = keys.secret_key().to_bech32().unwrap();
    for admin in ["npub1short", "", nsec.as_str()] {
        assert!(matches!(run(Plan { admin: Some(admin.to_string()), ..install.plan() }), Err(SetupError::AdminInvalid)));
    }
    let own = Plan { admin: Some(keys.public_key().to_bech32().unwrap()), import: Some(keys.secret_key().clone()), ..install.plan() };
    assert!(matches!(run(own), Err(SetupError::AdminIsBunkerKey)));
    assert!(install.files().is_empty());
}

#[test]
fn a_weak_or_shared_backup_passphrase_is_refused_before_a_key_is_made() {
    let install = Install::new();
    fs::write(install.backup(), "short").unwrap();
    assert!(matches!(run(install.plan()), Err(SetupError::Backup(BackupError::PassphraseTooShort))));
    fs::write(install.backup(), "ab".repeat(32)).unwrap();
    fs::write(install.root(), "ab".repeat(32)).unwrap();
    assert!(matches!(run(install.plan()), Err(SetupError::Backup(BackupError::PassphraseIsRootKey))));
    assert!(!install.key().exists());
    let same = Plan { backup_key_path: install.root(), ..install.plan() };
    assert!(matches!(run(same), Err(SetupError::SameFile)));
}

#[test]
fn a_dangling_link_is_not_written_through() {
    let install = Install::new();
    std::os::unix::fs::symlink(install.path("elsewhere"), install.root()).unwrap();
    assert!(run(install.plan()).is_err());
    assert!(!install.path("elsewhere").exists());
}

#[test]
fn handing_over_makes_the_secrets_read_only_and_leaves_other_files_alone() {
    let install = Install::new();
    run(install.plan()).unwrap();
    let other = install.path("data/other");
    fs::write(&other, "x").unwrap();
    fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
    let uid = fs::metadata(install.dir.path()).unwrap().uid();
    let gid = fs::metadata(install.dir.path()).unwrap().gid();
    if uid != gid && uid != 0 {
        return; // Only root may give files to another group.
    }
    let (data, secrets) = (install.path("data"), install.path("secrets"));
    hand_over(uid, &[&install.root(), &install.backup()], &[&install.key()], &[&data, &secrets]).unwrap();
    assert_eq!((mode(&install.root()), mode(&install.backup()), mode(&install.key())), (0o400, 0o400, 0o600));
    assert_eq!((mode(&data), mode(&secrets), mode(&other)), (0o700, 0o700, 0o644));
    run(install.plan()).unwrap();
}

#[test]
fn the_command_prints_the_npub_and_no_secret() {
    let install = Install::new();
    let keys = Keys::generate();
    let nsec = keys.secret_key().to_bech32().unwrap();
    let output = install.init(&["--import"], &format!("{}\n", nsec), &[]);
    let shown = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{}", shown);
    assert!(shown.ends_with(&format!("Public key: {}\n", keys.public_key().to_bech32().unwrap())), "{}", shown);
    for secret in [nsec, keys.secret_key().to_secret_hex(), fs::read_to_string(install.root()).unwrap(), fs::read_to_string(install.backup()).unwrap()] {
        assert!(!shown.contains(secret.trim()));
    }
}

#[test]
fn the_command_refuses_a_bad_key_and_a_plain_key_in_the_environment() {
    let install = Install::new();
    let nsec = Keys::generate().secret_key().to_bech32().unwrap();
    let bad = install.init(&["--import"], "not a key", &[]);
    let plain = install.init(&[], "", &[("BUNKER_NSEC", &nsec)]);
    for output in [&bad, &plain] {
        let shown = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(shown.starts_with("Could not set up the bunker: "), "{}", shown);
        assert!(!shown.contains(&nsec));
    }
    assert!(install.files().is_empty());
}
