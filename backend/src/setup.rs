//! `bunker init`: prepares a new installation in one step, for `setup.sh`.
//!
//! It creates the root credential, the backup passphrase and the bunker's key, each only when it
//! is missing, and checks the ones already there. A new key is generated here and written only as
//! ciphertext (`key_store`), so no plain key is ever on disk, in the environment or in an argument.
//! An existing key can be given on standard input instead.
//!
//! It never replaces a file, and it refuses rather than guess when files that belong together are
//! not: a key file without its root credential, or a database without its key file. Creating a new
//! one there would leave the bunker locked, or change who it signs as.
//!
//! Nothing it prints is secret: the bunker's npub, and which files it made.

use crate::backup::{BackupError, Passphrase};
use crate::key_store::{self, KeyStoreError, RootKey};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::OsRng;
use nostr::prelude::*;
use nostr::util::hex;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;
use zeroize::Zeroizing;

#[derive(Debug, Error)]
pub enum SetupError {
    #[error("the administrator's key is not a public key")]
    AdminInvalid,
    #[error("the administrator's key is the bunker's own")]
    AdminIsBunkerKey,
    #[error("BUNKER_NSEC or BUNKER_NSEC_FILE is set")]
    PlainKeyConfigured,
    #[error("the key file exists but its root credential does not")]
    RootKeyLost,
    #[error("the database exists but the key file does not")]
    KeyFileLost,
    #[error("BANCWR_ROOT_KEY_FILE and BANCWR_BACKUP_KEY_FILE name the same file")]
    SameFile,
    #[error("could not write {0}: {1}")]
    Write(&'static str, io::Error),
    #[error("could not hand the files to the bunker's user: {0}")]
    Ownership(io::Error),
    #[error("{0}")]
    Key(#[from] KeyStoreError),
    #[error("{0}")]
    Backup(#[from] BackupError),
}

impl SetupError {
    /// What the operator is told: fixed wording, and no key material.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::AdminInvalid => "The administrator must be a public key: an npub, or 64 hexadecimal characters. Check that it was copied in full.",
            Self::AdminIsBunkerKey => "The administrator's key is the bunker's own key, which can never sign in. Use the administrator's personal npub.",
            Self::PlainKeyConfigured => "BUNKER_NSEC or BUNKER_NSEC_FILE is set, and the bunker will not sign while it is. Remove it. To use that key, give it to `bunker init --import` on standard input.",
            Self::RootKeyLost => "The bunker's key exists, but the root credential that unlocks it (bancwr_root_key) is missing. A new one can't unlock it. Put the original file back from your copy and try again. Nothing was changed.",
            Self::KeyFileLost => "The bunker's database exists, but its key file (bunker-key.enc) is missing. A new key would be a different Nostr identity. Restore the key file or a backup, or move the database away to start again. Nothing was changed.",
            Self::SameFile => "The root credential and the backup passphrase must be different files.",
            Self::Write(..) => "A file could not be written. Check that the data and secrets directories exist and are writable.",
            Self::Ownership(_) => "The files could not be handed to the bunker's user. Run this as root inside the container, as setup.sh does.",
            Self::Key(error) => error.reason(),
            Self::Backup(error) => error.reason(),
        }
    }
}

/// Where the files go, and what to put in them.
pub struct Plan {
    pub db_path: PathBuf,
    pub key_path: PathBuf,
    pub root_key_path: PathBuf,
    pub backup_key_path: PathBuf,
    /// The first administrator, checked here so a mistake shows before the bunker starts.
    pub admin: Option<String>,
    /// An existing key to encrypt, rather than generating one.
    pub import: Option<SecretKey>,
}

/// What `run` found or made.
#[derive(Debug)]
pub struct Outcome {
    pub public_key: PublicKey,
    pub created_root_key: bool,
    pub created_backup_key: bool,
    pub created_key: bool,
}

fn random_hex<const N: usize>() -> Zeroizing<String> {
    let mut bytes = Zeroizing::new([0u8; N]);
    OsRng.fill_bytes(bytes.as_mut());
    Zeroizing::new(hex::encode(bytes.as_ref()))
}

/// Whether anything is at `path`, a dangling link included, so none is ever written through.
fn present(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn write_secret(path: &Path, name: &'static str, text: &str) -> Result<(), SetupError> {
    let line = Zeroizing::new(format!("{}\n", text));
    key_store::write_new(path, &line).map_err(|error| match error {
        KeyStoreError::KeyFileWrite(error) => SetupError::Write(name, error),
        _ => SetupError::Write(name, io::Error::from(io::ErrorKind::AlreadyExists)),
    })
}

/// Checks everything that can be checked first, then creates what is missing. The root credential
/// is written before the key that needs it, so an interrupted run is finished by running it again.
pub fn run(plan: Plan) -> Result<Outcome, SetupError> {
    let admin = match &plan.admin {
        Some(admin) => Some(crate::registry::canonical_pubkey(admin.trim()).map_err(|_| SetupError::AdminInvalid)?),
        None => None,
    };
    if plan.root_key_path == plan.backup_key_path {
        return Err(SetupError::SameFile);
    }
    let has_key = present(&plan.key_path);
    let has_root = present(&plan.root_key_path);
    if has_key && !has_root {
        return Err(SetupError::RootKeyLost);
    }
    if !has_key && present(&plan.db_path) {
        return Err(SetupError::KeyFileLost);
    }
    if has_key && plan.import.is_some() {
        return Err(KeyStoreError::KeyFileExists.into());
    }

    // The key first in memory only, so a refusal below leaves nothing behind.
    let existing_root = if has_root { Some(RootKey::from_file(&plan.root_key_path)?) } else { None };
    let (secret_key, created_key) = match &existing_root {
        Some(root) if has_key => (key_store::decrypt(root, &key_store::read_key_file(&plan.key_path)?)?, false),
        _ => (plan.import.unwrap_or_else(|| Keys::generate().secret_key().clone()), true),
    };
    let public_key = Keys::new(secret_key.clone()).public_key();
    if admin.as_deref() == Some(public_key.to_hex().as_str()) {
        return Err(SetupError::AdminIsBunkerKey);
    }
    let created_backup_key = !present(&plan.backup_key_path);
    if !created_backup_key {
        Passphrase::from_files(&plan.backup_key_path, Some(&plan.root_key_path))?;
    }

    let root = match existing_root {
        Some(root) => root,
        None => {
            let text = random_hex::<32>();
            write_secret(&plan.root_key_path, "the root credential", &text)?;
            RootKey::from_hex(&text)?
        }
    };
    if created_backup_key {
        write_secret(&plan.backup_key_path, "the backup passphrase", &random_hex::<24>())?;
    }
    if created_key {
        key_store::import(&root, &secret_key, &plan.key_path)?;
    }
    Ok(Outcome { public_key, created_root_key: !has_root, created_backup_key, created_key })
}

/// Hands the installation to the user the containers run as: both secrets read-only to it, the key
/// file, and the directories it writes. Only the paths named, never what is inside a directory, and
/// a link itself rather than what it points at.
#[cfg(unix)]
pub fn hand_over(uid: u32, secrets: &[&Path], files: &[&Path], directories: &[&Path]) -> Result<(), SetupError> {
    use std::os::unix::fs::{lchown, PermissionsExt};
    let mode = |path: &Path, mode: u32| {
        if path.symlink_metadata()?.file_type().is_symlink() {
            return Ok(());
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    };
    let all = secrets.iter().map(|p| (p, 0o400)).chain(files.iter().map(|p| (p, 0o600))).chain(directories.iter().map(|p| (p, 0o700)));
    for (path, bits) in all {
        // The mode first: afterwards the file is no longer ours.
        mode(path, bits).and_then(|_| lchown(path, Some(uid), Some(uid))).map_err(SetupError::Ownership)?;
    }
    Ok(())
}
