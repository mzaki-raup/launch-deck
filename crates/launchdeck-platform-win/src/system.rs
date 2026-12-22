//! What the scheduler's conditions and the path tokens ask Windows
//! (DESIGN §4.3, §10.4): mains power, idle time, the connected networks'
//! names and the Desktop folder.

use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE};
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NetworkListManager,
};
use windows::Win32::Security::Authentication::Identity::{
    LsaFreeReturnBuffer, LsaGetLogonSessionData, SECURITY_LOGON_SESSION_DATA,
};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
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

/// The names of the networks this PC is connected to, as Windows' network
/// list shows them (Settings › Network): the `network_name` condition
/// (docs/specs/scheduler.md §5.3). Empty when none is connected; `None`
/// when Windows didn't list them. Called on a runner thread: the call
/// crosses to Windows' network list service and can take a moment.
pub fn network_names() -> Option<Vec<String>> {
    // SAFETY: COM is set up for this call on the calling thread and, when
    // this call set it up, taken down again below, once.
    let initialised = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // A thread that already has COM in another mode can still use it; that
    // setup isn't ours to take down.
    if initialised.is_err() && initialised != RPC_E_CHANGED_MODE {
        return None;
    }
    let names = connected_networks();
    if initialised.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above, after
        // every COM object of this call was released.
        unsafe { CoUninitialize() };
    }
    names
}

fn connected_networks() -> Option<Vec<String>> {
    // SAFETY: COM is initialised on this thread; the class and interface
    // are Windows' own network list manager.
    let manager: INetworkListManager =
        unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok()?;
    // SAFETY: a valid interface; the flag asks for connected networks only.
    let networks = unsafe { manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED) }.ok()?;
    let mut names = Vec::new();
    loop {
        let mut one = [None];
        let mut fetched = 0u32;
        // SAFETY: room for one interface, and a valid place for the count.
        unsafe { networks.Next(&mut one, Some(&mut fetched)) }.ok()?;
        let [Some(network)] = one else { break };
        if fetched == 0 {
            break;
        }
        // SAFETY: a valid interface from the enumerator; the name is an
        // owned string freed when it drops.
        names.push(unsafe { network.GetName() }.ok()?.to_string());
    }
    Some(names)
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

/// A name for the Windows logon this process runs in: the same for every
/// process of the logon, and another after the next logon or restart. The
/// startup journal uses it to tell a restart after a crash from a new
/// logon (docs/specs/startup.md §4.3). `None` when Windows won't say.
pub fn logon_session() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo-handle of this process; `token` receives a handle.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
    let mut statistics = TOKEN_STATISTICS::default();
    let mut length = 0u32;
    // SAFETY: `statistics` is a valid structure of the size given.
    let got = unsafe {
        GetTokenInformation(
            token,
            TokenStatistics,
            Some((&raw mut statistics).cast()),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut length,
        )
    };
    // SAFETY: the token was opened above and is closed only here.
    let _ = unsafe { CloseHandle(token) };
    got.ok()?;
    let id = statistics.AuthenticationId;
    // The id is only unique until the PC restarts; the logon's time makes
    // it so across restarts too.
    let mut data: *mut SECURITY_LOGON_SESSION_DATA = std::ptr::null_mut();
    // SAFETY: `id` is a valid LUID; `data` receives a buffer Windows owns.
    let status = unsafe { LsaGetLogonSessionData(&id, &mut data) };
    let mut logon_time = None;
    if !data.is_null() {
        if status.is_ok() {
            // SAFETY: Windows filled the structure `data` points at.
            logon_time = Some(unsafe { (*data).LogonTime });
        }
        // SAFETY: the buffer came from LsaGetLogonSessionData, freed once.
        let _ = unsafe { LsaFreeReturnBuffer(data.cast()) };
    }
    // Without the time the name could come back after a restart.
    let logon_time = logon_time?;
    Some(format!(
        "{:08x}{:08x}-{logon_time:x}",
        id.HighPart, id.LowPart
    ))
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
    fn the_connected_networks_have_names() {
        // Whatever this PC is connected to, and nothing at all is fine; a
        // service account (CI) may get no list.
        if let Some(names) = network_names() {
            for name in names {
                assert!(!name.trim().is_empty(), "a network with no name");
            }
        }
        // A second call on the same thread works after the first took COM
        // down again.
        let _ = network_names();
    }

    #[test]
    fn the_desktop_folder_is_an_absolute_path() {
        // An account with no Desktop has none: CI's service account.
        if let Some(desktop) = desktop_folder() {
            assert!(desktop.is_absolute(), "{}", desktop.display());
        }
    }

    #[test]
    fn the_logon_session_has_one_name_for_as_long_as_it_lasts() {
        let first = logon_session().expect("Windows names the logon");
        assert_eq!(logon_session().as_deref(), Some(first.as_str()));
        assert!(first.len() > 17, "{first}");
    }
}
