//! The console and the error message box (FEAT-0004). A release build is a
//! GUI-subsystem exe, so it has no console of its own: `--version`, `--help`
//! and `--self-test` attach to the console of whoever started them, and a
//! startup failure with no console to print to is shown in a message box
//! (docs/GOTCHAS.md, Tray, Startup and Supervisor).

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::HSTRING;

/// Makes sure printed output can reach someone. Returns `true` when stdout
/// already went somewhere (a debug build's console, a pipe, a file) or the
/// parent's console was attached; `false` when there is no console at all,
/// as when the exe was double-clicked.
pub fn attach_parent_console() -> bool {
    // SAFETY: GetStdHandle has no preconditions; it reads this process's
    // standard handle table.
    let current = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if current.is_ok_and(|h| h != HANDLE::default() && !h.is_invalid()) {
        return true;
    }
    // SAFETY: AttachConsole has no preconditions; it fails harmlessly when
    // the parent has no console or this process already has one.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok()
}

/// Shows an error in a message box. For startup failures in a run with no
/// console; never used by `--self-test`, which must not open a window.
pub fn show_error(title: &str, text: &str) {
    // SAFETY: both strings are valid, NUL-terminated wide strings that
    // outlive the call; a null owner window is allowed.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_OK | MB_ICONERROR,
        );
    }
}
