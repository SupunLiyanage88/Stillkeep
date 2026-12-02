//! Stillkeep vault module.
//!
//! Layering:
//!   crypto  – pure cryptographic operations (password derivation, key wrapping,
//!             subkeys, metadata AEAD, secretstream file streaming). No I/O.
//!   store   – SQLite schema, vault create/open/lock, import, read, list, export,
//!             encrypted backup. Owns the rusqlite Connection and the vault path.

use std::path::Path;
use std::sync::Mutex;

pub mod crypto;
pub mod store;

use libsodium_rs as sodium;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    /// The passphrase did not derive the wrapping key that produced the stored
    /// wrapped master key, or the stored AEAD tag did not verify.
    IncorrectPassphrase,
    /// The vault database or its records appear corrupted or tampered with.
    DamagedVault(String),
    /// The vault header reports a format version this build does not understand.
    UnsupportedFormat,
    /// A public field (vault_id, salt, nonce, wrapped key, etc.) has an
    /// unexpected length.
    InvalidData(String),
    /// The vault is locked and an unlocked operation was requested.
    Locked,
    /// An unlocked operation was requested during an in-flight write (step 5).
    Busy,
    /// The vault is already unlocked.
    AlreadyUnlocked,
    /// Confirm passphrase does not match the passphrase.
    PassphraseMismatch,
    /// An empty passphrase was supplied where a passphrase is required.
    EmptyPassphrase,
    /// No file with the requested ID is present in the vault.
    FileNotFound,
    /// A file's stream or metadata failed to authenticate or is malformed.
    FileCorrupt,
    /// A text preview is unavailable because the file is not valid UTF-8.
    PreviewUnavailable,
    /// The user cancelled a native file dialog.
    Cancelled,
    /// An I/O error while reading or writing a file.
    IoError(String),
    /// libsodium could not be initialised.
    SodiumInitFailed,
    /// Memory locking (mlock / VirtualLock) failed; the key is still
    /// zeroised on drop but is not page-locked.
    MemoryLockFailed,
    /// A file name is too long to store.
    NameTooLong(usize),
    /// A sodium operation returned an unexpected error.
    SodiumError(sodium::SodiumError),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::IncorrectPassphrase => {
                write!(f, "Incorrect passphrase or damaged vault.")
            }
            VaultError::DamagedVault(msg) => write!(f, "Damaged vault: {msg}"),
            VaultError::UnsupportedFormat => {
                write!(f, "Unsupported vault format.")
            }
            VaultError::InvalidData(msg) => write!(f, "Invalid vault data: {msg}"),
            VaultError::Locked => write!(f, "The vault is locked."),
            VaultError::Busy => write!(f, "The vault is busy with another operation."),
            VaultError::AlreadyUnlocked => write!(f, "The vault is already unlocked."),
            VaultError::PassphraseMismatch => {
                write!(f, "The passphrases do not match.")
            }
            VaultError::EmptyPassphrase => write!(f, "The passphrase must not be empty."),
            VaultError::FileNotFound => write!(f, "File not found in the vault."),
            VaultError::FileCorrupt => {
                write!(f, "File data is corrupted or has been tampered with.")
            }
            VaultError::PreviewUnavailable => {
                write!(f, "Preview unavailable.")
            }
            VaultError::Cancelled => write!(f, "Operation cancelled."),
            VaultError::IoError(msg) => write!(f, "I/O error: {msg}"),
            VaultError::SodiumInitFailed => {
                write!(f, "Cryptographic library initialisation failed.")
            }
            VaultError::MemoryLockFailed => {
                write!(f, "Could not lock secret memory; the vault still works but is less protected.")
            }
            VaultError::NameTooLong(len) => {
                write!(f, "File name is too long ({len} bytes).")
            }
            VaultError::SodiumError(_) => write!(f, "A cryptographic operation failed."),
        }
    }
}

impl std::error::Error for VaultError {}

impl serde::Serialize for VaultError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("VaultError", 2)?;
        s.serialize_field("kind", match self {
            VaultError::IncorrectPassphrase => "incorrect_passphrase",
            VaultError::DamagedVault(_) => "damaged_vault",
            VaultError::UnsupportedFormat => "unsupported_format",
            VaultError::InvalidData(_) => "invalid_data",
            VaultError::Locked => "locked",
            VaultError::Busy => "busy",
            VaultError::AlreadyUnlocked => "already_unlocked",
            VaultError::PassphraseMismatch => "passphrase_mismatch",
            VaultError::EmptyPassphrase => "empty_passphrase",
            VaultError::FileNotFound => "file_not_found",
            VaultError::FileCorrupt => "file_corrupt",
            VaultError::PreviewUnavailable => "preview_unavailable",
            VaultError::Cancelled => "cancelled",
            VaultError::IoError(_) => "io_error",
            VaultError::SodiumInitFailed => "sodium_init_failed",
            VaultError::MemoryLockFailed => "memory_lock_failed",
            VaultError::NameTooLong(_) => "name_too_long",
            VaultError::SodiumError(_) => "sodium_error",
        })?;
        let message = self.to_string();
        s.serialize_field("message", &message)?;
        s.end()
    }
}

impl From<std::io::Error> for VaultError {
    fn from(err: std::io::Error) -> Self {
        VaultError::IoError(err.to_string())
    }
}

impl From<rusqlite::Error> for VaultError {
    fn from(err: rusqlite::Error) -> Self {
        VaultError::DamagedVault(err.to_string())
    }
}

// ---------------------------------------------------------------------------
// Vault state (locked / unlocked)
// ---------------------------------------------------------------------------

/// Re-export the unlocked vault handle from the store module so commands can
/// use `vault::Vault` as a single type.
pub use store::Vault;

/// High-level session state held in Tauri app state.
pub enum VaultState {
    Locked,
    Unlocked(Vault),
}

impl VaultState {
    pub fn is_unlocked(&self) -> bool {
        matches!(self, VaultState::Unlocked(_))
    }

    pub fn generation(&self) -> Option<u64> {
        match self {
            VaultState::Locked => None,
            VaultState::Unlocked(v) => Some(v.generation()),
        }
    }
}

/// A thin manager that holds the vault path, the locked/unlocked state,
/// and a session-generation counter behind a mutex. Commands lock this briefly
/// to validate session state.
pub struct VaultManager {
    pub path: std::path::PathBuf,
    pub state: Mutex<VaultState>,
    pub generation: Mutex<u64>,
}

impl VaultManager {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(VaultState::Locked),
            generation: Mutex::new(0),
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.state.lock().unwrap().is_unlocked()
    }

    pub fn vault_path(&self) -> &Path {
        self.path.as_path()
    }
}
