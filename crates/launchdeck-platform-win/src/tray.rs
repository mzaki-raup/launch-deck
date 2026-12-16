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
//! `GetMessageW`, so an idle tray costs no CPU. Other threads reach it only
//! through a [`UiWaker`]; the vault windows post what the user did to it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CheckMenuItem, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, FindWindowW, GA_ROOT, GWLP_USERDATA, GetAncestor,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, HMENU, IDI_APPLICATION,
    IMAGE_ICON, IsDialogMessageW, IsWindow, KillTimer, LR_DEFAULTCOLOR, LoadIconW, LoadImageW,
    MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, SetTimer, SetWindowLongPtrW, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_CREATE,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_NCCREATE, WM_NULL, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

/// The hidden window's class; a second launch finds the first by it.
const WINDOW_CLASS: PCWSTR = w!("LaunchDeckAgentWindow");
const ICON_ID: u32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
const WM_HANDOVER: u32 = WM_APP + 2;
/// Posted by a vault window, with no payload: its events wait in a queue on
/// this thread (`vault_window::take_events`), never in `lparam`, because any
/// process can post to this window.
pub(crate) const WM_VAULT_WINDOW: u32 = WM_APP + 3;
const WM_WAKE: u32 = WM_APP + 4;
/// Shows the settings placeholder outside the busy handler.
const WM_SHOW_SETTINGS: u32 = WM_APP + 5;
const TIMER_IDLE: usize = 1;

/// `TaskbarCreated`, registered once in `run`.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Set while a message is being handled. A menu or a message box opened by
    /// a handler runs its own message loop, which can dispatch another of our
    /// messages; that one waits in `PENDING` until the first handler is done,
    /// so the state is never borrowed twice and the agent is never re-entered.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static PENDING: RefCell<VecDeque<(u32, WPARAM, LPARAM)>> = const { RefCell::new(VecDeque::new()) };
}

const MENU_OPEN_SETTINGS: usize = 1;
const MENU_PAUSE_ALL: usize = 2;
const MENU_EXIT: usize = 3;
const MENU_UNLOCK_VAULT: usize = 4;
const MENU_LOCK_VAULT: usize = 5;

const WTS_SESSION_LOCK: usize = 0x7;
const WTS_SESSION_UNLOCK: usize = 0x8;
const PBT_APMSUSPEND: usize = 0x4;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;

/// What happened on the UI thread, for the agent to act on and log.
pub enum UiEvent {
    /// The window exists; the agent can open its own windows now.
    Ready,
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
    /// "Unlock Vault…" or "Create Vault…" was chosen.
    UnlockVault,
    LockVault,
    /// No keyboard or mouse input for the armed idle time ([`Ui::arm_idle`]).
    Idle,
    /// A [`UiWaker`] was woken: a worker has a result waiting.
    Wake,
    /// What the user did in a vault window.
    VaultWindow(crate::vault_window::VaultWindowEvent),
    Exit,
}

/// The vault's line in the tray menu (DESIGN §6.2, Q22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultMenu {
    /// No vault yet: "Create Vault…".
    Missing,
    /// "Unlock Vault…"; Lock Vault disabled.
    Locked,
    /// Lock Vault; "Unlock Vault…" disabled.
    Unlocked,
}

/// The UI thread's side of the tray, handed to the agent with each event.
pub struct Ui {
    hwnd: HWND,
    vault: Cell<VaultMenu>,
    idle_limit: Cell<Option<Duration>>,
}

impl Ui {
    /// The tray's window, which owns the vault windows' events.
    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn waker(&self) -> UiWaker {
        UiWaker(self.hwnd.0 as isize)
    }

    pub fn set_vault_menu(&self, menu: VaultMenu) {
        self.vault.set(menu);
    }

    /// Sends [`UiEvent::Idle`] once there has been no keyboard or mouse input
    /// for `limit`. One timer, set for when that could first be true and
    /// re-set from the last input when it fires: no polling (Q21).
    pub fn arm_idle(&self, limit: Duration) {
        self.idle_limit.set(Some(limit));
        self.set_idle_timer(limit.saturating_sub(last_input_age()));
    }

    pub fn disarm_idle(&self) {
        self.idle_limit.set(None);
        // SAFETY: killing our own window's timer; harmless if none is set.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_IDLE) };
    }

    fn set_idle_timer(&self, after: Duration) {
        let ms = after.as_millis().clamp(1_000, u128::from(u32::MAX / 2)) as u32;
        // SAFETY: a one-shot use of a timer on our own window, replaced on
        // each call and killed by disarm_idle.
        unsafe { SetTimer(Some(self.hwnd), TIMER_IDLE, ms, None) };
    }
}

/// Wakes the UI thread from another thread with [`UiEvent::Wake`].
#[derive(Debug, Clone, Copy)]
pub struct UiWaker(isize);

impl UiWaker {
    pub fn wake(&self) {
        // SAFETY: posting a private message to our tray window; if it is gone
        // the post fails harmlessly.
        let _ =
            unsafe { PostMessageW(Some(HWND(self.0 as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

/// How long since the last keyboard or mouse input in this session.
fn last_input_age() -> Duration {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: a sized struct; both are tick counts that wrap together.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return Duration::ZERO;
        }
        Duration::from_millis(u64::from(GetTickCount().wrapping_sub(info.dwTime)))
    }
}

/// Makes the process per-monitor DPI aware (v2), before its first window
/// (ADR-027, ui.md: 100–250 %). Fails harmlessly when already set.
pub fn set_dpi_aware() {
    // SAFETY: a process-wide setting with no other preconditions.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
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

/// The agent's handler for UI events.
type EventHandler = Box<dyn FnMut(UiEvent, &Ui)>;

struct State {
    on_event: EventHandler,
    ui: Ui,
    tooltip: String,
    paused: bool,
    taskbar_created: u32,
    state_file: PathBuf,
}

/// Shows the icon and runs the message loop until Exit.
pub fn run(
    options: TrayOptions,
    on_event: impl FnMut(UiEvent, &Ui) + 'static,
) -> windows::core::Result<()> {
    let mut on_event: EventHandler = Box::new(on_event);
    let ui = Ui {
        hwnd: HWND::default(),
        vault: Cell::new(VaultMenu::Missing),
        idle_limit: Cell::new(None),
    };
    if remove_stale_icon(&options.state_file) {
        on_event(UiEvent::StaleIconRemoved, &ui);
    }

    // SAFETY: the string is a valid literal; the id is used to re-add the
    // icon when Explorer restarts.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    let state = Box::new(State {
        on_event,
        ui,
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
            // Tab, Enter and Esc in a vault window.
            let root = GetAncestor(msg.hwnd, GA_ROOT);
            if crate::vault_window::is_vault_window(root) && IsDialogMessageW(root, &msg).as_bool()
            {
                continue;
            }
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
    let mut text = state.tooltip.clone();
    if state.paused {
        text.push_str(" (paused)");
    }
    if state.ui.vault.get() == VaultMenu::Locked {
        text.push_str(" (vault locked)");
    }
    text
}

/// Calls the agent, then refreshes the tooltip if the vault's state changed.
fn send(hwnd: HWND, state: &mut State, event: UiEvent) {
    let before = state.ui.vault.get();
    (state.on_event)(event, &state.ui);
    if state.ui.vault.get() != before {
        add_icon(hwnd, &tooltip_text(state), true);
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
    if msg == WM_SHOW_SETTINGS {
        show_settings_placeholder(hwnd);
        return LRESULT(0);
    }
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    let ours = matches!(
        msg,
        WM_CREATE
            | WM_VAULT_WINDOW
            | WM_WAKE
            | WM_TIMER
            | WM_TRAY
            | WM_HANDOVER
            | WM_WTSSESSION_CHANGE
            | WM_POWERBROADCAST
            | WM_DESTROY
    ) || (msg == taskbar_created && msg != 0);
    if !ours {
        // SAFETY: default processing of a message for our window.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if BUSY.get() {
        PENDING.with_borrow_mut(|p| p.push_back((msg, wparam, lparam)));
        return LRESULT(if msg == WM_POWERBROADCAST { 1 } else { 0 });
    }
    BUSY.set(true);
    // SAFETY: the pointer is valid (see the function's safety note); BUSY
    // makes this the only reference to the state on this, the only, thread.
    let result = handle(hwnd, unsafe { &mut *ptr }, msg, wparam, lparam);
    while let Some((m, w, l)) = PENDING.with_borrow_mut(VecDeque::pop_front) {
        // SAFETY: as above; WM_DESTROY clears the pointer, so a message after
        // it finds null and is dropped.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
        if ptr.is_null() {
            continue;
        }
        // SAFETY: as above.
        handle(hwnd, unsafe { &mut *ptr }, m, w, l);
    }
    BUSY.set(false);
    result
}

/// One of our messages, with the state borrowed once (see `wndproc`).
fn handle(hwnd: HWND, state: &mut State, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            state.ui.hwnd = hwnd;
            if add_icon(hwnd, &tooltip_text(state), false) {
                send(hwnd, state, UiEvent::IconShown);
            }
            let _ = std::fs::write(&state.state_file, (hwnd.0 as isize).to_string());
            // SAFETY: registering our own window for session notifications.
            let _ = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };
            send(hwnd, state, UiEvent::Ready);
            LRESULT(0)
        }
        WM_VAULT_WINDOW => {
            for event in crate::vault_window::take_events() {
                send(hwnd, state, UiEvent::VaultWindow(event));
            }
            LRESULT(0)
        }
        WM_WAKE => {
            send(hwnd, state, UiEvent::Wake);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_IDLE => {
            if let Some(limit) = state.ui.idle_limit.get() {
                let age = last_input_age();
                if age >= limit {
                    state.ui.disarm_idle();
                    send(hwnd, state, UiEvent::Idle);
                } else {
                    state.ui.set_idle_timer(limit - age);
                }
            }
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
            send(hwnd, state, UiEvent::SecondLaunch);
            open_settings(hwnd, state);
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 {
                WTS_SESSION_LOCK => send(hwnd, state, UiEvent::SessionLocked),
                WTS_SESSION_UNLOCK => send(hwnd, state, UiEvent::SessionUnlocked),
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 {
                PBT_APMSUSPEND => send(hwnd, state, UiEvent::Suspending),
                PBT_APMRESUMEAUTOMATIC => send(hwnd, state, UiEvent::Resumed),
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
            // Events nobody will handle now: dropping them zeroizes any
            // password they hold.
            drop(crate::vault_window::take_events());
            LRESULT(0)
        }
        m if m == state.taskbar_created && m != 0 => {
            // Explorer restarted: the icon is gone and must be added again.
            if add_icon(hwnd, &tooltip_text(state), false) {
                send(hwnd, state, UiEvent::IconShown);
            }
            LRESULT(0)
        }
        // SAFETY: default processing of a message for our window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn open_settings(hwnd: HWND, state: &mut State) {
    send(hwnd, state, UiEvent::OpenSettings);
    // The box is modal, so it opens outside the handler (WM_SHOW_SETTINGS):
    // a lock or a sleep while it is up must not wait for it to close.
    // SAFETY: a private message with no payload to our own window.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SHOW_SETTINGS, WPARAM(0), LPARAM(0)) };
}

/// The settings placeholder, shown with no state borrowed.
fn show_settings_placeholder(hwnd: HWND) {
    // SAFETY: a modal box owned by our window; its own loop keeps
    // dispatching this thread's messages, which the handler takes as usual.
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
    let Some(menu) = build_menu(state.paused, state.ui.vault.get()) else {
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
            send(hwnd, state, UiEvent::PauseChanged(state.paused));
        }
        MENU_UNLOCK_VAULT => send(hwnd, state, UiEvent::UnlockVault),
        MENU_LOCK_VAULT => send(hwnd, state, UiEvent::LockVault),
        MENU_EXIT => {
            send(hwnd, state, UiEvent::Exit);
            // Not DestroyWindow here: WM_DESTROY would arrive while this
            // handler runs, be deferred, and find the window gone. WM_CLOSE is
            // dispatched later, and DefWindowProcW destroys the window then.
            // SAFETY: posting to our own window.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

fn build_menu(paused: bool, vault: VaultMenu) -> Option<HMENU> {
    let (unlock_label, unlock_flags, lock_flags) = match vault {
        VaultMenu::Missing => (w!("Create Vault…"), MF_STRING, MF_STRING | MF_GRAYED),
        VaultMenu::Locked => (w!("Unlock Vault…"), MF_STRING, MF_STRING | MF_GRAYED),
        VaultMenu::Unlocked => (w!("Unlock Vault…"), MF_STRING | MF_GRAYED, MF_STRING),
    };
    // SAFETY: a new popup menu of string items and separators; the caller
    // destroys it.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        AppendMenuW(menu, MF_STRING, MENU_OPEN_SETTINGS, w!("Open Settings")).ok()?;
        AppendMenuW(menu, MF_STRING, MENU_PAUSE_ALL, w!("Pause All")).ok()?;
        CheckMenuItem(
            menu,
            MENU_PAUSE_ALL as u32,
            (if paused { MF_CHECKED } else { MF_UNCHECKED }).0,
        );
        AppendMenuW(menu, unlock_flags, MENU_UNLOCK_VAULT, unlock_label).ok()?;
        AppendMenuW(menu, lock_flags, MENU_LOCK_VAULT, w!("Lock Vault")).ok()?;
        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()).ok()?;
        AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit")).ok()?;
        Some(menu)
    }
}
