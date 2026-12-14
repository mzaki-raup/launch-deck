//! The tray icon, its menu, and the agent's hidden window (DESIGN §5.5).
//!
//! One hidden top-level `WS_POPUP` window owns the icon and receives session
//! and power broadcasts; a message-only window would never get them
//! (docs/GOTCHAS.md, Tray, Startup and Supervisor). The icon is identified by
//! that window and id 1, not by a GUID, because Windows ties a GUID to the
//! exe's path and a portable exe moves. The window handle is written to a
//! state file, so the next start can remove a dead run's icon.
//!
//! `run` blocks in the message loop until Exit is chosen. It waits in
//! `GetMessageW`, so an idle tray costs no CPU.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CheckMenuItem, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, HMENU, IDI_APPLICATION,
    IMAGE_ICON, IsWindow, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, MB_ICONINFORMATION, MB_OK,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetWindowLongPtrW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_LBUTTONDBLCLK, WM_NCCREATE,
    WM_NULL, WM_POWERBROADCAST, WM_RBUTTONUP, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

/// The hidden window's class; a second launch finds the first by it.
const WINDOW_CLASS: PCWSTR = w!("LaunchDeckAgentWindow");
const ICON_ID: u32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
const WM_HANDOVER: u32 = WM_APP + 2;

const MENU_OPEN_SETTINGS: usize = 1;
const MENU_PAUSE_ALL: usize = 2;
const MENU_EXIT: usize = 3;

const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;
const PBT_APMSUSPEND: usize = 0x4;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

/// What happened on the UI thread, for the agent to act on and log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    /// The tray icon is up (first time, or again after Explorer restarted).
    IconShown,
    /// A dead run's icon was removed at start.
    StaleIconRemoved,
    OpenSettings,
    PauseChanged(bool),
    /// A second launch handed over to this one.
    SecondLaunch,
    SessionLocked,
    SessionUnlocked,
    Suspending,
    Resumed,
    Exit,
}

pub struct TrayOptions {
    pub tooltip: String,
    /// Where the icon's window handle is kept between runs, e.g.
    /// `<data>\state\tray-window.txt`.
    pub state_file: PathBuf,
}

/// Asks a running instance to come forward (it opens Settings). Returns
/// whether one was found.
pub fn hand_over_to_running_instance() -> bool {
    // SAFETY: a valid class-name literal; no window name.
    let Ok(hwnd) = (unsafe { FindWindowW(WINDOW_CLASS, PCWSTR::null()) }) else {
        return false;
    };
    // SAFETY: posting a private message to a window of our own class.
    unsafe { PostMessageW(Some(hwnd), WM_HANDOVER, WPARAM(0), LPARAM(0)) }.is_ok()
}

struct State {
    on_event: Box<dyn FnMut(UiEvent)>,
    tooltip: String,
    paused: bool,
    taskbar_created: u32,
    state_file: PathBuf,
}

/// Shows the icon and runs the message loop until Exit.
pub fn run(
    options: TrayOptions,
    on_event: impl FnMut(UiEvent) + 'static,
) -> windows::core::Result<()> {
    let mut on_event: Box<dyn FnMut(UiEvent)> = Box::new(on_event);
    if remove_stale_icon(&options.state_file) {
        on_event(UiEvent::StaleIconRemoved);
    }

    // SAFETY: the string is a valid literal; the id is used to re-add the
    // icon when Explorer restarts.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let state = Box::new(State {
        on_event,
        tooltip: options.tooltip,
        paused: false,
        taskbar_created,
        state_file: options.state_file,
    });

    // SAFETY: GetModuleHandleW(None) returns this exe's module.
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: WINDOW_CLASS,
        ..Default::default()
    };
    // SAFETY: the class struct is fully initialised and lives for the call.
    unsafe { RegisterClassW(&class) };

    let state_ptr = Box::into_raw(state);
    // SAFETY: a hidden, zero-sized popup of our registered class. The state
    // pointer is passed as lpParam and stored by WM_NCCREATE; ownership is
    // taken back in WM_DESTROY handling below, after the loop ends.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WINDOW_CLASS,
            w!("Launch Deck"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            Some(state_ptr.cast()),
        )
    };
    let hwnd = match hwnd {
        Ok(h) => h,
        Err(e) => {
            // SAFETY: the window was never created, so nothing else holds
            // the pointer.
            drop(unsafe { Box::from_raw(state_ptr) });
            return Err(e);
        }
    };

    let mut msg = MSG::default();
    // SAFETY: a standard message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let _ = hwnd;
    // SAFETY: the window is destroyed (the loop ended on WM_QUIT, posted by
    // WM_DESTROY), so nothing else will read the pointer again.
    drop(unsafe { Box::from_raw(state_ptr) });
    Ok(())
}

/// Removes a dead run's icon, named by the window handle it saved.
fn remove_stale_icon(state_file: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(state_file) else {
        return false;
    };
    let _ = std::fs::remove_file(state_file);
    let Ok(raw) = text.trim().parse::<isize>() else {
        return false;
    };
    let hwnd = HWND(raw as *mut _);
    // SAFETY: IsWindow accepts any value. A live window with that handle is
    // someone else's now (handles are reused), so it is left alone.
    if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }
    let data = icon_data(hwnd);
    // SAFETY: NIM_DELETE with a fully initialised struct; it fails harmlessly
    // when Explorer has already dropped the icon.
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data) }.as_bool()
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn add_icon(hwnd: HWND, tooltip: &str, modify: bool) -> bool {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    let own_icon = load_app_icon();
    data.hIcon = match own_icon {
        Some(icon) => icon,
        // SAFETY: a stock icon, no module needed; only if the exe has no icon resource.
        None => unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
    };
    let tip: Vec<u16> = tooltip.encode_utf16().take(data.szTip.len() - 1).collect();
    data.szTip[..tip.len()].copy_from_slice(&tip);
    let op = if modify { NIM_MODIFY } else { NIM_ADD };
    // SAFETY: a fully initialised struct for our own window.
    let done = unsafe { Shell_NotifyIconW(op, &data) }.as_bool();
    if let Some(icon) = own_icon {
        // SAFETY: the shell keeps its own copy of the icon, so ours can go.
        let _ = unsafe { DestroyIcon(icon) };
    }
    done
}

/// The exe's own icon (resource id 1, linked from assets/icon/LaunchDeck.res)
/// at the small-icon size for the current DPI, so the tray gets the 16, 20, 24
/// or 32 px image instead of a scaled one.
fn load_app_icon() -> Option<HICON> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let (cx, cy) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
    // SAFETY: GetModuleHandleW(None) returns this exe's module.
    let module = unsafe { GetModuleHandleW(None) }.ok()?;
    // SAFETY: an integer resource id passed as MAKEINTRESOURCE; LoadImageW
    // returns an icon the caller destroys (no LR_SHARED).
    let handle = unsafe {
        LoadImageW(
            Some(module.into()),
            PCWSTR(1 as _),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        )
    }
    .ok()?;
    Some(HICON(handle.0))
}

fn tooltip_text(state: &State) -> String {
    if state.paused {
        format!("{} (paused)", state.tooltip)
    } else {
        state.tooltip.clone()
    }
}

/// # Safety
/// Called by Windows for our window only; GWLP_USERDATA holds the `State`
/// pointer from `run`, valid until `run` reclaims it after the loop.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE, lparam is the CREATESTRUCTW whose
        // lpCreateParams is the State pointer passed to CreateWindowExW.
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: storing a pointer in our own window's user data.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        // SAFETY: default processing of a message for our window.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: reads back the pointer stored above (null before WM_NCCREATE).
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
    if ptr.is_null() {
        // SAFETY: default processing of a message for our window.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: the pointer is valid (see the function's safety note) and only
    // this thread touches it, one message at a time.
    let state = unsafe { &mut *ptr };

    match msg {
        WM_CREATE => {
            if add_icon(hwnd, &tooltip_text(state), false) {
                (state.on_event)(UiEvent::IconShown);
            }
            let _ = std::fs::write(&state.state_file, (hwnd.0 as isize).to_string());
            // SAFETY: registering our own window for session notifications.
            let _ = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };
            LRESULT(0)
        }
        WM_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_menu(hwnd, state);
            } else if event == WM_LBUTTONDBLCLK {
                open_settings(hwnd, state);
            }
            LRESULT(0)
        }
        WM_HANDOVER => {
            (state.on_event)(UiEvent::SecondLaunch);
            open_settings(hwnd, state);
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 {
                WTS_SESSION_LOCK => (state.on_event)(UiEvent::SessionLocked),
                WTS_SESSION_UNLOCK => (state.on_event)(UiEvent::SessionUnlocked),
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 {
                PBT_APMSUSPEND => (state.on_event)(UiEvent::Suspending),
                PBT_APMRESUMEAUTOMATIC => (state.on_event)(UiEvent::Resumed),
                _ => {}
            }
            LRESULT(1)
        }
        WM_DESTROY => {
            let data = icon_data(hwnd);
            // SAFETY: removing our own icon and unregistering our window.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                let _ = WTSUnRegisterSessionNotification(hwnd);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            let _ = std::fs::remove_file(&state.state_file);
            LRESULT(0)
        }
        m if m == state.taskbar_created && m != 0 => {
            // Explorer restarted: the icon is gone and must be added again.
            if add_icon(hwnd, &tooltip_text(state), false) {
                (state.on_event)(UiEvent::IconShown);
            }
            LRESULT(0)
        }
        // SAFETY: default processing of a message for our window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn open_settings(hwnd: HWND, state: &mut State) {
    (state.on_event)(UiEvent::OpenSettings);
    // SAFETY: a modal box owned by our window; its own loop keeps
    // dispatching this thread's messages.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from("The settings app arrives in milestone M3."),
            &HSTRING::from("Launch Deck"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn show_menu(hwnd: HWND, state: &mut State) {
    let Some(menu) = build_menu(state.paused) else {
        return;
    };
    let mut at = POINT::default();
    // SAFETY: the classic tray-menu sequence: our window comes forward so the
    // menu closes when focus leaves, the menu returns the chosen id, and a
    // WM_NULL afterwards stops a second click being swallowed.
    let chosen = unsafe {
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        id.0 as usize
    };
    match chosen {
        MENU_OPEN_SETTINGS => open_settings(hwnd, state),
        MENU_PAUSE_ALL => {
            state.paused = !state.paused;
            add_icon(hwnd, &tooltip_text(state), true);
            (state.on_event)(UiEvent::PauseChanged(state.paused));
        }
        MENU_EXIT => {
            (state.on_event)(UiEvent::Exit);
            // SAFETY: destroying our own window; WM_DESTROY ends the loop.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        _ => {}
    }
}

fn build_menu(paused: bool) -> Option<HMENU> {
    // SAFETY: a new popup menu with three string items and a separator; the
    // caller destroys it.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        AppendMenuW(menu, MF_STRING, MENU_OPEN_SETTINGS, w!("Open Settings")).ok()?;
        AppendMenuW(menu, MF_STRING, MENU_PAUSE_ALL, w!("Pause All")).ok()?;
        CheckMenuItem(
            menu,
            MENU_PAUSE_ALL as u32,
            (if paused { MF_CHECKED } else { MF_UNCHECKED }).0,
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()).ok()?;
        AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit")).ok()?;
        Some(menu)
    }
}
