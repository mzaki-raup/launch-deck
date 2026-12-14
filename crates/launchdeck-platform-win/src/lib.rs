//! All Windows-only code lives here (DESIGN §5, §17): the `Run` value,
//! Credential Manager, WNet, the VeraCrypt process, Job Objects, hooks,
//! `SendInput`, the tray, notifications, DPAPI, session events and the IPC
//! pipe.

#[cfg(windows)]
mod os_version;

#[cfg(windows)]
pub use os_version::windows_build;
