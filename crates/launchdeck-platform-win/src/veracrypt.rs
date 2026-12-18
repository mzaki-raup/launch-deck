//! What Windows knows about VeraCrypt (docs/specs/mounts.md §4.1, §4.2):
//! where it is installed, an exe's version, whether its driver is a
//! service, and what a drive letter holds. Everything here only reads.
//! VeraCrypt itself is started through [`crate::child`].

use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileVersionInfoSizeW, GetFileVersionInfoW, GetLogicalDrives,
    GetVolumeInformationW, QueryDosDeviceW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_SAM_FLAGS,
    RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, w};

/// The device name of a mounted VeraCrypt volume, before its letter.
const DEVICE: &str = r"\Device\VeraCryptVolume";

/// `GetDriveTypeW`'s answers (winbase.h).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

/// What a drive letter holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LetterInfo {
    Free,
    /// A mounted VeraCrypt volume, with its serial number if it has a file
    /// system Windows can read.
    VeraCrypt {
        serial: Option<u32>,
    },
    /// Anything else: `what` is its label or its kind, for a message.
    Other {
        what: String,
    },
}

/// The installed `VeraCrypt.exe`: beside the uninstaller the registry
/// names, else in `%ProgramFiles%\VeraCrypt`.
pub fn installed_exe() -> Option<PathBuf> {
    let beside_uninstaller = [KEY_WOW64_64KEY, KEY_WOW64_32KEY]
        .into_iter()
        .filter_map(uninstall_string)
        .filter_map(|command| exe_in_command(&command))
        .filter_map(|uninstaller| Some(uninstaller.parent()?.join("VeraCrypt.exe")));
    let in_program_files = std::env::var_os("ProgramFiles")
        .map(|dir| Path::new(&dir).join(r"VeraCrypt\VeraCrypt.exe"));
    beside_uninstaller
        .chain(in_program_files)
        .find(|exe| exe.is_file())
}

/// The `UninstallString` of VeraCrypt's uninstall entry, in one registry
/// view.
fn uninstall_string(view: REG_SAM_FLAGS) -> Option<String> {
    let mut key = HKEY::default();
    // SAFETY: a read-only open of a fixed key; `key` receives the handle.
    unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\VeraCrypt"),
            None,
            KEY_READ | view,
            &mut key,
        )
    }
    .ok()
    .ok()?;
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: `buf` is `bytes` bytes long, and RRF_RT_REG_SZ makes Windows
    // NUL-terminate what it writes.
    let read = unsafe {
        RegGetValueW(
            key,
            PCWSTR::null(),
            w!("UninstallString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    // SAFETY: the key was opened above and is closed only here.
    let _ = unsafe { RegCloseKey(key) };
    read.ok().ok()?;
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// The program of a command line: its quoted start, or everything up to
/// `.exe`.
fn exe_in_command(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => {
            let end = command.to_ascii_lowercase().find(".exe")? + 4;
            &command[..end]
        }
    };
    (!program.is_empty()).then(|| PathBuf::from(program))
}

/// Whether VeraCrypt's driver is registered as a service, which is what an
/// installed VeraCrypt has and a portable one doesn't (ADR-023).
pub fn driver_installed() -> bool {
    let mut key = HKEY::default();
    // SAFETY: a read-only open of a fixed key; `key` receives the handle.
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Services\veracrypt"),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if opened.is_ok() {
        // SAFETY: the key was opened above and is closed only here.
        let _ = unsafe { RegCloseKey(key) };
    }
    opened.is_ok()
}

/// The installed driver's version, from its file.
pub fn driver_version() -> Option<[u16; 4]> {
    let root = std::env::var_os("SystemRoot")?;
    file_version(&Path::new(&root).join(r"System32\drivers\veracrypt.sys"))
}

/// A file's numeric version (`VS_FIXEDFILEINFO`), which is exact where the
/// version string isn't: VeraCrypt 1.25.9 calls itself "1.25".
pub fn file_version(path: &Path) -> Option<[u16; 4]> {
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: a NUL-terminated path; the handle output isn't wanted.
    let size = unsafe { GetFileVersionInfoSizeW(&name, None) };
    if size == 0 {
        return None;
    }
    // u64s, so the block is aligned for the structure read out of it.
    let mut block = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `block` is at least `size` bytes.
    unsafe { GetFileVersionInfoW(&name, None, size, block.as_mut_ptr().cast()) }.ok()?;
    let mut info = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `block` holds the version resource just read; `info` is set
    // to point into it.
    let found = unsafe { VerQueryValueW(block.as_ptr().cast(), w!(r"\"), &mut info, &mut len) };
    if !found.as_bool() || info.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: Windows says `info` points at `len` bytes of a
    // VS_FIXEDFILEINFO inside `block`, which is alive and aligned.
    let fixed = unsafe { &*info.cast::<VS_FIXEDFILEINFO>() };
    Some([
        (fixed.dwFileVersionMS >> 16) as u16,
        fixed.dwFileVersionMS as u16,
        (fixed.dwFileVersionLS >> 16) as u16,
        fixed.dwFileVersionLS as u16,
    ])
}

/// What `letter` holds right now.
pub fn letter(letter: char) -> LetterInfo {
    let Some(device) = device_of(letter) else {
        return LetterInfo::Free;
    };
    if device.starts_with(DEVICE) {
        return LetterInfo::VeraCrypt {
            serial: volume(letter).map(|(serial, _)| serial),
        };
    }
    let root = HSTRING::from(format!(r"{letter}:\"));
    // SAFETY: a NUL-terminated root path.
    let what = match unsafe { GetDriveTypeW(&root) } {
        // Not asked for its label: an unreachable share answers slowly.
        DRIVE_REMOTE => "a network drive".to_string(),
        kind => match volume(letter) {
            Some((_, label)) if !label.is_empty() => format!("the volume \"{label}\""),
            _ => match kind {
                DRIVE_REMOVABLE => "a removable drive",
                DRIVE_CDROM => "a CD or DVD drive",
                DRIVE_RAMDISK => "a RAM disk",
                _ => "another drive",
            }
            .to_string(),
        },
    };
    LetterInfo::Other { what }
}

/// Every mounted VeraCrypt volume: its letter and its serial number.
pub fn volumes() -> Vec<(char, Option<u32>)> {
    // SAFETY: no arguments; a bit per drive letter.
    let drives = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(bit, _)| drives & (1 << bit) != 0)
        .filter(|(_, l)| device_of(*l).is_some_and(|d| d.starts_with(DEVICE)))
        .map(|(_, l)| (l, volume(l).map(|(serial, _)| serial)))
        .collect()
}

/// The device behind a drive letter; `None` when the letter is free.
fn device_of(letter: char) -> Option<String> {
    let name = HSTRING::from(format!("{letter}:"));
    let mut buf = [0u16; 512];
    // SAFETY: a NUL-terminated name and a buffer whose length the slice
    // carries.
    let len = unsafe { QueryDosDeviceW(&name, Some(&mut buf)) } as usize;
    if len == 0 {
        return None;
    }
    // A list of strings; the first is the current mapping.
    let end = buf[..len].iter().position(|c| *c == 0).unwrap_or(len);
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// A volume's serial number and label; `None` when it has no file system
/// Windows can read.
fn volume(letter: char) -> Option<(u32, String)> {
    let root = HSTRING::from(format!(r"{letter}:\"));
    let mut label = [0u16; 64];
    let mut serial = 0u32;
    // SAFETY: a NUL-terminated root path, a label buffer whose length the
    // slice carries, and a u32 for the serial number.
    unsafe { GetVolumeInformationW(&root, Some(&mut label), Some(&mut serial), None, None, None) }
        .ok()?;
    let end = label.iter().position(|c| *c == 0).unwrap_or(label.len());
    Some((serial, String::from_utf16_lossy(&label[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_of_an_uninstall_command() {
        assert_eq!(
            exe_in_command(r#""C:\Program Files\VeraCrypt\VeraCrypt Setup.exe" /u"#),
            Some(PathBuf::from(
                r"C:\Program Files\VeraCrypt\VeraCrypt Setup.exe"
            ))
        );
        assert_eq!(
            exe_in_command(r"C:\Tools\VeraCrypt\VeraCrypt Setup.EXE /u"),
            Some(PathBuf::from(r"C:\Tools\VeraCrypt\VeraCrypt Setup.EXE"))
        );
        assert_eq!(exe_in_command("rundll32 something"), None);
        assert_eq!(exe_in_command(""), None);
    }

    #[test]
    fn a_windows_file_has_a_numeric_version_and_a_text_file_none() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let version = file_version(&Path::new(&root).join(r"System32\kernel32.dll"))
            .expect("kernel32 has a version");
        // kernel32 says 6.2 with the Windows build after it.
        assert!(version[0] >= 6 && version[2] > 0, "{version:?}");
        let dir = tempfile::tempdir().expect("temp dir");
        let plain = dir.path().join("plain.exe");
        std::fs::write(&plain, b"not a program").expect("writes");
        assert_eq!(file_version(&plain), None);
        assert_eq!(file_version(&dir.path().join("missing.exe")), None);
    }

    #[test]
    fn the_system_drive_is_held_by_something_else() {
        let root = std::env::var("SystemRoot").expect("SystemRoot");
        let system = root.chars().next().expect("a drive letter");
        assert!(
            matches!(letter(system), LetterInfo::Other { .. }),
            "{:?}",
            letter(system)
        );
        assert!(!volumes().iter().any(|(l, _)| *l == system));
    }
}
