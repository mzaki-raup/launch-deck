//! All Windows-only code lives here (DESIGN §5, §17): the `Run` value,
//! Credential Manager, WNet, the VeraCrypt process, Job Objects, hooks,
//! `SendInput`, the tray, notifications, DPAPI, session events and the IPC
//! pipe.

#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod child;
#[cfg(windows)]
mod console;
#[cfg(windows)]
pub mod dpapi;
#[cfg(windows)]
pub mod elevated;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
pub mod keypipe;
#[cfg(windows)]
mod os_version;
#[cfg(windows)]
pub mod process;
#[cfg(windows)]
pub mod share;
#[cfg(windows)]
pub mod system;
#[cfg(windows)]
pub mod theme;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod vault_window;
#[cfg(windows)]
pub mod veracrypt;
#[cfg(windows)]
pub mod watch;

#[cfg(windows)]
pub use console::{attach_parent_console, show_error};
#[cfg(windows)]
pub use instance::{INSTANCE_MUTEX, InstanceGuard, claim_single_instance};
#[cfg(windows)]
pub use os_version::windows_build;
