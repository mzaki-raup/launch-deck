//! The `Run` value behind "Start with Windows" (DESIGN §5.1): the one
//! thing Launch Deck writes outside its data folder (ADR-004). What the
//! value should hold, and when it is written or deleted, is decided in
//! `launchdeck_core::startup`; this only reads and writes the registry.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_BINARY,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW,
};
use windows::core::HSTRING;

/// Windows' own key for programs started at logon, under the current user.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager's Startup page records "Disabled".
pub const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

#[derive(Debug, thiserror::Error)]
#[error("Windows' registry refused: {0}")]
pub struct RegistryError(String);

/// A key under the current user that holds `Run` values. Tests name a key
/// of their own; nothing but [`RunKey::real`] touches Windows' one.
#[derive(Debug, Clone)]
pub struct RunKey {
    path: HSTRING,
}

impl RunKey {
    pub fn real() -> Self {
        Self::at(RUN_KEY)
    }

    pub fn at(path: &str) -> Self {
        Self {
            path: HSTRING::from(path),
        }
    }

    /// The value `name`; `None` when it, or the key itself, isn't there.
    pub fn get(&self, name: &str) -> Result<Option<String>, RegistryError> {
        let name = HSTRING::from(name);
        let mut bytes = 0u32;
        // SAFETY: NUL-terminated names; no buffer, so only the size is set.
        let sized = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &self.path,
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if sized == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if sized != ERROR_SUCCESS && sized != ERROR_MORE_DATA {
            return Err(RegistryError(sized.to_hresult().message()));
        }
        let mut text = vec![0u16; (bytes as usize).div_ceil(2) + 1];
        let mut bytes = (text.len() * 2) as u32;
        // SAFETY: `text` is `bytes` bytes long, as the call is told.
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &self.path,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if read == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if read != ERROR_SUCCESS {
            return Err(RegistryError(read.to_hresult().message()));
        }
        let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        Ok(Some(String::from_utf16_lossy(&text[..len])))
    }

    /// Writes the value `name`, making the key if it isn't there.
    pub fn set(&self, name: &str, command: &str) -> Result<(), RegistryError> {
        let mut key = HKEY::default();
        // SAFETY: a NUL-terminated path; `key` receives the handle.
        let opened = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &self.path,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if opened != ERROR_SUCCESS {
            return Err(RegistryError(opened.to_hresult().message()));
        }
        let name = HSTRING::from(name);
        let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
        // SAFETY: plain u16s read as bytes; the slice is `wide`'s own memory.
        let data =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
        // SAFETY: the key was opened above; the data ends with a NUL.
        let written = unsafe { RegSetValueExW(key, &name, None, REG_SZ, Some(data)) };
        // SAFETY: the key was opened above and is closed only here.
        let _ = unsafe { RegCloseKey(key) };
        if written != ERROR_SUCCESS {
            return Err(RegistryError(written.to_hresult().message()));
        }
        Ok(())
    }

    /// Deletes the value `name`. Not there: nothing to do.
    pub fn delete(&self, name: &str) -> Result<(), RegistryError> {
        let name = HSTRING::from(name);
        // SAFETY: NUL-terminated names.
        let deleted = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.path, &name) };
        if deleted == ERROR_SUCCESS || deleted == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(RegistryError(deleted.to_hresult().message()))
        }
    }
}

/// Whether the user turned the entry `name` off on Task Manager's Startup
/// page. Windows then skips the `Run` value without removing it, so writing
/// it again changes nothing; Launch Deck says so instead (DESIGN §5.1).
pub fn disabled_in_task_manager(name: &str) -> bool {
    disabled_under(APPROVED_KEY, name)
}

fn disabled_under(key: &str, name: &str) -> bool {
    let key = HSTRING::from(key);
    let name = HSTRING::from(name);
    // Twelve bytes: a state, then the time it was turned off.
    let mut data = [0u8; 12];
    let mut bytes = data.len() as u32;
    // SAFETY: `data` is `bytes` bytes long, as the call is told.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    // An odd first byte is "disabled" (3); 2 and 6 are enabled.
    read == ERROR_SUCCESS && bytes >= 1 && data[0] & 1 == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{
        REG_BINARY, RegDeleteKeyW, RegDeleteTreeW, RegSetKeyValueW,
    };
    use windows::core::w;

    /// A key of this test's own under `HKCU\Software\LaunchDeckTest`,
    /// removed again when the test ends. Never Windows' `Run` key.
    struct TestKey(String);

    impl TestKey {
        fn new(tag: &str) -> Self {
            Self(format!(
                r"Software\LaunchDeckTest\{tag}-{}\Run",
                std::process::id()
            ))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let parent = self.0.trim_end_matches(r"\Run");
            // SAFETY: deletes only the test's own key.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(parent)) };
            // The shared parent too, once no other test has a key in it:
            // this delete refuses a key that still has subkeys.
            // SAFETY: deletes only the tests' own, empty key.
            let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, w!(r"Software\LaunchDeckTest")) };
        }
    }

    #[test]
    fn the_value_is_written_fixed_and_removed() {
        let key = TestKey::new("run");
        assert!(!key.0.eq_ignore_ascii_case(RUN_KEY));
        let run = RunKey::at(&key.0);
        // A missing key is "nothing set", and deleting there is nothing.
        assert_eq!(run.get("LaunchDeck").expect("reads"), None);
        run.delete("LaunchDeck").expect("nothing to delete");

        let first = r#""E:\Old Folder\LaunchDeck.exe" --autostart"#;
        run.set("LaunchDeck", first).expect("writes");
        assert_eq!(
            run.get("LaunchDeck").expect("reads").as_deref(),
            Some(first)
        );
        // The folder moved: the value is replaced, not added to.
        let moved = r#""F:\New\LaunchDeck.exe" --autostart --data-dir "F:\d d""#;
        run.set("LaunchDeck", moved).expect("writes");
        assert_eq!(
            run.get("LaunchDeck").expect("reads").as_deref(),
            Some(moved)
        );
        // Another value in the key is not ours to touch.
        run.set("Other", "x.exe").expect("writes");

        run.delete("LaunchDeck").expect("deletes");
        assert_eq!(run.get("LaunchDeck").expect("reads"), None);
        assert_eq!(run.get("Other").expect("reads").as_deref(), Some("x.exe"));
    }

    #[test]
    fn task_managers_disabled_mark_is_read() {
        let key = TestKey::new("approved");
        let path = HSTRING::from(key.0.as_str());
        let mark = |name: &str, first: u8| {
            let mut data = [0u8; 12];
            data[0] = first;
            // SAFETY: writes twelve bytes under the test's own key.
            let written = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &path,
                    &HSTRING::from(name),
                    REG_BINARY.0,
                    Some(data.as_ptr().cast()),
                    data.len() as u32,
                )
            };
            assert_eq!(written, ERROR_SUCCESS);
        };
        mark("Off", 3);
        mark("On", 2);
        assert!(disabled_under(&key.0, "Off"));
        assert!(!disabled_under(&key.0, "On"));
        assert!(!disabled_under(&key.0, "NeverSeen"));
    }
}
