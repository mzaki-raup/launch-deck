//! "Unlock on this PC": the vault key wrapped with DPAPI for this Windows user
//! on this PC (DESIGN §6.2, ADR-016).
//!
//! The wrap is `CryptProtectData` in the current user's scope, with optional
//! entropy that includes this PC's `MachineGuid`. A roaming or copied profile
//! that could open the user's DPAPI keys on another PC still fails, because
//! the entropy differs there. The file name is a hash of the machine id and
//! the user's SID, so each PC and user has its own file in the portable folder.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    ComputerNamePhysicalDnsHostname, GetComputerNameExW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PWSTR, w};
use zeroize::Zeroizing;

const ENTROPY_LABEL: &[u8] = b"LaunchDeck vault key, DPAPI wrap v1\0";

/// Who and where: this Windows user on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThisPc {
    machine_id: String,
    user_sid: String,
    /// For the vault's list of remembered PCs; never part of the wrap.
    pub computer_name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum DpapiError {
    #[error("Couldn't identify this PC and Windows user: {0}")]
    Identity(String),
    #[error("Windows couldn't protect the vault key for this PC: {0}")]
    Protect(String),
    #[error("This PC's saved vault key can't be opened by this Windows user on this PC")]
    Unprotect,
}

impl ThisPc {
    /// Reads `MachineGuid` (read-only), the current user's SID and the
    /// computer name.
    pub fn detect() -> Result<Self, DpapiError> {
        Ok(Self {
            machine_id: machine_guid()?,
            user_sid: user_sid()?,
            computer_name: computer_name().unwrap_or_else(|| "this PC".into()),
        })
    }

    /// `dpapi-<16 hex digits>.bin`, one per PC and user (DESIGN §10.2).
    pub fn file_name(&self) -> String {
        // FNV-1a: a stable name, not a secret.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self
            .machine_id
            .bytes()
            .chain([0])
            .chain(self.user_sid.bytes())
        {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("dpapi-{hash:016x}.bin")
    }

    fn entropy(&self) -> Vec<u8> {
        let mut e = ENTROPY_LABEL.to_vec();
        e.extend_from_slice(self.machine_id.as_bytes());
        e
    }

    /// For tests: the same user, as if on another PC.
    #[cfg(test)]
    pub fn with_machine_id(&self, machine_id: &str) -> Self {
        Self {
            machine_id: machine_id.to_string(),
            ..self.clone()
        }
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    }
}

/// Wraps the vault key for this user on this PC.
pub fn wrap(key: &[u8; 32], pc: &ThisPc) -> Result<Vec<u8>, DpapiError> {
    let entropy = pc.entropy();
    let input = blob(key);
    let extra = blob(&entropy);
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input blobs point at live buffers for the call; the output
    // is allocated by Windows and freed below with LocalFree.
    unsafe {
        CryptProtectData(
            &input,
            w!("Launch Deck vault key"),
            Some(&extra),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|e| DpapiError::Protect(e.message()))?;
    // SAFETY: Windows returned cbData bytes at pbData.
    let wrapped = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    // SAFETY: freeing the buffer CryptProtectData allocated.
    unsafe { LocalFree(Some(HLOCAL(out.pbData.cast()))) };
    Ok(wrapped)
}

/// Unwraps a key wrapped by [`wrap`] for this user on this PC.
pub fn unwrap(wrapped: &[u8], pc: &ThisPc) -> Result<Zeroizing<[u8; 32]>, DpapiError> {
    let entropy = pc.entropy();
    let input = blob(wrapped);
    let extra = blob(&entropy);
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `wrap`; the output is wiped and freed below.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            Some(&extra),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|_| DpapiError::Unprotect)?;
    // SAFETY: Windows returned cbData writable bytes at pbData, ours to free.
    let plain = unsafe { std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize) };
    let mut key = Zeroizing::new([0u8; 32]);
    let fits = plain.len() == 32;
    if fits {
        key.copy_from_slice(plain);
    }
    zeroize::Zeroize::zeroize(plain);
    // SAFETY: freeing the buffer CryptUnprotectData allocated, after wiping it.
    unsafe { LocalFree(Some(HLOCAL(out.pbData.cast()))) };
    if fits {
        Ok(key)
    } else {
        Err(DpapiError::Unprotect)
    }
}

fn machine_guid() -> Result<String, DpapiError> {
    let mut buf = [0u16; 64];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: a read of one REG_SZ value into a buffer of `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return Err(DpapiError::Identity(format!(
            "MachineGuid couldn't be read ({})",
            status.0
        )));
    }
    let chars = (size as usize / 2).saturating_sub(1).min(buf.len());
    Ok(String::from_utf16_lossy(&buf[..chars]))
}

pub(crate) fn user_sid() -> Result<String, DpapiError> {
    let err = |e: windows::core::Error| DpapiError::Identity(e.message());
    let mut token = HANDLE::default();
    // SAFETY: opening this process's own token for query.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.map_err(err)?;
    let mut needed = 0u32;
    // SAFETY: a size query; the expected "insufficient buffer" error is ignored.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: a buffer of at least `needed` bytes, 8-byte aligned for TOKEN_USER.
    let got = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    };
    let sid_text = got.map_err(err).and_then(|()| {
        // SAFETY: the buffer now holds a TOKEN_USER.
        let user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
        let mut text = PWSTR::null();
        // SAFETY: converting the SID inside the buffer; Windows allocates the
        // string, freed below.
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.map_err(err)?;
        // SAFETY: a NUL-terminated string from Windows.
        let s = unsafe { text.to_string() }.unwrap_or_default();
        // SAFETY: freeing the string ConvertSidToStringSidW allocated.
        unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
        Ok(s)
    });
    // SAFETY: closing the token opened above.
    let _ = unsafe { CloseHandle(token) };
    sid_text
}

fn computer_name() -> Option<String> {
    let mut buf = [0u16; 256];
    let mut size = buf.len() as u32;
    // SAFETY: a buffer of `size` characters.
    unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut size,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_unwrap_round_trip_for_this_user_on_this_pc() {
        let pc = ThisPc::detect().expect("this PC");
        let key = [0x5Au8; 32];
        let wrapped = wrap(&key, &pc).expect("wrap");
        assert!(
            !wrapped.windows(32).any(|w| w == key),
            "the key is not in clear"
        );
        assert_eq!(*unwrap(&wrapped, &pc).expect("unwrap"), key);
    }

    #[test]
    fn a_wrap_from_another_pc_is_refused() {
        let pc = ThisPc::detect().expect("this PC");
        let wrapped = wrap(&[7u8; 32], &pc).expect("wrap");
        let elsewhere = pc.with_machine_id("00000000-0000-0000-0000-000000000000");
        assert!(matches!(
            unwrap(&wrapped, &elsewhere),
            Err(DpapiError::Unprotect)
        ));
        assert_ne!(pc.file_name(), elsewhere.file_name());
    }

    #[test]
    fn a_tampered_wrap_is_refused() {
        let pc = ThisPc::detect().expect("this PC");
        let mut wrapped = wrap(&[7u8; 32], &pc).expect("wrap");
        let last = wrapped.len() - 1;
        wrapped[last] ^= 1;
        assert!(unwrap(&wrapped, &pc).is_err());
        assert!(unwrap(&[], &pc).is_err());
    }

    #[test]
    fn the_file_name_is_stable_and_names_no_one() {
        let pc = ThisPc::detect().expect("this PC");
        let name = pc.file_name();
        assert_eq!(name, ThisPc::detect().expect("again").file_name());
        assert!(name.starts_with("dpapi-") && name.ends_with(".bin") && name.len() == 26);
        assert!(!name.contains(&pc.user_sid) && !name.contains(&pc.computer_name));
    }
}
