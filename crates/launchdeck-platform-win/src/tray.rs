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

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontIndirectW, DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, ExcludeClipRect, FillRect, GetDC, GetTextExtentPoint32W, HFONT,
    HGDIOBJ, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_DISABLED, ODS_GRAYED, ODS_SELECTED,
    ODT_MENU,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_BALLOONSHOW, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CREATESTRUCTW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyMenu, DispatchMessageW, DrawIconEx, FindWindowW,
    GA_ROOT, GWLP_USERDATA, GetAncestor, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowThreadProcessId, HICON, HMENU, ICONINFO, IDI_APPLICATION,
    IMAGE_ICON, InsertMenuItemW, IsDialogMessageW, IsWindow, KillTimer, LR_DEFAULTCOLOR, LoadIconW,
    LoadImageW, MB_ICONINFORMATION, MB_OK, MENUINFO, MENUITEMINFOW, MFS_CHECKED, MFS_ENABLED,
    MFS_GRAYED, MFT_OWNERDRAW, MFT_SEPARATOR, MFT_STRING, MIIM_DATA, MIIM_FTYPE, MIIM_ID,
    MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, MIM_BACKGROUND, MSG, MessageBoxW, NONCLIENTMETRICSW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SPI_GETNONCLIENTMETRICS, SetForegroundWindow, SetMenuInfo, SetTimer,
    SetWindowLongPtrW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_CLOSE, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_DRAWITEM, WM_ENDSESSION, WM_LBUTTONDBLCLK,
    WM_MEASUREITEM, WM_NCCREATE, WM_NULL, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMECHANGE,
    WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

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
/// The supervisor's pipe broke: posted, so the agent hears of it outside a
/// busy handler.
const WM_SUPERVISOR_GONE: u32 = WM_APP + 6;
/// `--vault-add` handed over, with no payload: the agent opens its own
/// add-entry window, so no secret crosses processes (FEAT-0033).
const WM_VAULT_ADD: u32 = WM_APP + 7;
const TIMER_IDLE: usize = 1;
const TIMER_HEARTBEAT: usize = 2;
const TIMER_DIGEST: usize = 3;
/// The tray-icon protocol with `NIN_BALLOONUSERCLICK` and `WM_CONTEXTMENU`
/// (ADR-028).
const NOTIFYICON_VERSION_4: u32 = 4;
/// A balloon closed sooner than this after it showed was never seen
/// (ADR-028).
const SUPPRESSED_WITHIN: Duration = Duration::from_millis(500);
/// How often the UI thread tells the supervisor it is alive (DESIGN §12.2).
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(5);

/// `TaskbarCreated`, registered once in `run`.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Set while a message is being handled. A menu or a message box opened by
    /// a handler runs its own message loop, which can dispatch another of our
    /// messages; that one waits in `PENDING` until the first handler is done,
    /// so the state is never borrowed twice and the agent is never re-entered.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static PENDING: RefCell<VecDeque<(u32, WPARAM, LPARAM)>> = const { RefCell::new(VecDeque::new()) };
    /// The menu's font while a dark menu is open (ADR-032).
    static MENU_FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
    /// The Run Job items' labels while a menu is open, for the dark menu's
    /// drawing.
    static MENU_JOBS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The shell refused `NOTIFYICON_VERSION_4` the last time the icon was
    /// added: right-clicks would then come as `WM_RBUTTONUP` (BUG-0002).
    static VERSION_REFUSED: Cell<bool> = const { Cell::new(false) };
    /// The pipe to the supervisor, written by the heartbeat timer. It touches
    /// no other state, so it runs while a handler is busy too: an open menu
    /// isn't a hang.
    static HEARTBEAT: RefCell<Option<crate::watch::Heartbeat>> = const { RefCell::new(None) };
    /// The text of the box `WM_SHOW_SETTINGS` shows, set by [`Ui::show_box`].
    /// Not in the state, which a handler may have borrowed when the box's
    /// message comes.
    static BOX_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The menu's labels. A dark menu is owner-drawn, and an item's data is its
/// label's index here; 0 is the separator.
const LABELS: [&str; 10] = [
    "",
    "Open Settings",
    "Pause All",
    "Create Vault…",
    "Unlock Vault…",
    "Lock Vault",
    "Exit",
    "Run Job",
    "Safe Mode: Only Manual Runs",
    "Leave Safe Mode",
];
/// The safe-mode lines' indices in [`LABELS`].
const LABEL_SAFE_MODE: usize = 8;
const LABEL_LEAVE_SAFE_MODE: usize = 9;
/// The index of "Run Job" in [`LABELS`]; it opens the submenu.
const LABEL_RUN_JOB: usize = 7;
/// A Run Job item's data and id: this plus its place in the list.
const MENU_JOB_FIRST: usize = 1000;
/// A job's name in the menu is cut in the middle beyond this many characters.
const JOB_LABEL_MAX: usize = 48;
/// The check-mark column of a dark menu, in DIPs.
const MENU_CHECK_COLUMN: i32 = 28;

const MENU_OPEN_SETTINGS: usize = 1;
const MENU_PAUSE_ALL: usize = 2;
const MENU_EXIT: usize = 3;
const MENU_UNLOCK_VAULT: usize = 4;
const MENU_LOCK_VAULT: usize = 5;
/// The submenu's parent; choosing it does nothing.
const MENU_RUN_JOB: usize = 6;
/// Safe mode's own line, always disabled.
const MENU_SAFE_MODE: usize = 7;
const MENU_LEAVE_SAFE_MODE: usize = 8;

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
    /// The shell refused the icon's version 4, under which a right-click
    /// opens the menu (BUG-0002).
    IconVersionRefused,
    /// The tray menu closed: whether an item was chosen, and whether the
    /// agent's window came forward for it (BUG-0002).
    MenuClosed {
        chose: bool,
        came_forward: bool,
    },
    OpenSettings,
    PauseChanged(bool),
    /// A second launch handed over to this one.
    SecondLaunch,
    /// `--vault-add` handed over: open the add-entry window.
    VaultAdd,
    SessionLocked,
    SessionUnlocked,
    Suspending,
    Resumed,
    /// The clock or the time zone was changed (`WM_TIMECHANGE`).
    ClockChanged,
    /// A job was chosen under "Run Job": its id.
    RunJob(String),
    /// "Unlock Vault…" or "Create Vault…" was chosen.
    UnlockVault,
    LockVault,
    /// No keyboard or mouse input for the armed idle time ([`Ui::arm_idle`]).
    Idle,
    /// A [`UiWaker`] was woken: a worker has a result waiting.
    Wake,
    /// What the user did in a vault window.
    VaultWindow(crate::vault_window::VaultWindowEvent),
    /// Windows is logging the user off or shutting down, and ends this
    /// process when the handler returns: whatever Exit would do afterwards
    /// has to be done in the handler.
    SessionEnding,
    Exit,
    /// "Leave Safe Mode" was chosen. The window closes after the handler, as
    /// on Exit.
    LeaveSafeMode,
    /// The supervisor's pipe broke: nothing restarts the agent any more.
    SupervisorGone,
    /// The time armed with [`Ui::arm_digest`] has come.
    DigestDue,
    /// The user clicked the balloon that was up.
    NoticeClicked,
    /// Windows closed the balloon as it showed it (Do not disturb or the
    /// like): nobody saw it (ADR-028).
    NoticeSuppressed,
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
    /// The jobs under "Run Job": id and name.
    jobs: RefCell<Vec<(String, String)>>,
    /// Failures since the user last looked: the icon's red badge.
    errors: Cell<bool>,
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

    /// Whether there were failures since the user last looked: the icon's
    /// red badge and its tooltip (docs/specs/notifications.md §4.4). Shown
    /// once the handler returns.
    pub fn set_errors(&self, errors: bool) {
        self.errors.set(errors);
    }

    /// Shows `text` in an information box once the handler has returned
    /// (the settings placeholder until M3).
    pub fn show_box(&self, text: String) {
        BOX_TEXT.set(Some(text));
        // SAFETY: a private message with no payload to our own window.
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_SHOW_SETTINGS, WPARAM(0), LPARAM(0)) };
    }

    /// Sends [`UiEvent::DigestDue`] once, after `after`; replaces a time
    /// armed before.
    pub fn arm_digest(&self, after: Duration) {
        let ms = after.as_millis().clamp(1_000, u128::from(u32::MAX / 2)) as u32;
        // SAFETY: a one-shot use of a timer on our own window, killed when
        // it fires.
        unsafe { SetTimer(Some(self.hwnd), TIMER_DIGEST, ms, None) };
    }

    /// The jobs the tray's "Run Job" menu offers, as (id, name), in the
    /// order to show them.
    pub fn set_jobs(&self, jobs: Vec<(String, String)>) {
        *self.jobs.borrow_mut() = jobs;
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

    /// Shows a tray balloon (ADR-013, ADR-028). Text is cut to what Windows
    /// takes: 63 characters of title, 255 of text.
    pub fn notify(&self, title: &str, text: &str) {
        let mut data = icon_data(self.hwnd);
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        let title: Vec<u16> = title
            .encode_utf16()
            .take(data.szInfoTitle.len() - 1)
            .collect();
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        let text: Vec<u16> = text.encode_utf16().take(data.szInfo.len() - 1).collect();
        data.szInfo[..text.len()].copy_from_slice(&text);
        // SAFETY: a fully initialised struct for our own icon.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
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
pub(crate) fn last_input_age() -> Duration {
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
    /// The supervisor's pipe, when a supervisor started this agent: written
    /// every [`HEARTBEAT_EVERY`] from this thread.
    pub heartbeat: Option<crate::watch::Heartbeat>,
    /// Safe mode: a badge on the icon, the tooltip, and two menu lines.
    pub safe_mode: bool,
}

/// Writes a last byte to the supervisor and stops the heartbeat. For the
/// agent's handler, on the UI thread; nothing happens without a supervisor.
pub fn end_heartbeat(last: u8) {
    if let Some(heartbeat) = HEARTBEAT.take() {
        heartbeat.last(last);
    }
}

/// Asks a running instance to come forward (it opens Settings). Returns
/// whether one was found.
pub fn hand_over_to_running_instance() -> bool {
    hand_over_to(WINDOW_CLASS, WM_HANDOVER)
}

/// Asks the running agent to open its add-entry window (`--vault-add`).
/// Returns whether one was found.
pub fn hand_over_vault_add() -> bool {
    hand_over_to(WINDOW_CLASS, WM_VAULT_ADD)
}

/// Posts `msg`, with no payload, to the first window of `class`.
fn hand_over_to(class: PCWSTR, msg: u32) -> bool {
    // SAFETY: a valid class name; no window name.
    let Ok(hwnd) = (unsafe { FindWindowW(class, PCWSTR::null()) }) else {
        return false;
    };
    let mut pid = 0;
    // SAFETY: asking which process owns that window; then letting it come to
    // the front, which Windows allows only because this process was just
    // started by the user.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
    }
    // SAFETY: posting a private message with no payload to a window of our
    // own class.
    unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// The agent's handler for UI events.
type EventHandler = Box<dyn FnMut(UiEvent, &Ui)>;

struct State {
    on_event: EventHandler,
    ui: Ui,
    tooltip: String,
    paused: bool,
    safe_mode: bool,
    taskbar_created: u32,
    state_file: PathBuf,
    /// When the balloon that is up was shown.
    balloon_shown: Option<std::time::Instant>,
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
        jobs: RefCell::new(Vec::new()),
        errors: Cell::new(false),
    };
    if remove_stale_icon(&options.state_file) {
        on_event(UiEvent::StaleIconRemoved, &ui);
    }

    // SAFETY: the string is a valid literal; the id is used to re-add the
    // icon when Explorer restarts.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    HEARTBEAT.set(options.heartbeat);
    let state = Box::new(State {
        on_event,
        ui,
        tooltip: options.tooltip,
        paused: false,
        safe_mode: options.safe_mode,
        taskbar_created,
        state_file: options.state_file,
        balloon_shown: None,
    });

    // The vault add window's Browse uses the shell's file dialog, a COM
    // object; this thread is its apartment for the agent's life.
    // SAFETY: once, on the UI thread, before any COM call.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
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

/// The badges the icon carries: safe mode's, and the errors'.
fn badges(state: &State) -> (bool, bool) {
    (state.safe_mode, state.ui.errors.get())
}

fn add_icon(hwnd: HWND, tooltip: &str, modify: bool, (safe, errors): (bool, bool)) -> bool {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    let mut own_icon = load_app_icon();
    if (safe || errors)
        && let Some(icon) = own_icon
    {
        // The badged copy replaces the plain one; without it the plain icon
        // stays, and the tooltip and the menu still say so.
        if let Some(badged) = badged(icon, safe, errors) {
            // SAFETY: our own icon from load_app_icon, used no more.
            let _ = unsafe { DestroyIcon(icon) };
            own_icon = Some(badged);
        }
    }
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
    if done && !modify {
        let mut version = icon_data(hwnd);
        version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: as above; only the version is read.
        let set = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &version) }.as_bool();
        VERSION_REFUSED.set(!set);
    }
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

/// The app icon with safe mode's warning badge in its lower right quarter
/// and the errors' badge in its upper right, drawn here so they are sharp
/// at the small-icon size of any DPI.
fn badged(icon: HICON, safe: bool, errors: bool) -> Option<HICON> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let (cx, cy) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: cx,
        // Negative: rows from the top.
        biHeight: -cy,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a memory DC and a 32-bit DIB section of the icon's size, both
    // freed below; `bits` points at the DIB's pixels while it lives, and
    // nothing else uses them.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let Some(dib) = dib.filter(|_| !bits.is_null()) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, HGDIOBJ(dib.0));
        let _ = DrawIconEx(dc, 0, 0, icon, cx, cy, 0, None, DI_NORMAL);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (cx * cy) as usize);
        if safe {
            draw_badge(pixels, cx as usize, cy as usize);
        }
        if errors {
            draw_error_badge(pixels, cx as usize, cy as usize);
        }
        let mask = CreateBitmap(cx, cy, 1, 1, None);
        let made = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: dib,
            ..Default::default()
        });
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        made.ok()
    }
}

/// Draws the badge into 32-bit ARGB pixels, `w` by `h`, rows from the top:
/// an amber disc with a dark rim and a dark "!".
fn draw_badge(pixels: &mut [u32], w: usize, h: usize) {
    const AMBER: u32 = 0xFF_F0_A0_00;
    const DARK: u32 = 0xFF_20_20_20;
    make_opaque(pixels);
    let r = w.min(h) as f32 * 0.3;
    let (cx, cy) = (w as f32 - r, h as f32 - r);
    let bar = (r * 0.35).max(1.0);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            if d > r {
                continue;
            }
            let in_mark = (px - cx).abs() <= bar / 2.0
                && ((py >= cy - r * 0.62 && py <= cy + r * 0.12)
                    || (py >= cy + r * 0.32 && py <= cy + r * 0.62));
            pixels[y * w + x] = if d > r - 1.0 || in_mark { DARK } else { AMBER };
        }
    }
}

/// DrawIconEx may leave every alpha at 0 on a DIB that had none: then
/// whatever it drew is opaque.
fn make_opaque(pixels: &mut [u32]) {
    if pixels.iter().all(|p| p >> 24 == 0) {
        for p in pixels.iter_mut().filter(|p| **p != 0) {
            *p |= 0xFF00_0000;
        }
    }
}

/// Draws the errors' badge into 32-bit ARGB pixels, `w` by `h`, rows from
/// the top: a red disc with a white "×" in the upper right corner.
fn draw_error_badge(pixels: &mut [u32], w: usize, h: usize) {
    const RED: u32 = 0xFF_D0_20_20;
    const WHITE: u32 = 0xFF_FF_FF_FF;
    make_opaque(pixels);
    let r = w.min(h) as f32 * 0.3;
    let (cx, cy) = (w as f32 - r, r);
    let bar = (r * 0.3).max(0.75);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            if (dx * dx + dy * dy).sqrt() > r {
                continue;
            }
            let arm = dx.abs().max(dy.abs()) <= r * 0.5;
            let on_cross = arm
                && ((dx - dy).abs() <= bar * std::f32::consts::SQRT_2
                    || (dx + dy).abs() <= bar * std::f32::consts::SQRT_2);
            pixels[y * w + x] = if on_cross { WHITE } else { RED };
        }
    }
}

fn tooltip_text(state: &State) -> String {
    let mut text = state.tooltip.clone();
    if state.safe_mode {
        text.push_str(" (safe mode)");
    }
    if state.ui.errors.get() {
        text.push_str(" (errors since you last looked)");
    }
    if state.paused {
        text.push_str(" (paused)");
    }
    if state.ui.vault.get() == VaultMenu::Locked {
        text.push_str(" (vault locked)");
    }
    text
}

/// Whether a balloon that timed out at `now` was never seen: it closed
/// within [`SUPPRESSED_WITHIN`] of showing (Do not disturb, ADR-028).
fn was_suppressed(shown: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    shown.is_some_and(|at| now.saturating_duration_since(at) < SUPPRESSED_WITHIN)
}

/// Calls the agent, then refreshes the tooltip if the vault's state changed.
fn send(hwnd: HWND, state: &mut State, event: UiEvent) {
    let before = (state.ui.vault.get(), state.ui.errors.get());
    (state.on_event)(event, &state.ui);
    if (state.ui.vault.get(), state.ui.errors.get()) != before {
        add_icon(hwnd, &tooltip_text(state), true, badges(state));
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
        if let Some(text) = BOX_TEXT.take() {
            show_box(hwnd, &text);
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER && wparam.0 == TIMER_HEARTBEAT {
        beat(hwnd);
        return LRESULT(0);
    }
    // Theme messages touch no state, so they run even while a handler is
    // busy: the menu's own loop sends the owner-draw ones.
    match msg {
        WM_SETTINGCHANGE => {
            // Windows' app mode or High Contrast may have changed.
            if crate::theme::refresh() {
                crate::vault_window::retheme_all();
            }
        }
        WM_MEASUREITEM => {
            // SAFETY: for WM_MEASUREITEM, lparam is a MEASUREITEMSTRUCT for
            // this call.
            let item = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
            if item.CtlType == ODT_MENU {
                measure_menu_item(hwnd, item);
                return LRESULT(1);
            }
        }
        WM_DRAWITEM => {
            // SAFETY: for WM_DRAWITEM, lparam is a DRAWITEMSTRUCT for this call.
            let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            if item.CtlType == ODT_MENU {
                draw_menu_item(hwnd, item);
                return LRESULT(1);
            }
        }
        _ => {}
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
            | WM_VAULT_ADD
            | WM_WTSSESSION_CHANGE
            | WM_POWERBROADCAST
            | WM_TIMECHANGE
            | WM_ENDSESSION
            | WM_SUPERVISOR_GONE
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
            if HEARTBEAT.with_borrow(Option::is_some) {
                beat(hwnd);
                let every = HEARTBEAT_EVERY.as_millis() as u32;
                // SAFETY: a repeating timer on our own window, for its life.
                unsafe { SetTimer(Some(hwnd), TIMER_HEARTBEAT, every, None) };
            }
            if add_icon(hwnd, &tooltip_text(state), false, badges(state)) {
                send(hwnd, state, UiEvent::IconShown);
                if VERSION_REFUSED.get() {
                    send(hwnd, state, UiEvent::IconVersionRefused);
                }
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
        WM_TIMER if wparam.0 == TIMER_DIGEST => {
            // SAFETY: killing our own window's one-shot timer.
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_DIGEST) };
            send(hwnd, state, UiEvent::DigestDue);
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
            // NOTIFYICON_VERSION_4: the event is the low word, and a
            // right-click (or the menu key) is WM_CONTEXTMENU.
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_CONTEXTMENU => show_menu(hwnd, state),
                WM_LBUTTONDBLCLK => open_settings(hwnd, state),
                NIN_BALLOONSHOW => state.balloon_shown = Some(std::time::Instant::now()),
                NIN_BALLOONTIMEOUT => {
                    let shown = state.balloon_shown.take();
                    if was_suppressed(shown, std::time::Instant::now()) {
                        send(hwnd, state, UiEvent::NoticeSuppressed);
                    }
                }
                NIN_BALLOONUSERCLICK => {
                    state.balloon_shown = None;
                    send(hwnd, state, UiEvent::NoticeClicked);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HANDOVER => {
            send(hwnd, state, UiEvent::SecondLaunch);
            open_settings(hwnd, state);
            LRESULT(0)
        }
        WM_VAULT_ADD => {
            send(hwnd, state, UiEvent::VaultAdd);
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
        WM_TIMECHANGE => {
            send(hwnd, state, UiEvent::ClockChanged);
            LRESULT(0)
        }
        WM_SUPERVISOR_GONE => {
            send(hwnd, state, UiEvent::SupervisorGone);
            LRESULT(0)
        }
        // wparam 0: the logoff was called off after all.
        WM_ENDSESSION if wparam.0 != 0 => {
            // Asks Windows for the time to finish, and says why on its
            // "closing apps" screen. Refused: the work is done all the same.
            // SAFETY: our own window, and a NUL-terminated literal.
            let _ = unsafe { ShutdownBlockReasonCreate(hwnd, w!("Dismounting volumes")) };
            send(hwnd, state, UiEvent::SessionEnding);
            // SAFETY: our own window.
            let _ = unsafe { ShutdownBlockReasonDestroy(hwnd) };
            LRESULT(0)
        }
        WM_ENDSESSION => LRESULT(0),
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
            if add_icon(hwnd, &tooltip_text(state), false, badges(state)) {
                send(hwnd, state, UiEvent::IconShown);
                if VERSION_REFUSED.get() {
                    send(hwnd, state, UiEvent::IconVersionRefused);
                }
            }
            LRESULT(0)
        }
        // SAFETY: default processing of a message for our window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The heartbeat timer: one byte to the supervisor. When the pipe has
/// broken the timer stops, and the agent hears of it.
fn beat(hwnd: HWND) {
    let alive = HEARTBEAT.with_borrow_mut(|h| h.as_mut().is_none_or(|h| h.beat()));
    if !alive {
        HEARTBEAT.take();
        // SAFETY: our own window's timer, and a private message with no
        // payload to it.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_HEARTBEAT);
            let _ = PostMessageW(Some(hwnd), WM_SUPERVISOR_GONE, WPARAM(0), LPARAM(0));
        }
    }
}

/// The agent answers with [`Ui::show_box`]: the box is modal, so it opens
/// outside the handler (WM_SHOW_SETTINGS), and a lock or a sleep while it is
/// up doesn't wait for it to close.
fn open_settings(hwnd: HWND, state: &mut State) {
    send(hwnd, state, UiEvent::OpenSettings);
}

/// The box of [`Ui::show_box`], shown with no state borrowed.
fn show_box(hwnd: HWND, text: &str) {
    // SAFETY: a modal box owned by our window; its own loop keeps
    // dispatching this thread's messages, which the handler takes as usual.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            &HSTRING::from(text),
            &HSTRING::from("Launch Deck"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn show_menu(hwnd: HWND, state: &mut State) {
    let dark = crate::theme::is_dark();
    let jobs: Vec<String> = state
        .ui
        .jobs
        .borrow()
        .iter()
        .map(|(_, name)| job_label(name))
        .collect();
    let Some(menu) = build_menu(state.paused, state.ui.vault.get(), &jobs, dark) else {
        return;
    };
    if state.safe_mode {
        add_safe_mode_items(menu, dark);
    }
    MENU_JOBS.set(jobs);
    if dark {
        MENU_FONT.set(menu_font(hwnd));
    }
    let mut at = POINT::default();
    // SAFETY: the classic tray-menu sequence: our window comes forward so the
    // menu closes when focus leaves, the menu returns the chosen id, and a
    // WM_NULL afterwards stops a second click being swallowed.
    let (chosen, came_forward) = unsafe {
        let _ = GetCursorPos(&mut at);
        let came_forward = SetForegroundWindow(hwnd).as_bool();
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
        (id.0 as usize, came_forward)
    };
    MENU_JOBS.take();
    let font = MENU_FONT.replace(HFONT::default());
    if !font.is_invalid() {
        // SAFETY: the menu is gone, so nothing draws with its font any more.
        let _ = unsafe { DeleteObject(HGDIOBJ(font.0)) };
    }
    send(
        hwnd,
        state,
        UiEvent::MenuClosed {
            chose: chosen != 0,
            came_forward,
        },
    );
    match chosen {
        MENU_OPEN_SETTINGS => open_settings(hwnd, state),
        MENU_PAUSE_ALL => {
            state.paused = !state.paused;
            add_icon(hwnd, &tooltip_text(state), true, badges(state));
            send(hwnd, state, UiEvent::PauseChanged(state.paused));
        }
        MENU_UNLOCK_VAULT => send(hwnd, state, UiEvent::UnlockVault),
        MENU_LOCK_VAULT => send(hwnd, state, UiEvent::LockVault),
        job if job >= MENU_JOB_FIRST => {
            let id = chosen_job(&state.ui.jobs.borrow(), job);
            if let Some(id) = id {
                send(hwnd, state, UiEvent::RunJob(id));
            }
        }
        MENU_LEAVE_SAFE_MODE => {
            send(hwnd, state, UiEvent::LeaveSafeMode);
            // As for Exit, below.
            // SAFETY: posting to our own window.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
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

/// The id of the job behind a chosen Run Job item.
fn chosen_job(jobs: &[(String, String)], chosen: usize) -> Option<String> {
    let (id, _) = jobs.get(chosen.checked_sub(MENU_JOB_FIRST)?)?;
    Some(id.clone())
}

/// A job's name as a menu label: cut in the middle when long, and with `&`
/// doubled, which a menu would otherwise read as "underline the next letter".
fn job_label(name: &str) -> String {
    shorten_middle(name, JOB_LABEL_MAX).replace('&', "&&")
}

/// `name` cut in the middle to at most `max` characters, with an ellipsis
/// where it was cut.
pub fn shorten_middle(name: &str, max: usize) -> String {
    let count = name.chars().count();
    if count > max && max > 1 {
        let head = (max - 1) / 2;
        let tail = max - 1 - head;
        let start: String = name.chars().take(head).collect();
        let end: String = name.chars().skip(count - tail).collect();
        format!("{start}…{end}")
    } else {
        name.to_string()
    }
}

/// The "Run Job" submenu: one item per job, in the order given.
fn build_jobs_menu(jobs: &[String], dark: bool) -> Option<HMENU> {
    // SAFETY: as in build_menu; the parent menu owns this one once it is
    // attached, and destroys it.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (position, label) in jobs.iter().enumerate() {
            let mut text: Vec<u16> = label.encode_utf16().chain([0]).collect();
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STRING,
                fType: if dark {
                    MFT_STRING | MFT_OWNERDRAW
                } else {
                    MFT_STRING
                },
                wID: (MENU_JOB_FIRST + position) as u32,
                dwItemData: MENU_JOB_FIRST + position,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            if InsertMenuItemW(menu, position as u32, true, &item).is_err() {
                let _ = DestroyMenu(menu);
                return None;
            }
        }
        if dark {
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND,
                hbrBack: crate::theme::brushes().background,
                ..Default::default()
            };
            let _ = SetMenuInfo(menu, &info);
        }
        Some(menu)
    }
}

fn build_menu(paused: bool, vault: VaultMenu, jobs: &[String], dark: bool) -> Option<HMENU> {
    // (greyed, id, index into LABELS); index 0 is the separator.
    let (unlock, unlock_greyed, lock_greyed) = match vault {
        VaultMenu::Missing => (3, false, true),
        VaultMenu::Locked => (4, false, true),
        VaultMenu::Unlocked => (4, true, false),
    };
    let items = [
        (false, MENU_OPEN_SETTINGS, 1),
        // Disabled, not hidden, when there is no job to run.
        (jobs.is_empty(), MENU_RUN_JOB, LABEL_RUN_JOB),
        (false, MENU_PAUSE_ALL, 2),
        (unlock_greyed, MENU_UNLOCK_VAULT, unlock),
        (lock_greyed, MENU_LOCK_VAULT, 5),
        (false, 0, 0),
        (false, MENU_EXIT, 6),
    ];
    // SAFETY: a new popup menu; each item is inserted from a complete
    // MENUITEMINFOW whose label buffer outlives the call (the menu copies it).
    // The caller destroys the menu.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (position, (greyed, id, label)) in items.into_iter().enumerate() {
            // Every item keeps its text, owner-drawn or not, so a screen
            // reader can name it (ADR-032). The data is the label's index.
            let mut text: Vec<u16> = LABELS[label].encode_utf16().chain([0]).collect();
            let mut kind = if label == 0 {
                MFT_SEPARATOR
            } else {
                MFT_STRING
            };
            if dark {
                kind |= MFT_OWNERDRAW;
            }
            let mut state = if greyed { MFS_GRAYED } else { MFS_ENABLED };
            if id == MENU_PAUSE_ALL && paused {
                state |= MFS_CHECKED;
            }
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_DATA | MIIM_STRING,
                fType: kind,
                fState: state,
                wID: id as u32,
                dwItemData: label,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            if id == MENU_RUN_JOB && !jobs.is_empty() {
                item.fMask |= MIIM_SUBMENU;
                item.hSubMenu = build_jobs_menu(jobs, dark)?;
            }
            if InsertMenuItemW(menu, position as u32, true, &item).is_err() {
                // Not attached, so the parent menu wouldn't destroy it.
                if !item.hSubMenu.is_invalid() {
                    let _ = DestroyMenu(item.hSubMenu);
                }
                let _ = DestroyMenu(menu);
                return None;
            }
        }
        if dark {
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND,
                hbrBack: crate::theme::brushes().background,
                ..Default::default()
            };
            let _ = SetMenuInfo(menu, &info);
        }
        Some(menu)
    }
}

/// Safe mode's two lines and a separator, at the top of the menu: its own
/// line, disabled, then Leave Safe Mode.
fn add_safe_mode_items(menu: HMENU, dark: bool) {
    let items = [
        (true, MENU_SAFE_MODE, LABEL_SAFE_MODE),
        (false, MENU_LEAVE_SAFE_MODE, LABEL_LEAVE_SAFE_MODE),
        (false, 0, 0),
    ];
    for (position, (greyed, id, label)) in items.into_iter().enumerate() {
        let mut text: Vec<u16> = LABELS[label].encode_utf16().chain([0]).collect();
        let mut kind = if label == 0 {
            MFT_SEPARATOR
        } else {
            MFT_STRING
        };
        if dark {
            kind |= MFT_OWNERDRAW;
        }
        let item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_DATA | MIIM_STRING,
            fType: kind,
            fState: if greyed { MFS_GRAYED } else { MFS_ENABLED },
            wID: id as u32,
            dwItemData: label,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: a menu the caller owns, and a complete item whose label
        // outlives the call (the menu copies it).
        let _ = unsafe { InsertMenuItemW(menu, position as u32, true, &item) };
    }
}

/// Windows' menu font for the tray window's DPI.
fn menu_font(hwnd: HWND) -> HFONT {
    // SAFETY: our own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct is sized as the call expects; the font is deleted
    // after the menu closes.
    unsafe {
        if SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()),
            0,
            dpi,
        )
        .is_err()
        {
            return HFONT::default();
        }
        CreateFontIndirectW(&metrics.lfMenuFont)
    }
}

fn menu_px(hwnd: HWND, dip: i32) -> i32 {
    // SAFETY: our own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    dip * dpi as i32 / 96
}

fn menu_label(data: usize) -> Vec<u16> {
    if data >= MENU_JOB_FIRST {
        return MENU_JOBS.with_borrow(|jobs| {
            jobs.get(data - MENU_JOB_FIRST)
                .map(|label| label.encode_utf16().collect())
                .unwrap_or_default()
        });
    }
    LABELS
        .get(data)
        .copied()
        .unwrap_or("")
        .encode_utf16()
        .collect()
}

/// The size of a dark menu's item (`WM_MEASUREITEM`).
fn measure_menu_item(hwnd: HWND, item: &mut MEASUREITEMSTRUCT) {
    if item.itemData == 0 {
        item.itemWidth = 0;
        item.itemHeight = menu_px(hwnd, 9) as u32;
        return;
    }
    let label = menu_label(item.itemData);
    let mut size = SIZE::default();
    // SAFETY: a screen DC for our window, with the menu's font selected for
    // the measurement and put back before the DC is released.
    unsafe {
        let dc = GetDC(Some(hwnd));
        let old = SelectObject(dc, HGDIOBJ(MENU_FONT.get().0));
        let _ = GetTextExtentPoint32W(dc, &label, &mut size);
        SelectObject(dc, old);
        ReleaseDC(Some(hwnd), dc);
    }
    item.itemWidth = (size.cx + menu_px(hwnd, MENU_CHECK_COLUMN + 24)) as u32;
    item.itemHeight = (size.cy + menu_px(hwnd, 10)) as u32;
}

/// Draws a dark menu's item (`WM_DRAWITEM`): the hovered one raised, greyed
/// ones dim, the separator a thin line, a tick for Pause All.
fn draw_menu_item(hwnd: HWND, item: &DRAWITEMSTRUCT) {
    let brushes = crate::theme::brushes();
    let grayed = (item.itemState.0 & (ODS_GRAYED.0 | ODS_DISABLED.0)) != 0;
    let hovered = (item.itemState.0 & ODS_SELECTED.0) != 0 && !grayed && item.itemData != 0;
    let rect = item.rcItem;
    // SAFETY: drawing into the DC Windows passed for this item, with the
    // menu's font selected and put back.
    unsafe {
        FillRect(
            item.hDC,
            &rect,
            if hovered {
                brushes.hover
            } else {
                brushes.background
            },
        );
        if item.itemData == 0 {
            let middle = (rect.top + rect.bottom) / 2;
            let line = RECT {
                left: rect.left + menu_px(hwnd, 8),
                top: middle,
                right: rect.right - menu_px(hwnd, 8),
                bottom: middle + 1,
            };
            FillRect(item.hDC, &line, brushes.border);
            return;
        }
        let old = SelectObject(item.hDC, HGDIOBJ(MENU_FONT.get().0));
        SetBkMode(item.hDC, TRANSPARENT);
        SetTextColor(
            item.hDC,
            if grayed {
                crate::theme::TEXT_DISABLED
            } else {
                crate::theme::TEXT
            },
        );
        let column = menu_px(hwnd, MENU_CHECK_COLUMN);
        if (item.itemState.0 & ODS_CHECKED.0) != 0 {
            let mut tick: Vec<u16> = "✓".encode_utf16().collect();
            let mut at = RECT {
                right: rect.left + column,
                ..rect
            };
            DrawTextW(
                item.hDC,
                &mut tick,
                &mut at,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let mut label = menu_label(item.itemData);
        let mut at = RECT {
            left: rect.left + column,
            ..rect
        };
        DrawTextW(
            item.hDC,
            &mut label,
            &mut at,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        if item.itemData == LABEL_RUN_JOB {
            // Windows draws a submenu's arrow itself, afterwards and in its
            // own dark colour. Draw one that shows, and fence the item off.
            let mut arrow: Vec<u16> = "›".encode_utf16().collect();
            let mut at = RECT {
                left: rect.right - menu_px(hwnd, 24),
                ..rect
            };
            DrawTextW(
                item.hDC,
                &mut arrow,
                &mut at,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(item.hDC, old);
            ExcludeClipRect(item.hDC, rect.left, rect.top, rect.right, rect.bottom);
            return;
        }
        SelectObject(item.hDC, old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuStringW, MF_BYPOSITION,
    };

    /// The labels a screen reader would read from the menu (no window needed:
    /// a menu is not a window).
    fn labels(menu: HMENU) -> Vec<String> {
        // SAFETY: reading our own menu's items by position into a buffer.
        unsafe {
            (0..GetMenuItemCount(Some(menu)))
                .map(|i| {
                    let mut buf = [0u16; 64];
                    let n = GetMenuStringW(menu, i as u32, Some(&mut buf), MF_BYPOSITION);
                    String::from_utf16_lossy(&buf[..n.max(0) as usize])
                })
                .collect()
        }
    }

    #[test]
    fn a_hand_over_with_no_window_to_take_it_says_so() {
        // A class nothing registers, so a running agent is never asked.
        assert!(!hand_over_to(
            w!("LaunchDeckTestNoSuchWindow-5f1c9e"),
            WM_VAULT_ADD
        ));
    }

    #[test]
    fn a_balloon_gone_within_half_a_second_was_suppressed() {
        let shown = std::time::Instant::now();
        let after = |ms| shown + Duration::from_millis(ms);
        assert!(was_suppressed(Some(shown), after(100)));
        assert!(was_suppressed(Some(shown), after(499)));
        assert!(!was_suppressed(Some(shown), after(500)));
        assert!(!was_suppressed(Some(shown), after(6_500)));
        // A timeout with no show seen first isn't counted.
        assert!(!was_suppressed(None, after(100)));
    }

    #[test]
    fn a_dark_menu_keeps_its_labels() {
        for dark in [false, true] {
            let menu = build_menu(true, VaultMenu::Locked, &[], dark).expect("menu");
            assert_eq!(
                labels(menu),
                [
                    "Open Settings",
                    "Run Job",
                    "Pause All",
                    "Unlock Vault…",
                    "Lock Vault",
                    "",
                    "Exit"
                ],
                "dark: {dark}"
            );
            // SAFETY: our own menu, no longer used.
            let _ = unsafe { DestroyMenu(menu) };
        }
    }

    #[test]
    fn run_job_lists_the_jobs_in_order_or_is_greyed() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetMenuItemID, GetMenuState, GetSubMenu, MF_GRAYED,
        };
        let jobs = [job_label("Mount work"), job_label("Backup & sync")];
        for dark in [false, true] {
            let menu = build_menu(false, VaultMenu::Unlocked, &jobs, dark).expect("menu");
            // SAFETY: reading our own menus.
            unsafe {
                assert_eq!(GetMenuState(menu, 1, MF_BYPOSITION) & MF_GRAYED.0, 0);
                let sub = GetSubMenu(menu, 1);
                assert!(!sub.is_invalid(), "Run Job opens a submenu");
                assert_eq!(
                    labels(sub),
                    ["Mount work", "Backup && sync"],
                    "dark: {dark}"
                );
                assert_eq!(GetMenuItemID(sub, 0) as usize, MENU_JOB_FIRST);
                assert_eq!(GetMenuItemID(sub, 1) as usize, MENU_JOB_FIRST + 1);
                let _ = DestroyMenu(menu);
            }
            let empty = build_menu(false, VaultMenu::Unlocked, &[], dark).expect("menu");
            // SAFETY: reading our own menu.
            unsafe {
                assert_ne!(GetMenuState(empty, 1, MF_BYPOSITION) & MF_GRAYED.0, 0);
                assert!(GetSubMenu(empty, 1).is_invalid());
                let _ = DestroyMenu(empty);
            }
        }
    }

    #[test]
    fn a_long_job_name_is_cut_in_the_middle() {
        assert_eq!(job_label("Backup"), "Backup");
        let long = format!("Sync {} to the NAS", "photos ".repeat(12));
        let label = job_label(&long);
        assert_eq!(label.chars().count(), JOB_LABEL_MAX);
        assert!(
            label.starts_with("Sync photos") && label.ends_with("to the NAS"),
            "{label}"
        );
        assert!(label.contains('…'));
        // Not cut inside a character.
        assert_eq!(job_label(&"é".repeat(60)).chars().count(), JOB_LABEL_MAX);
    }

    #[test]
    fn a_chosen_item_is_its_jobs_id() {
        let jobs = [
            ("j-1".to_string(), "Mount work".to_string()),
            ("j-2".to_string(), "Backup".to_string()),
        ];
        assert_eq!(
            chosen_job(&jobs, MENU_JOB_FIRST + 1).as_deref(),
            Some("j-2")
        );
        assert_eq!(chosen_job(&jobs, MENU_JOB_FIRST + 2), None);
        assert_eq!(chosen_job(&jobs, MENU_EXIT), None);
    }

    #[test]
    fn safe_mode_puts_its_line_and_leave_safe_mode_at_the_top() {
        use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemID, GetMenuState, MF_GRAYED};
        for dark in [false, true] {
            let menu = build_menu(false, VaultMenu::Unlocked, &[], dark).expect("menu");
            add_safe_mode_items(menu, dark);
            let all = labels(menu);
            assert_eq!(
                all[..4],
                [
                    "Safe Mode: Only Manual Runs",
                    "Leave Safe Mode",
                    "",
                    "Open Settings"
                ],
                "dark: {dark}"
            );
            assert_eq!(all.last().map(String::as_str), Some("Exit"));
            // SAFETY: reading our own menu.
            unsafe {
                // Its own line says so and can't be chosen; Leave can.
                assert_ne!(GetMenuState(menu, 0, MF_BYPOSITION) & MF_GRAYED.0, 0);
                assert_eq!(GetMenuState(menu, 1, MF_BYPOSITION) & MF_GRAYED.0, 0);
                assert_eq!(GetMenuItemID(menu, 1) as usize, MENU_LEAVE_SAFE_MODE);
                let _ = DestroyMenu(menu);
            }
        }
    }

    #[test]
    fn the_error_badge_sits_in_the_upper_right_beside_safe_modes() {
        for size in [16usize, 20, 24, 32] {
            let mut pixels = vec![0xFF_00_40_C0u32; size * size];
            draw_error_badge(&mut pixels, size, size);
            let at = |x: usize, y: usize| pixels[y * size + x];
            assert_eq!(at(0, 0), 0xFF_00_40_C0, "{size}: the top left is the icon");
            assert_eq!(
                at(size - 1, size - 1),
                0xFF_00_40_C0,
                "{size}: the bottom right is left for safe mode"
            );
            let r = size as f32 * 0.3;
            let middle = (
                (size as f32 - r - 0.5).round() as usize,
                (r - 0.5).round() as usize,
            );
            assert_eq!(at(middle.0, middle.1), 0xFF_FF_FF_FF, "{size}: the cross");
            let red = pixels.iter().filter(|&&p| p == 0xFF_D0_20_20).count();
            assert!(red >= size, "{size}: {red} red pixels");
            // Both badges at once don't overlap.
            let mut both = vec![0xFF_00_40_C0u32; size * size];
            draw_badge(&mut both, size, size);
            draw_error_badge(&mut both, size, size);
            assert!(both.contains(&0xFF_F0_A0_00) && both.contains(&0xFF_D0_20_20));
        }
    }

    #[test]
    fn the_badge_sits_in_the_lower_right_and_leaves_the_rest() {
        for size in [16usize, 20, 24, 32] {
            // A plain opaque blue icon.
            let mut pixels = vec![0xFF_00_40_C0u32; size * size];
            draw_badge(&mut pixels, size, size);
            let at = |x: usize, y: usize| pixels[y * size + x];
            assert_eq!(at(0, 0), 0xFF_00_40_C0, "{size}: the top left is the icon");
            assert_eq!(
                at(size - 1, 0),
                0xFF_00_40_C0,
                "{size}: so is the top right"
            );
            // The pixel nearest the middle of the mark's bar.
            let r = size as f32 * 0.3;
            let middle = size as f32 - r;
            let x = (middle - 0.5).round() as usize;
            let y = (middle - r * 0.3 - 0.5).round() as usize;
            assert_eq!(at(x, y), 0xFF_20_20_20, "{size}: the mark");
            let amber = (0..size * size)
                .filter(|&i| pixels[i] == 0xFF_F0_A0_00)
                .count();
            assert!(amber >= size, "{size}: {amber} amber pixels");
            assert!(pixels.iter().all(|p| p >> 24 == 0xFF), "{size}: opaque");
        }
        // An icon drawn with no alpha at all is made opaque where it drew.
        let mut pixels = vec![0u32; 256];
        pixels[0] = 0x00_10_20_30;
        draw_badge(&mut pixels, 16, 16);
        assert_eq!(pixels[0], 0xFF_10_20_30);
        assert_eq!(pixels[1], 0, "untouched transparency stays");
    }
}
