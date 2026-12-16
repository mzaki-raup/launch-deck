//! Argon2id, XChaCha20-Poly1305 and random bytes (ADR-005, ADR-030).

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

use crate::VaultError;
use crate::header::KdfParams;

pub(crate) type Key = Zeroizing<[u8; 32]>;

pub(crate) fn random<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|e| VaultError::Random(e.to_string()))?;
    Ok(out)
}

pub(crate) fn random_key() -> Result<Key, VaultError> {
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(key.as_mut()).map_err(|e| VaultError::Random(e.to_string()))?;
    Ok(key)
}

/// Master password → key-encryption key.
pub(crate) fn derive(
    password: &SecretString,
    salt: &[u8; 16],
    kdf: KdfParams,
) -> Result<Key, VaultError> {
    kdf.check()
        .map_err(|what| VaultError::Kdf(what.to_string()))?;
    let params = Params::new(kdf.memory_kib, kdf.passes, kdf.lanes, Some(32))
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut kek = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.expose_secret().as_bytes(), salt, kek.as_mut())
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(kek)
}

fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

pub(crate) fn seal(
    key: &[u8; 32],
    nonce: &[u8; 24],
    msg: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, VaultError> {
    cipher(key)
        .encrypt(nonce.into(), Payload { msg, aad })
        .map_err(|_| VaultError::Seal)
}

/// `None` when the key is wrong or anything sealed was changed.
pub(crate) fn open(
    key: &[u8; 32],
    nonce: &[u8; 24],
    sealed: &[u8],
    aad: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    cipher(key)
        .decrypt(nonce.into(), Payload { msg: sealed, aad })
        .ok()
        .map(Zeroizing::new)
}

/// Unwraps a 32-byte vault key.
pub(crate) fn unwrap_key(
    kek: &[u8; 32],
    nonce: &[u8; 24],
    wrapped: &[u8; 48],
    aad: &[u8],
) -> Option<Key> {
    let plain = open(kek, nonce, wrapped, aad)?;
    let mut key = Zeroizing::new([0u8; 32]);
    if plain.len() != 32 {
        return None;
    }
    key.copy_from_slice(&plain);
    Some(key)
}

pub(crate) fn wrap_key(
    kek: &[u8; 32],
    nonce: &[u8; 24],
    key: &[u8; 32],
    aad: &[u8],
) -> Result<[u8; 48], VaultError> {
    let sealed = seal(kek, nonce, key, aad)?;
    let mut out = [0u8; 48];
    out.copy_from_slice(&sealed);
    Ok(out)
}
