//! The 208-byte header of vault format 1 (docs/specs/vault.md §4.2).

use crate::VaultError;

pub(crate) const MAGIC: [u8; 8] = *b"LDVAULT\0";
pub(crate) const FORMAT: u16 = 1;
pub(crate) const KDF_ARGON2ID: u8 = 1;
pub(crate) const FLAG_RECOVERY: u8 = 1;
pub(crate) const LEN: usize = 208;
/// The smallest file: a header and an empty body's tag.
pub(crate) const MIN_FILE: usize = LEN + 16;
pub(crate) const MAX_FILE: usize = 16 * 1024 * 1024;

/// Argon2id's cost, stored in the header (ADR-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub passes: u32,
    pub lanes: u32,
}

impl KdfParams {
    /// For new vaults: 0.49 s on the owner's PC (ADR-030).
    pub const DEFAULT: Self = Self {
        memory_kib: 256 * 1024,
        passes: 4,
        lanes: 1,
    };
    /// The cheapest the bounds allow; tests and `--self-test` use it.
    pub const MINIMUM: Self = Self {
        memory_kib: 19 * 1024,
        passes: 1,
        lanes: 1,
    };

    /// The bounds every vault is held to, before any KDF runs.
    pub fn check(&self) -> Result<(), &'static str> {
        if !(19 * 1024..=1024 * 1024).contains(&self.memory_kib) {
            return Err("its Argon2 memory is outside 19 MiB to 1 GiB");
        }
        if !(1..=10).contains(&self.passes) {
            return Err("its Argon2 passes are outside 1 to 10");
        }
        if !(1..=4).contains(&self.lanes) {
            return Err("its Argon2 lanes are outside 1 to 4");
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub kdf: KdfParams,
    pub flags: u8,
    pub salt: [u8; 16],
    pub pw_nonce: [u8; 24],
    pub pw_wrapped: [u8; 48],
    pub rk_nonce: [u8; 24],
    pub rk_wrapped: [u8; 48],
    pub body_nonce: [u8; 24],
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn array<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&b[at..at + N]);
    out
}

impl Header {
    pub fn to_bytes(&self) -> [u8; LEN] {
        let mut b = [0u8; LEN];
        b[0..8].copy_from_slice(&MAGIC);
        b[8..10].copy_from_slice(&FORMAT.to_le_bytes());
        b[10] = KDF_ARGON2ID;
        b[11] = self.flags;
        b[12..16].copy_from_slice(&self.kdf.memory_kib.to_le_bytes());
        b[16..20].copy_from_slice(&self.kdf.passes.to_le_bytes());
        b[20..24].copy_from_slice(&self.kdf.lanes.to_le_bytes());
        b[24..40].copy_from_slice(&self.salt);
        b[40..64].copy_from_slice(&self.pw_nonce);
        b[64..112].copy_from_slice(&self.pw_wrapped);
        b[112..136].copy_from_slice(&self.rk_nonce);
        b[136..184].copy_from_slice(&self.rk_wrapped);
        b[184..208].copy_from_slice(&self.body_nonce);
        b
    }

    /// Checks a whole file's size and header before any KDF runs.
    pub fn parse(file: &[u8], path: &str) -> Result<Self, VaultError> {
        let bad = |what: &'static str| VaultError::Malformed {
            path: path.to_string(),
            what,
        };
        if file.len() > MAX_FILE {
            return Err(bad("it's larger than 16 MiB"));
        }
        if file.len() >= 8 && file[0..8] != MAGIC {
            return Err(VaultError::NotAVault {
                path: path.to_string(),
            });
        }
        if file.len() < MIN_FILE {
            return Err(bad("it's too short to hold a vault"));
        }
        let format = u16::from_le_bytes([file[8], file[9]]);
        if format > FORMAT {
            return Err(VaultError::TooNew {
                path: path.to_string(),
                found: format,
            });
        }
        if format == 0 {
            return Err(bad("its format number is 0"));
        }
        if file[10] != KDF_ARGON2ID {
            return Err(bad("it names an unknown key derivation"));
        }
        if file[11] & !FLAG_RECOVERY != 0 {
            return Err(bad("it has a flag this version doesn't know"));
        }
        let kdf = KdfParams {
            memory_kib: u32_at(file, 12),
            passes: u32_at(file, 16),
            lanes: u32_at(file, 20),
        };
        kdf.check().map_err(bad)?;
        Ok(Self {
            kdf,
            flags: file[11],
            salt: array(file, 24),
            pw_nonce: array(file, 40),
            pw_wrapped: array(file, 64),
            rk_nonce: array(file, 112),
            rk_wrapped: array(file, 136),
            body_nonce: array(file, 184),
        })
    }

    pub fn has_recovery(&self) -> bool {
        self.flags & FLAG_RECOVERY != 0
    }

    /// The password wrap's associated data: magic, format, KDF id, KDF
    /// parameters and salt, but not the flags byte (§4.2).
    pub fn password_aad(&self) -> Vec<u8> {
        let b = self.to_bytes();
        let mut aad = Vec::with_capacity(39 + 22);
        aad.extend_from_slice(&b[0..11]);
        aad.extend_from_slice(&b[12..40]);
        aad.extend_from_slice(b"ld-vault-password-wrap");
        aad
    }

    /// The recovery wrap's associated data: magic and format only, so a
    /// password change doesn't need the recovery key.
    pub fn recovery_aad() -> Vec<u8> {
        let mut aad = Vec::with_capacity(10 + 22);
        aad.extend_from_slice(&MAGIC);
        aad.extend_from_slice(&FORMAT.to_le_bytes());
        aad.extend_from_slice(b"ld-vault-recovery-wrap");
        aad
    }
}
