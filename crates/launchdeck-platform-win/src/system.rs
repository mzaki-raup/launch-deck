//! What the scheduler's conditions and the path tokens ask Windows
//! (DESIGN §4.3, §10.4): mains power, idle time and the Desktop folder.

use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

/// Whether the PC is on mains power. `None` when Windows doesn't know.
pub fn on_ac_power() -> Option<bool> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid structure for the call to fill.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    match status.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// How long since the last keyboard or mouse input in this session.
pub fn idle_time() -> Duration {
    crate::tray::last_input_age()
}

/// The user's Desktop folder, wherever it was redirected to. It isn't
/// always `%USERPROFILE%\Desktop`.
pub fn desktop_folder() -> Option<PathBuf> {
    // SAFETY: a known-folder id, no token (the current user); the returned
    // string is ours to free.
    let path = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: a valid NUL-terminated string from the shell, read before it
    // is freed.
    let folder = unsafe { path.to_string() }.ok().map(PathBuf::from);
    // SAFETY: the shell allocated it with CoTaskMemAlloc; freed once, here.
    unsafe { CoTaskMemFree(Some(path.0.cast())) };
    folder
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_answers_without_failing() {
        // Whatever this PC says; a desktop PC with no battery may say either
        // mains or unknown, never battery.
        let _ = on_ac_power();
        assert!(idle_time() < Duration::from_secs(60 * 60 * 24 * 50));
    }

    #[test]
    fn the_desktop_folder_is_an_absolute_path() {
        // The CI service account has one too (under its system profile).
        let desktop = desktop_folder().expect("Windows knows the Desktop folder");
        assert!(desktop.is_absolute(), "{}", desktop.display());
    }
}
