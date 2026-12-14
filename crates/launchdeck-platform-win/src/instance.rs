//! The single-instance guard (DESIGN §3): a named mutex. A second launch
//! finds the first one's window and hands over to it instead of starting.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::HSTRING;

/// The mutex the app claims. `Local\`: one Launch Deck per Windows session.
pub const INSTANCE_MUTEX: &str = r"Local\LaunchDeck";

/// Holds the mutex for as long as it lives.
#[derive(Debug)]
pub struct InstanceGuard(HANDLE);

// SAFETY: a mutex HANDLE is a process-wide kernel handle; owning it from
// another thread is fine, and only Drop uses it.
unsafe impl Send for InstanceGuard {}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Claims the named mutex. `Ok(None)` means another holder exists.
/// Tests pass their own name, so they never collide with a running app.
pub fn claim_single_instance(name: &str) -> windows::core::Result<Option<InstanceGuard>> {
    // SAFETY: no security attributes, a valid NUL-terminated name; the
    // returned handle is owned by the guard or closed below.
    let handle = unsafe { CreateMutexW(None, false, &HSTRING::from(name))? };
    // SAFETY: reads this thread's last-error value, set by CreateMutexW.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: the handle is valid and not stored anywhere.
        let _ = unsafe { CloseHandle(handle) };
        return Ok(None);
    }
    Ok(Some(InstanceGuard(handle)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_claim_fails_until_the_first_is_dropped() {
        let name = format!(r"Local\LaunchDeck-test-{}", std::process::id());
        let first = claim_single_instance(&name)
            .expect("created")
            .expect("first claim");
        assert!(claim_single_instance(&name).expect("created").is_none());
        drop(first);
        assert!(claim_single_instance(&name).expect("created").is_some());
    }
}
