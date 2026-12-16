//! An unlocked vault: open, change, save (docs/specs/vault.md §4.5, §4.6).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use secrecy::SecretString;
use zeroize::Zeroizing;

use crate::crypto::{self, Key};
use crate::entries::{self, Entry, RememberedPc};
use crate::header::{FLAG_RECOVERY, Header, KdfParams};
use crate::{VaultError, codec};

/// What opens a vault. The recovery key isn't one: it opens a vault only
/// through [`Vault::open_with_recovery_key`], which sets a new master password
/// at once (Q18).
pub enum Credential<'a> {
    Password(&'a SecretString),
    /// The vault key itself, from this PC's DPAPI wrap (FEAT-0020).
    VaultKey(&'a Zeroizing<[u8; 32]>),
}

/// Everything that unwraps the vault key, inside the crate.
enum Unlock<'a> {
    Password(&'a SecretString),
    RecoveryKey(&'a SecretString),
    VaultKey(&'a Zeroizing<[u8; 32]>),
}

impl<'a> From<&Credential<'a>> for Unlock<'a> {
    fn from(c: &Credential<'a>) -> Self {
        match *c {
            Credential::Password(p) => Unlock::Password(p),
            Credential::VaultKey(k) => Unlock::VaultKey(k),
        }
    }
}

/// Reads a vault file, refusing one over the size limit before reading it
/// all (§4.2). `Ok(None)` when it doesn't exist.
fn read_limited(path: &Path) -> Result<Option<Vec<u8>>, VaultError> {
    use std::io::Read;
    let read_err = |source| VaultError::Read {
        path: path.display().to_string(),
        source,
    };
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(read_err(source)),
    };
    let mut bytes = Vec::new();
    file.take(crate::header::MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_err)?;
    Ok(Some(bytes))
}

/// Equal without an early exit, so the time taken says nothing.
fn same_key(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A recovery key to show once (Q17). It has no `Debug`.
pub struct RecoveryKey(Zeroizing<String>);

impl RecoveryKey {
    /// 52 characters in groups of four.
    pub fn shown(&self) -> &str {
        &self.0
    }
}

/// An unlocked vault. Dropping it zeroizes the key and every entry: that is
/// what locking is (§4.5). No `Debug` that could print a secret.
pub struct Vault {
    key: Key,
    header: Header,
    entries: Vec<Entry>,
    pcs: Vec<RememberedPc>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

/// The file's companions: `<name>.tmp` during a save, `<name>.bak` after.
pub fn tmp_path(path: &Path) -> PathBuf {
    with_suffix(path, ".tmp")
}

pub fn bak_path(path: &Path) -> PathBuf {
    with_suffix(path, ".bak")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    codec::utc(seconds)
}

impl Vault {
    /// A new, empty vault in memory; nothing is written until [`Vault::save`].
    pub fn create(password: &SecretString, kdf: KdfParams) -> Result<Self, VaultError> {
        let key = crypto::random_key()?;
        let header = Header {
            kdf,
            flags: 0,
            salt: [0; 16],
            pw_nonce: [0; 24],
            pw_wrapped: [0; 48],
            rk_nonce: [0; 24],
            rk_wrapped: [0; 48],
            body_nonce: [0; 24],
        };
        let header = with_password(&header, &key, password, kdf)?;
        Ok(Self {
            key,
            header,
            entries: Vec::new(),
            pcs: Vec::new(),
        })
    }

    /// Opens the vault bytes of one file; `shown` names it in errors.
    pub fn from_bytes(
        file: &[u8],
        credential: &Credential,
        shown: &str,
    ) -> Result<Self, VaultError> {
        Self::unlock_bytes(file, &credential.into(), shown)
    }

    fn unlock_bytes(file: &[u8], credential: &Unlock, shown: &str) -> Result<Self, VaultError> {
        let header = Header::parse(file, shown)?;
        let key = match credential {
            Unlock::Password(password) => {
                let kek = crypto::derive(password, &header.salt, header.kdf)?;
                crypto::unwrap_key(
                    &kek,
                    &header.pw_nonce,
                    &header.pw_wrapped,
                    &header.password_aad(),
                )
                .ok_or(VaultError::WrongPassword)?
            }
            Unlock::RecoveryKey(typed) => {
                if !header.has_recovery() {
                    return Err(VaultError::NoRecoveryKey);
                }
                let kek = codec::base32_decode(secrecy::ExposeSecret::expose_secret(*typed))
                    .ok_or(VaultError::WrongRecoveryKey)?;
                crypto::unwrap_key(
                    &kek,
                    &header.rk_nonce,
                    &header.rk_wrapped,
                    &Header::recovery_aad(),
                )
                .ok_or(VaultError::WrongRecoveryKey)?
            }
            Unlock::VaultKey(key) => Zeroizing::new(***key),
        };
        let plain = crypto::open(
            &key,
            &header.body_nonce,
            &file[crate::header::LEN..],
            &header.to_bytes(),
        )
        .ok_or_else(|| match credential {
            // A key that didn't come from a wrap in this header can't be told
            // apart from a damaged body; say which it might be.
            Unlock::VaultKey(_) => VaultError::KeyDoesNotOpen,
            _ => VaultError::Damaged {
                path: shown.to_string(),
            },
        })?;
        let text = std::str::from_utf8(&plain).map_err(|_| VaultError::Damaged {
            path: shown.to_string(),
        })?;
        let (entries, pcs) = entries::body_from_toml(text)?;
        Ok(Self {
            key,
            header,
            entries,
            pcs,
        })
    }

    /// The whole file: the header, then the body under a fresh nonce.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>, VaultError> {
        let mut next = self.header.clone();
        next.body_nonce = crypto::random()?;
        let header = next.to_bytes();
        let body = entries::body_to_toml(&self.entries, &self.pcs)?;
        let sealed = crypto::seal(&self.key, &next.body_nonce, body.as_bytes(), &header)?;
        self.header = next;
        let mut file = Vec::with_capacity(header.len() + sealed.len());
        file.extend_from_slice(&header);
        file.extend_from_slice(&sealed);
        Ok(file)
    }

    /// Opens `path`. When it's missing (a crash mid-save, §4.6), tries
    /// `.tmp` then `.bak` and puts the first that opens back as `path`.
    pub fn open(path: &Path, credential: &Credential) -> Result<Self, VaultError> {
        Self::open_as(path, &credential.into())
    }

    fn open_as(path: &Path, credential: &Unlock) -> Result<Self, VaultError> {
        let shown = path.display().to_string();
        if let Some(file) = read_limited(path)? {
            return Self::unlock_bytes(&file, credential, &shown).map_err(|e| match e {
                VaultError::Damaged { path: p } => VaultError::DamagedWithBackup {
                    path: p,
                    backup: bak_path(path)
                        .is_file()
                        .then(|| bak_path(path).display().to_string()),
                },
                other => other,
            });
        }
        let write_err = |source| VaultError::Write {
            path: shown.clone(),
            source,
        };
        let mut wrong = None;
        let mut last = None;
        for candidate in [tmp_path(path), bak_path(path)] {
            let Some(file) = read_limited(&candidate)? else {
                continue;
            };
            match Self::unlock_bytes(&file, credential, &candidate.display().to_string()) {
                Ok(vault) => {
                    // `.tmp` is moved into place as a save would have; `.bak` is
                    // copied, so it stays as the backup.
                    if candidate == tmp_path(path) {
                        std::fs::rename(&candidate, path).map_err(write_err)?;
                    } else {
                        std::fs::copy(&candidate, path).map_err(write_err)?;
                    }
                    return Ok(vault);
                }
                Err(e @ (VaultError::WrongPassword | VaultError::WrongRecoveryKey)) => {
                    wrong = Some(e);
                }
                Err(e) => last = Some(e),
            }
        }
        Err(wrong
            .or(last)
            .unwrap_or(VaultError::Missing { path: shown }))
    }

    /// Opens with the recovery key, sets a new master password and saves at
    /// once (Q18). This is the only way the recovery key opens a vault.
    pub fn open_with_recovery_key(
        path: &Path,
        recovery_key: &SecretString,
        new_password: &SecretString,
        kdf: KdfParams,
    ) -> Result<Self, VaultError> {
        let mut vault = Self::open_as(path, &Unlock::RecoveryKey(recovery_key))?;
        vault.header = with_password(&vault.header, &vault.key, new_password, kdf)?;
        vault.save(path)?;
        Ok(vault)
    }

    /// Writes `.tmp`, flushes it, moves the old file to `.bak`, then moves
    /// `.tmp` into place (§4.6).
    pub fn save(&mut self, path: &Path) -> Result<(), VaultError> {
        let bytes = self.to_bytes()?;
        let write_err = |source| VaultError::Write {
            path: path.display().to_string(),
            source,
        };
        let tmp = tmp_path(path);
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp).map_err(write_err)?;
            f.write_all(&bytes).map_err(write_err)?;
            f.sync_all().map_err(write_err)?;
        }
        if path.exists() {
            std::fs::rename(path, bak_path(path)).map_err(write_err)?;
        }
        std::fs::rename(&tmp, path).map_err(write_err)
    }

    /// Needs the old password again (§4.5). DPAPI wraps and the recovery slot
    /// stay valid; the caller saves.
    pub fn change_password(
        &mut self,
        old: &SecretString,
        new: &SecretString,
        kdf: KdfParams,
    ) -> Result<(), VaultError> {
        let kek = crypto::derive(old, &self.header.salt, self.header.kdf)?;
        let unwrapped = crypto::unwrap_key(
            &kek,
            &self.header.pw_nonce,
            &self.header.pw_wrapped,
            &self.header.password_aad(),
        )
        .ok_or(VaultError::WrongPassword)?;
        if !same_key(&unwrapped, &self.key) {
            return Err(VaultError::WrongPassword);
        }
        // Built aside and swapped in only when every step worked, so a failed
        // change leaves the vault as it was.
        self.header = with_password(&self.header, &self.key, new, kdf)?;
        Ok(())
    }

    /// A new recovery key replaces any old one; the caller saves (§4.5).
    pub fn set_recovery_key(&mut self) -> Result<RecoveryKey, VaultError> {
        let rk = crypto::random_key()?;
        let mut next = self.header.clone();
        next.rk_nonce = crypto::random()?;
        next.rk_wrapped =
            crypto::wrap_key(&rk, &next.rk_nonce, &self.key, &Header::recovery_aad())?;
        next.flags |= FLAG_RECOVERY;
        self.header = next;
        Ok(RecoveryKey(codec::base32_encode(&rk)))
    }

    pub fn remove_recovery_key(&mut self) {
        self.header.rk_nonce = [0; 24];
        self.header.rk_wrapped = [0; 48];
        self.header.flags &= !FLAG_RECOVERY;
    }

    pub fn has_recovery_key(&self) -> bool {
        self.header.has_recovery()
    }

    pub fn kdf(&self) -> KdfParams {
        self.header.kdf
    }

    /// The vault key, for this PC's DPAPI wrap only (FEAT-0020).
    pub fn vault_key(&self) -> &Zeroizing<[u8; 32]> {
        &self.key
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Adds an entry, or replaces the one with its id; sets its dates.
    pub fn put(&mut self, mut entry: Entry) -> Result<(), VaultError> {
        entry.check()?;
        let stamp = now();
        entry.changed = stamp.clone();
        match self.entries.iter_mut().find(|e| e.id == entry.id) {
            Some(old) => {
                entry.created = old.created.clone();
                *old = entry;
            }
            None => {
                entry.created = stamp;
                self.entries.push(entry);
            }
        }
        Ok(())
    }

    /// The PCs this vault is remembered on (DESIGN §6.2).
    pub fn remembered_pcs(&self) -> &[RememberedPc] {
        &self.pcs
    }

    /// Records this PC as remembered, or refreshes its date; the caller saves.
    pub fn remember_pc(&mut self, name: &str) {
        let since = now();
        match self.pcs.iter_mut().find(|p| p.name == name) {
            Some(p) => p.since = since,
            None => self.pcs.push(RememberedPc {
                name: name.to_string(),
                since,
            }),
        }
    }

    /// Drops a PC from the list; the caller saves and deletes its wrap file.
    pub fn forget_pc(&mut self, name: &str) -> bool {
        let before = self.pcs.len();
        self.pcs.retain(|p| p.name != name);
        self.pcs.len() != before
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }
}

/// A copy of `header` with new salt and KDF parameters and a fresh password
/// wrap. The original is untouched if any step fails.
fn with_password(
    header: &Header,
    key: &Key,
    password: &SecretString,
    kdf: KdfParams,
) -> Result<Header, VaultError> {
    let mut next = header.clone();
    next.kdf = kdf;
    next.salt = crypto::random()?;
    next.pw_nonce = crypto::random()?;
    let kek = crypto::derive(password, &next.salt, kdf)?;
    next.pw_wrapped = crypto::wrap_key(&kek, &next.pw_nonce, key, &next.password_aad())?;
    Ok(next)
}
