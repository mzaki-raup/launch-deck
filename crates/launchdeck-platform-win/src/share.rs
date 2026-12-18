//! Network shares through Windows' own connections (DESIGN §5.2, ADR-006,
//! ADR-025, docs/specs/shares.md): connect with the credential Windows has
//! saved, list what is connected, disconnect. Launch Deck never sees a
//! network password and never sends a user name of its own.

use windows::Win32::Foundation::{HANDLE, NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_TEMPORARY, NET_CONNECT_FLAGS, NETRESOURCEW, RESOURCE_CONNECTED, RESOURCETYPE_DISK,
    WNET_OPEN_ENUM_USAGE, WNetAddConnection2W, WNetCancelConnection2W, WNetCloseEnum,
    WNetEnumResourceW, WNetGetLastErrorW, WNetOpenEnumW,
};
use windows::core::{HRESULT, PCWSTR, PWSTR};

/// Windows refused: its code, and its own sentence for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WNetError {
    pub code: u32,
    pub text: String,
}

fn check(result: WIN32_ERROR) -> Result<(), WNetError> {
    if result == NO_ERROR {
        return Ok(());
    }
    if result.0 == EXTENDED_ERROR
        && let Some(provider) = provider_error()
    {
        return Err(provider);
    }
    Err(WNetError {
        code: result.0,
        text: windows::core::Error::from_hresult(HRESULT::from_win32(result.0)).message(),
    })
}

/// `ERROR_EXTENDED_ERROR`: the network provider has an error of its own.
const EXTENDED_ERROR: u32 = 1208;

/// The provider's own code and sentence, after [`EXTENDED_ERROR`].
fn provider_error() -> Option<WNetError> {
    let mut code = 0u32;
    let mut text = [0u16; 512];
    let mut provider = [0u16; 128];
    // SAFETY: both buffers carry their lengths as slices.
    let result = unsafe { WNetGetLastErrorW(&mut code, &mut text, &mut provider) };
    let len = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    (result == NO_ERROR && len > 0).then(|| WNetError {
        code,
        text: String::from_utf16_lossy(&text[..len]),
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// One `WNetAddConnection2W` call, as [`connect`] makes it.
struct Call {
    remote: Vec<u16>,
    local: Option<Vec<u16>>,
}

impl Call {
    /// No user name and no password: Windows applies the credential saved
    /// for the server. A null pointer, never an empty string, which would
    /// be an explicit empty credential; and never a user name, which makes
    /// Windows try the session's password for it (ADR-025).
    const PASSWORD: PCWSTR = PCWSTR::null();
    const USER: PCWSTR = PCWSTR::null();
    /// Never a persistent mapping: that would write `HKCU\Network`.
    const FLAGS: NET_CONNECT_FLAGS = CONNECT_TEMPORARY;

    fn new(path: &str, letter: Option<char>) -> Self {
        Self {
            remote: wide(path.trim_end_matches('\\')),
            local: letter.map(|l| wide(&format!("{l}:"))),
        }
    }

    /// Points into `self`, which must outlive its use.
    fn resource(&self) -> NETRESOURCEW {
        NETRESOURCEW {
            dwType: RESOURCETYPE_DISK,
            // Windows only reads the names.
            lpLocalName: PWSTR(
                self.local
                    .as_ref()
                    .map_or(std::ptr::null_mut(), |l| l.as_ptr().cast_mut()),
            ),
            lpRemoteName: PWSTR(self.remote.as_ptr().cast_mut()),
            ..Default::default()
        }
    }
}

/// Connects `path` (`\\server\share`), at `letter` if given, for this
/// Windows session only. Blocks: 0.04 s for a share that answers, and
/// over 20 s for a rejected credential.
pub fn connect(path: &str, letter: Option<char>) -> Result<(), WNetError> {
    let call = Call::new(path, letter);
    let resource = call.resource();
    // SAFETY: `resource` points at NUL-terminated buffers in `call`, which
    // lives past the call; the credentials are null pointers.
    check(unsafe { WNetAddConnection2W(&resource, Call::PASSWORD, Call::USER, Call::FLAGS) })
}

/// Disconnects `name` (`U:` or `\\server\share`). Never forced: with files
/// open on it, Windows refuses and the connection stays.
pub fn disconnect(name: &str) -> Result<(), WNetError> {
    let name = wide(name);
    // SAFETY: a NUL-terminated name. No flags: nothing remembered is
    // changed. `false`: not forced.
    check(unsafe { WNetCancelConnection2W(PCWSTR(name.as_ptr()), NET_CONNECT_FLAGS(0), false) })
}

/// Every disk connection of this Windows session: its drive letter, if it
/// has one, and its share. Asks only Windows, never a server.
pub fn connections() -> Result<Vec<(Option<char>, String)>, WNetError> {
    let mut found = Vec::new();
    let mut handle = HANDLE::default();
    // SAFETY: `handle` receives the enumeration, closed below.
    let opened = unsafe {
        WNetOpenEnumW(
            RESOURCE_CONNECTED,
            RESOURCETYPE_DISK,
            WNET_OPEN_ENUM_USAGE(0),
            None,
            &mut handle,
        )
    };
    check(opened)?;
    // u64s, so the NETRESOURCEW array at the buffer's start is aligned; its
    // strings follow in the same buffer.
    let mut buffer = vec![0u64; 4096];
    loop {
        let mut count = u32::MAX;
        let mut size = (buffer.len() * size_of::<u64>()) as u32;
        // SAFETY: the buffer is `size` bytes and aligned for NETRESOURCEW.
        let result =
            unsafe { WNetEnumResourceW(handle, &mut count, buffer.as_mut_ptr().cast(), &mut size) };
        if result != NO_ERROR {
            // ERROR_NO_MORE_ITEMS, or a failure: either way the end.
            break;
        }
        // SAFETY: Windows wrote `count` entries at the start of the buffer.
        let entries = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
        };
        for entry in entries {
            // SAFETY: each name is null or a NUL-terminated string inside
            // the buffer.
            let (local, remote) = unsafe { (text(entry.lpLocalName), text(entry.lpRemoteName)) };
            if let Some(remote) = remote {
                let letter = local.and_then(|l| l.chars().next());
                found.push((letter.map(|l| l.to_ascii_uppercase()), remote));
            }
        }
    }
    // SAFETY: the handle `WNetOpenEnumW` gave.
    let _ = unsafe { WNetCloseEnum(handle) };
    Ok(found)
}

/// # Safety
/// `text` is null or points at a NUL-terminated UTF-16 string.
unsafe fn text(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    let text = String::from_utf16_lossy(unsafe { text.as_wide() });
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// # Safety
    /// As [`text`].
    unsafe fn read(name: PWSTR) -> String {
        // SAFETY: the caller's.
        unsafe { text(name) }.expect("a name")
    }

    #[test]
    fn the_call_passes_null_credentials_and_is_never_persistent() {
        // Null pointers, not empty strings (ADR-025).
        assert!(Call::PASSWORD.is_null());
        assert!(Call::USER.is_null());
        assert_eq!(Call::FLAGS, CONNECT_TEMPORARY);

        let call = Call::new(r"\\testserver\share\", Some('U'));
        let resource = call.resource();
        assert_eq!(resource.dwType, RESOURCETYPE_DISK);
        assert!(resource.lpProvider.is_null());
        // SAFETY: both point at `call`'s NUL-terminated buffers.
        unsafe {
            assert_eq!(read(resource.lpRemoteName), r"\\testserver\share");
            assert_eq!(read(resource.lpLocalName), "U:");
        }
        // No letter: no local name at all, not an empty one.
        let call = Call::new(r"\\testserver\share", None);
        assert!(call.resource().lpLocalName.is_null());
    }

    #[test]
    fn listing_connections_only_reads() {
        // Whatever this PC has; every entry is a share.
        for (letter, remote) in connections().expect("Windows lists them") {
            assert!(remote.starts_with(r"\\"), "{remote}");
            assert!(letter.is_none_or(|l| l.is_ascii_uppercase()));
        }
    }

    #[test]
    fn disconnecting_what_isnt_connected_says_so() {
        // A name no server has; nothing leaves this PC for it.
        let error = disconnect(r"\\launchdeck-test-no-such-server\none").expect_err("refused");
        assert_eq!(error.code, 2250);
        assert!(!error.text.is_empty());
    }
}
