//! The vault: format 1, Argon2id and XChaCha20-Poly1305, entries, save and
//! recovery (DESIGN §6, docs/specs/vault.md, ADR-005, ADR-030). No Windows
//! dependencies; DPAPI goes through `launchdeck-platform-win` (FEAT-0020).
//!
//! No error carries a secret: messages name the file, the entry id or the
//! operation, never a value.

mod backoff;
mod codec;
mod crypto;
mod entries;
mod header;
mod vault;

pub use backoff::Backoff;
pub use entries::{Container, Entry, EntryKind, MAX_KEYFILE, RememberedPc};
pub use header::KdfParams;
pub use vault::{Credential, RecoveryKey, Vault, bak_path, tmp_path};

/// The vault's file name in `LaunchDeckData\vault\`.
pub const FILE_NAME: &str = "vault.ldv";

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("There's no vault in {path} yet")]
    Missing { path: String },
    #[error("Couldn't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("Couldn't save the vault to {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
    #[error("{path} isn't a Launch Deck vault")]
    NotAVault { path: String },
    #[error(
        "{path} has vault format {found}, which is newer than this Launch Deck understands (1). Use a newer Launch Deck."
    )]
    TooNew { path: String, found: u16 },
    #[error("{path} can't be opened: {what}")]
    Malformed { path: String, what: &'static str },
    #[error("Wrong password")]
    WrongPassword,
    #[error("That recovery key doesn't open this vault")]
    WrongRecoveryKey,
    #[error("This vault has no recovery key")]
    NoRecoveryKey,
    #[error("This PC's saved key doesn't open the vault; unlock it with the master password")]
    KeyDoesNotOpen,
    #[error("The vault file {path} is damaged: its contents don't match its key")]
    Damaged { path: String },
    #[error("The vault file {path} is damaged: its contents don't match its key.{}", backup.as_ref().map(|b| format!(" The previous save, {b}, may open instead.")).unwrap_or_default())]
    DamagedWithBackup {
        path: String,
        backup: Option<String>,
    },
    #[error("Couldn't derive the vault's key: {0}")]
    Kdf(String),
    #[error("Couldn't encrypt the vault")]
    Seal,
    #[error("Couldn't get random bytes from the system: {0}")]
    Random(String),
    #[error("Vault entry problem: {0}")]
    Entry(String),
}
