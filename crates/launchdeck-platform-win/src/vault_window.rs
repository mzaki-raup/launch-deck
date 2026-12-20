//! The vault's small windows on the agent's UI thread (DESIGN §6.2, Q17,
//! Q20–Q24): unlock, create, show the recovery key once, and add an entry
//! (`--vault-add`, FEAT-0033).
//!
//! Plain Win32 controls, laid out in DIPs and scaled by the window's DPI
//! (the process is per-monitor aware, ADR-027). The window never blocks: it
//! queues what the user did and wakes the tray's window, and the agent answers
//! with [`set_status`] or [`start_wait`] while its worker derives the key.
//!
//! Events never travel in a message's `lparam`: any process can post to the
//! tray's window, so a pointer there could come from anyone. They wait in a
//! queue on the UI thread instead, and the message only says "look".
//!
//! A window's `State` is touched only inside [`with_state`], whose closures
//! make no Win32 calls, because most calls send messages back to the window
//! and a second `&mut State` would alias the first.
//!
//! Passwords are read from the edit control into zeroizing buffers and the
//! control is cleared at once. The edit control's own buffer is freed by
//! Windows without being wiped; that residue is accepted, as the TOML parser's
//! is (docs/specs/vault.md §4.4).

use std::cell::RefCell;
use std::collections::VecDeque;

use secrecy::SecretString;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawFocusRect,
    DrawTextW, FillRect, FrameRect, GetMonitorInfoW, HDC, HFONT, HGDIOBJ, InflateRect,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, RDW_ALLCHILDREN, RDW_ERASE,
    RDW_FRAME, RDW_INVALIDATE, RedrawWindow, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, ODT_BUTTON, SetWindowTheme,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BM_SETSTYLE, BN_CLICKED, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON,
    BS_OWNERDRAW, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CREATESTRUCTW, CreateWindowExW, DC_HASDEFID, DM_GETDEFID, DefWindowProcW,
    DestroyWindow, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_NUMBER, ES_PASSWORD,
    ES_READONLY, ES_WANTRETURN, GWL_EXSTYLE, GWLP_USERDATA, GetClientRect, GetDlgCtrlID,
    GetDlgItem, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HMENU,
    KillTimer, NONCLIENTMETRICSW, PostMessageW, RegisterClassW, SPI_GETNONCLIENTMETRICS, SW_HIDE,
    SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND,
    WM_GETFONT, WM_NCCREATE, WM_SETFONT, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{HSTRING, PCWSTR, w};
use zeroize::Zeroizing;

use crate::tray::{Ui, WM_VAULT_WINDOW};

const CLASS: PCWSTR = w!("LaunchDeckVaultWindow");
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_PASSWORD: i32 = 10;
const ID_CONFIRM: i32 = 11;
const ID_REMEMBER: i32 = 12;
const ID_RECOVERY: i32 = 13;
const ID_WRITTEN: i32 = 14;
const ID_TYPE: i32 = 20;
const ID_ENTRY_ID: i32 = 21;
const ID_VOLUME: i32 = 22;
const ID_VOLUME_BROWSE: i32 = 23;
const ID_KEYFILE: i32 = 24;
const ID_KEYFILE_BROWSE: i32 = 25;
const ID_PIM: i32 = 26;
const ID_HASH: i32 = 27;
const ID_VALUE: i32 = 28;
const ID_NOTES: i32 = 29;
const TIMER_WAIT: usize = 1;

/// The add window's hash choices: the label, and the value given to
/// VeraCrypt's `/hash`. "Any" leaves the field out, and VeraCrypt tries each.
/// VeraCrypt 1.25.9's command line takes these; RIPEMD-160 is left out
/// because 1.26 dropped it (docs/specs/vault.md §4.4).
pub const HASHES: [(&str, Option<&str>); 5] = [
    ("Any (VeraCrypt Tries Each)", None),
    ("SHA-512", Some("sha512")),
    ("SHA-256", Some("sha256")),
    ("Whirlpool", Some("whirlpool")),
    ("Streebog", Some("streebog")),
];

thread_local! {
    /// The vault windows open on this (the UI) thread, for [`is_vault_window`].
    static OPEN: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    /// What the user did, waiting for the tray's window to hand it on.
    static EVENTS: RefCell<VecDeque<VaultWindowEvent>> = const { RefCell::new(VecDeque::new()) };
}

/// Whether `hwnd` is an open vault window, so the message loop hands it to
/// `IsDialogMessageW` (Tab, Enter and Esc).
pub fn is_vault_window(hwnd: HWND) -> bool {
    OPEN.with_borrow(|open| open.contains(&(hwnd.0 as isize)))
}

/// The queued events, oldest first (the tray's `WM_VAULT_WINDOW`).
pub(crate) fn take_events() -> VecDeque<VaultWindowEvent> {
    EVENTS.with_borrow_mut(std::mem::take)
}

/// What the window asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultWindowKind {
    /// The master password. `remember` is the "Remember on This PC" box,
    /// ticked or not; `None` leaves the box out (an `ask_*` unlock mode).
    Unlock { remember: Option<bool> },
    /// A new master password, typed twice.
    Create { remember: Option<bool> },
}

/// What the user did in a vault window. No `Debug`: it holds passwords.
pub enum VaultWindowEvent {
    Submitted {
        password: SecretString,
        /// The second copy, when creating.
        confirm: Option<SecretString>,
        remember: bool,
        recovery_key: bool,
    },
    Cancelled,
    /// The recovery key window closed after "I Have Written It Down".
    RecoveryKeyDone,
    /// Save in the add window, with what was typed. The window stays open
    /// until the agent closes it.
    AddEntry(NewEntry),
    /// The add window was closed without saving.
    AddCancelled,
}

/// What the add window's fields held. No `Debug`: it holds secrets. Checked
/// by the agent, which reads the keyfile and saves.
pub struct NewEntry {
    pub id: String,
    pub notes: SecretString,
    pub kind: NewEntryKind,
}

pub enum NewEntryKind {
    Container {
        volume: String,
        password: SecretString,
        /// "Type It Again".
        confirm: SecretString,
        /// The keyfile's path, read by the agent; empty for none.
        keyfile: String,
        /// As typed; empty for none.
        pim: String,
        hash: Option<&'static str>,
    },
    GenericSecret {
        value: SecretString,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unlock,
    Create,
    Recovery,
    Add,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// A password field.
    Edit,
    Check,
    /// A button on the bottom row.
    Button,
    Key,
    /// A plain text field.
    Field,
    /// A multi-line text field.
    Notes,
    Combo,
    /// A button beside the field before it.
    Browse,
}

/// Which entry type an add window's control belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    All,
    Container,
    Generic,
}

#[derive(Clone, Copy)]
struct Control {
    hwnd: HWND,
    kind: Kind,
    /// Height in DIPs.
    height: i32,
    group: Group,
}

struct State {
    mode: Mode,
    tray: HWND,
    controls: Vec<Control>,
    status: HWND,
    font: HFONT,
    mono: HFONT,
    wait_left: u32,
    wait_text: String,
    /// The add window shows a container's fields, not a generic secret's.
    container: bool,
}

/// An open vault window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultWindow(HWND);

/// Opens a window asking for the master password, or a new one. What the
/// user does reaches the agent as `UiEvent::VaultWindow`.
pub fn open(ui: &Ui, kind: VaultWindowKind) -> windows::core::Result<VaultWindow> {
    let (mode, title, remember) = match kind {
        VaultWindowKind::Unlock { remember } => {
            (Mode::Unlock, w!("Unlock the Vault — Launch Deck"), remember)
        }
        VaultWindowKind::Create { remember } => {
            (Mode::Create, w!("Create the Vault — Launch Deck"), remember)
        }
    };
    let hwnd = create(ui.hwnd(), mode, title, remember.is_some())?;
    set_check(hwnd, ID_REMEMBER, remember.unwrap_or(false));
    set_check(hwnd, ID_RECOVERY, true);
    Ok(VaultWindow(hwnd))
}

/// Shows a new recovery key once (Q17). It closes only after the user ticks
/// "I Have Written It Down"; nothing is put on the clipboard.
pub fn show_recovery_key(ui: &Ui, key: &str) -> windows::core::Result<VaultWindow> {
    let hwnd = create(
        ui.hwnd(),
        Mode::Recovery,
        w!("Recovery Key — Launch Deck"),
        false,
    )?;
    if let Some(field) = control(hwnd, ID_PASSWORD) {
        let text = recovery_key_text(key);
        // SAFETY: a NUL-terminated buffer that outlives the call; the control
        // keeps its own copy (the accepted residue).
        let _ = unsafe { SetWindowTextW(field, PCWSTR(text.as_ptr())) };
    }
    Ok(VaultWindow(hwnd))
}

/// The key on two lines, split after the middle group's dash, as one
/// NUL-terminated zeroizing buffer: no plain copy of the key is made.
fn recovery_key_text(key: &str) -> Zeroizing<Vec<u16>> {
    let groups = key.split('-').count();
    let break_after = groups.div_ceil(2);
    let mut text = Zeroizing::new(Vec::with_capacity(key.len() + 3));
    let mut dashes = 0;
    for unit in key.encode_utf16() {
        text.push(unit);
        if unit == u16::from(b'-') {
            dashes += 1;
            if dashes == break_after {
                text.extend_from_slice(&[u16::from(b'\r'), u16::from(b'\n')]);
            }
        }
    }
    text.push(0);
    text
}

/// Opens the add-entry window (`--vault-add`, FEAT-0033). What the user does
/// reaches the agent as `UiEvent::VaultWindow`.
pub fn open_add_entry(ui: &Ui) -> windows::core::Result<VaultWindow> {
    let hwnd = create(
        ui.hwnd(),
        Mode::Add,
        w!("Add a Vault Entry — Launch Deck"),
        false,
    )?;
    fill_combo(hwnd, ID_TYPE, &["Container", "Generic Secret"]);
    let hashes: Vec<&str> = HASHES.iter().map(|(label, _)| *label).collect();
    fill_combo(hwnd, ID_HASH, &hashes);
    Ok(VaultWindow(hwnd))
}

/// Brings an open vault window to the front.
pub fn bring_forward(window: VaultWindow) {
    // SAFETY: our own window.
    let _ = unsafe { SetForegroundWindow(window.0) };
}

/// Clears the add window's password fields, after they didn't match.
pub fn clear_passwords(window: VaultWindow) {
    for id in [ID_PASSWORD, ID_CONFIRM] {
        if let Some(c) = control(window.0, id) {
            // SAFETY: clearing our own edit control.
            let _ = unsafe { SetWindowTextW(c, w!("")) };
        }
    }
    focus(window.0, ID_PASSWORD);
}

/// Shows a line under the fields; `busy` disables the main button while the
/// agent works. Ends any wrong-password wait.
pub fn set_status(window: VaultWindow, text: &str, busy: bool) {
    let hwnd = window.0;
    let Some((status, mode)) = with_state(hwnd, |s| {
        s.wait_left = 0;
        (s.status, s.mode)
    }) else {
        return;
    };
    // SAFETY: our own window's timer and controls.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_WAIT);
        let _ = SetWindowTextW(status, &HSTRING::from(text));
    }
    enable(hwnd, ID_OK, !busy);
    if !busy && mode != Mode::Add {
        focus(hwnd, ID_PASSWORD);
    }
}

/// Disables the main button for `seconds`, counting down under the fields
/// (the wrong-password wait, Q16).
pub fn start_wait(window: VaultWindow, text: &str, seconds: u32) {
    let hwnd = window.0;
    let Some(status) = with_state(hwnd, |s| {
        s.wait_left = seconds;
        s.wait_text = text.to_string();
        s.status
    }) else {
        return;
    };
    enable(hwnd, ID_OK, false);
    show_wait(status, text, seconds);
    // SAFETY: a one-second timer on our own window, killed when it ends.
    unsafe { SetTimer(Some(hwnd), TIMER_WAIT, 1000, None) };
}

pub fn close(window: VaultWindow) {
    // SAFETY: destroying our own window; WM_DESTROY frees its state.
    let _ = unsafe { DestroyWindow(window.0) };
}

// ---- Building the window ----

fn create(
    tray: HWND,
    mode: Mode,
    title: PCWSTR,
    offer_remember: bool,
) -> windows::core::Result<HWND> {
    // SAFETY: GetModuleHandleW(None) is this exe.
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: CLASS,
        hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH((15 + 1) as *mut _), // COLOR_BTNFACE + 1
        ..Default::default()
    };
    // SAFETY: a fully initialised class; registering twice fails harmlessly.
    unsafe { RegisterClassW(&class) };
    let state = Box::new(State {
        mode,
        tray,
        controls: Vec::new(),
        status: HWND::default(),
        font: HFONT::default(),
        mono: HFONT::default(),
        wait_left: 0,
        wait_text: String::new(),
        container: true,
    });
    let ptr = Box::into_raw(state);
    // SAFETY: a top-level window of our class; the state pointer is stored in
    // WM_NCCREATE and reclaimed in WM_DESTROY.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            CLASS,
            title,
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(instance.into()),
            Some(ptr.cast()),
        )
    };
    let hwnd = match hwnd {
        Ok(h) => h,
        Err(e) => {
            // SAFETY: no window holds the pointer: a failed create either never
            // stored it or never reached WM_DESTROY, which is the only place
            // that frees it.
            drop(unsafe { Box::from_raw(ptr) });
            return Err(e);
        }
    };
    OPEN.with_borrow_mut(|open| open.push(hwnd.0 as isize));
    build_controls(hwnd, mode, offer_remember);
    apply_theme(hwnd);
    layout(hwnd, None);
    // SAFETY: showing and focusing our own new window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    focus(
        hwnd,
        match mode {
            Mode::Recovery => ID_WRITTEN,
            Mode::Add => ID_ENTRY_ID,
            Mode::Unlock | Mode::Create => ID_PASSWORD,
        },
    );
    Ok(hwnd)
}

fn build_controls(hwnd: HWND, mode: Mode, offer_remember: bool) {
    let intro = match mode {
        Mode::Unlock => "Type the master password to unlock the vault.",
        Mode::Create => {
            "Choose a master password for the vault that keeps your container passwords. If you forget it, only a recovery key can open the vault again."
        }
        Mode::Recovery => {
            "This recovery key opens the vault if you forget the master password. Print it or write it down and keep it somewhere safe: it won't be shown again."
        }
        Mode::Add => {
            "Add a container's password or keyfile, or a secret for scripts. A job names the entry by its id."
        }
    };
    let intro_height = match mode {
        Mode::Unlock => 20,
        Mode::Add => 36,
        Mode::Create | Mode::Recovery => 52,
    };
    add(hwnd, Kind::Text, 0, intro, intro_height);
    match mode {
        Mode::Unlock | Mode::Create => {
            add(hwnd, Kind::Text, 0, "Master Password", 18);
            add(hwnd, Kind::Edit, ID_PASSWORD, "", 24);
            if mode == Mode::Create {
                add(hwnd, Kind::Text, 0, "Type It Again", 18);
                add(hwnd, Kind::Edit, ID_CONFIRM, "", 24);
            }
            if offer_remember {
                add(hwnd, Kind::Check, ID_REMEMBER, "Remember on This PC", 22);
            }
            if mode == Mode::Create {
                add(hwnd, Kind::Check, ID_RECOVERY, "Make a Recovery Key", 22);
            }
        }
        Mode::Recovery => {
            add(hwnd, Kind::Key, ID_PASSWORD, "", 52);
            add(hwnd, Kind::Check, ID_WRITTEN, "I Have Written It Down", 22);
        }
        Mode::Add => build_add_controls(hwnd),
    }
    // The add window's messages can name a path: room for three lines.
    let status_height = if mode == Mode::Add { 52 } else { 34 };
    let status = add(hwnd, Kind::Text, 0, "", status_height);
    with_state(hwnd, |s| s.status = status);
    let ok = match mode {
        Mode::Unlock => "Unlock",
        Mode::Create => "Create",
        Mode::Recovery => "Done",
        Mode::Add => "Save",
    };
    add(hwnd, Kind::Button, ID_OK, ok, 26);
    if mode != Mode::Recovery {
        add(hwnd, Kind::Button, ID_CANCEL, "Cancel", 26);
    } else {
        enable(hwnd, ID_OK, false);
    }
}

fn build_add_controls(hwnd: HWND) {
    use Group::{Container, Generic};
    add(hwnd, Kind::Text, 0, "Entry Type", 18);
    add(hwnd, Kind::Combo, ID_TYPE, "", 24);
    add(hwnd, Kind::Text, 0, "Id", 18);
    add(hwnd, Kind::Field, ID_ENTRY_ID, "", 24);
    add_in(hwnd, Kind::Text, 0, "Volume", 18, Container);
    add_in(hwnd, Kind::Field, ID_VOLUME, "", 24, Container);
    add_in(
        hwnd,
        Kind::Browse,
        ID_VOLUME_BROWSE,
        "Browse…",
        24,
        Container,
    );
    add_in(hwnd, Kind::Text, 0, "Password", 18, Container);
    add_in(hwnd, Kind::Edit, ID_PASSWORD, "", 24, Container);
    add_in(hwnd, Kind::Text, 0, "Type It Again", 18, Container);
    add_in(hwnd, Kind::Edit, ID_CONFIRM, "", 24, Container);
    add_in(hwnd, Kind::Text, 0, "Keyfile", 18, Container);
    add_in(hwnd, Kind::Field, ID_KEYFILE, "", 24, Container);
    add_in(
        hwnd,
        Kind::Browse,
        ID_KEYFILE_BROWSE,
        "Browse…",
        24,
        Container,
    );
    add_in(hwnd, Kind::Text, 0, "PIM", 18, Container);
    add_in(hwnd, Kind::Field, ID_PIM, "", 24, Container);
    add_in(hwnd, Kind::Text, 0, "Hash", 18, Container);
    add_in(hwnd, Kind::Combo, ID_HASH, "", 24, Container);
    add_in(hwnd, Kind::Text, 0, "Value", 18, Generic);
    add_in(hwnd, Kind::Edit, ID_VALUE, "", 24, Generic);
    add(hwnd, Kind::Text, 0, "Notes", 18);
    add(hwnd, Kind::Notes, ID_NOTES, "", 52);
}

fn fill_combo(hwnd: HWND, id: i32, items: &[&str]) {
    let Some(combo) = control(hwnd, id) else {
        return;
    };
    for item in items {
        let text = HSTRING::from(*item);
        // SAFETY: adding a NUL-terminated string to our own combo box, which
        // copies it.
        unsafe {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            )
        };
    }
    // SAFETY: selecting the first item of our own combo box.
    unsafe { SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None) };
}

fn selected(hwnd: HWND, id: i32) -> usize {
    control(hwnd, id).map_or(0, |c| {
        // SAFETY: asking our own combo box for its selection.
        let i = unsafe { SendMessageW(c, CB_GETCURSEL, None, None) }.0;
        usize::try_from(i).unwrap_or(0)
    })
}

fn add(hwnd: HWND, kind: Kind, id: i32, text: &str, height: i32) -> HWND {
    add_in(hwnd, kind, id, text, height, Group::All)
}

fn add_in(hwnd: HWND, kind: Kind, id: i32, text: &str, height: i32, group: Group) -> HWND {
    let (class, style, ex) = match kind {
        Kind::Text => (w!("STATIC"), WINDOW_STYLE(0), WINDOW_EX_STYLE(0)),
        Kind::Edit => (
            w!("EDIT"),
            WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_PASSWORD | ES_AUTOHSCROLL) as u32),
            WS_EX_CLIENTEDGE,
        ),
        Kind::Key => (
            w!("EDIT"),
            WS_TABSTOP | WINDOW_STYLE((ES_MULTILINE | ES_READONLY) as u32),
            WS_EX_CLIENTEDGE,
        ),
        Kind::Field => {
            let number = if id == ID_PIM { ES_NUMBER } else { 0 };
            (
                w!("EDIT"),
                WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_AUTOHSCROLL | number) as u32),
                WS_EX_CLIENTEDGE,
            )
        }
        Kind::Notes => (
            w!("EDIT"),
            WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
            WS_EX_CLIENTEDGE,
        ),
        Kind::Combo => (
            w!("COMBOBOX"),
            WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            WINDOW_EX_STYLE(0),
        ),
        Kind::Browse => (
            w!("BUTTON"),
            WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            WINDOW_EX_STYLE(0),
        ),
        Kind::Check => (
            w!("BUTTON"),
            WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            WINDOW_EX_STYLE(0),
        ),
        Kind::Button => {
            let b = if id == ID_OK {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            };
            (
                w!("BUTTON"),
                WS_TABSTOP | WINDOW_STYLE(b as u32),
                WINDOW_EX_STYLE(0),
            )
        }
    };
    // SAFETY: a child control of our window; its id is passed as the menu
    // handle, as Win32 child windows expect.
    let child = unsafe {
        CreateWindowExW(
            ex,
            class,
            &HSTRING::from(text),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            10,
            10,
            Some(hwnd),
            Some(HMENU(id as isize as *mut _)),
            None,
            None,
        )
    }
    .unwrap_or_default();
    with_state(hwnd, |s| {
        s.controls.push(Control {
            hwnd: child,
            kind,
            height,
            group,
        })
    });
    child
}

/// Places every control for the window's DPI and sizes the window to fit.
/// `suggested` is WM_DPICHANGED's rectangle.
fn layout(hwnd: HWND, suggested: Option<RECT>) {
    // SAFETY: our own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let fonts = new_fonts(dpi);
    let Some((controls, old)) = with_state(hwnd, |s| {
        let old = match fonts {
            Some((font, mono)) => [
                std::mem::replace(&mut s.font, font),
                std::mem::replace(&mut s.mono, mono),
            ],
            None => [HFONT::default(); 2],
        };
        (
            (s.controls.clone(), s.font, s.mono, s.mode, s.container),
            old,
        )
    }) else {
        return;
    };
    let (controls, font, mono, mode, container) = controls;
    let px = |dip: i32| dip * dpi as i32 / 96;

    let width: i32 = if mode == Mode::Add { 440 } else { 380 };
    const MARGIN: i32 = 14;
    const BUTTON: i32 = 88;
    const BROWSE: i32 = 88;
    let shows = |c: &Control| match c.group {
        Group::All => true,
        Group::Container => container,
        Group::Generic => !container,
    };
    for c in &controls {
        // SAFETY: showing or hiding our own child control.
        let _ = unsafe { ShowWindow(c.hwnd, if shows(c) { SW_SHOW } else { SW_HIDE }) };
    }
    let shown: Vec<Control> = controls
        .iter()
        .filter(|c| c.kind != Kind::Button && shows(c))
        .copied()
        .collect();
    let mut y = MARGIN;
    let mut i = 0;
    while i < shown.len() {
        let c = shown[i];
        let gap = if matches!(c.kind, Kind::Text | Kind::Check) {
            2
        } else {
            8
        };
        // A Browse button shares its field's row and middle line.
        let beside = shown.get(i + 1).filter(|n| n.kind == Kind::Browse);
        let full = width - 2 * MARGIN;
        let w = if beside.is_some() {
            full - BROWSE - 8
        } else {
            full
        };
        // A drop-down list's height includes its open list.
        let h = if c.kind == Kind::Combo { 200 } else { c.height };
        place(c.hwnd, px(MARGIN), px(y), px(w), px(h));
        if let Some(b) = beside {
            place(b.hwnd, px(MARGIN + w + 8), px(y), px(BROWSE), px(c.height));
            i += 1;
        }
        y += c.height + gap;
        i += 1;
    }
    y += 4;
    let mut x = width - MARGIN - BUTTON;
    for c in controls.iter().rev().filter(|c| c.kind == Kind::Button) {
        place(c.hwnd, px(x), px(y), px(BUTTON), px(26));
        x -= BUTTON + 8;
    }
    let height = y + 26 + MARGIN;

    for c in &controls {
        let f = if c.kind == Kind::Key { mono } else { font };
        // SAFETY: giving our own control our own font, and redrawing it.
        unsafe {
            SendMessageW(
                c.hwnd,
                WM_SETFONT,
                Some(WPARAM(f.0 as usize)),
                Some(LPARAM(1)),
            )
        };
    }
    // The controls use the new fonts now, so the old ones can go.
    delete_fonts(old);

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: px(width),
        bottom: px(height),
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    // SAFETY: computing our own frame size for this DPI.
    let _ = unsafe { AdjustWindowRectExForDpi(&mut rect, style, false, WS_EX_DLGMODALFRAME, dpi) };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (x, y) = match suggested {
        Some(r) => (r.left, r.top),
        None => centred(hwnd, w, h),
    };
    // SAFETY: moving and sizing our own window.
    let _ = unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
}

fn centred(hwnd: HWND, w: i32, h: i32) -> (i32, i32) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the monitor our window is on (the primary one at first).
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    let work = info.rcWork;
    (
        work.left + (work.right - work.left - w) / 2,
        work.top + (work.bottom - work.top - h) / 2,
    )
}

fn place(control: HWND, x: i32, y: i32, w: i32, h: i32) {
    // SAFETY: moving our own child control.
    let _ = unsafe { SetWindowPos(control, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// Windows' message font for this DPI, and a monospaced one for the key.
fn new_fonts(dpi: u32) -> Option<(HFONT, HFONT)> {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct is sized as the call expects.
    unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()),
            0,
            dpi,
        )
    }
    .ok()?;
    let mut mono = metrics.lfMessageFont;
    mono.lfHeight = mono.lfHeight * 6 / 5;
    let face: Vec<u16> = "Consolas".encode_utf16().chain([0]).collect();
    mono.lfFaceName = [0; 32];
    mono.lfFaceName[..face.len()].copy_from_slice(&face);
    // SAFETY: fonts from complete LOGFONTW structs, owned by the window state.
    unsafe {
        Some((
            CreateFontIndirectW(&metrics.lfMessageFont),
            CreateFontIndirectW(&mono),
        ))
    }
}

fn delete_fonts(fonts: [HFONT; 2]) {
    for f in fonts {
        if !f.is_invalid() {
            // SAFETY: a font this window created and no control uses any more.
            let _ = unsafe { DeleteObject(HGDIOBJ(f.0)) };
        }
    }
}

// ---- Theme (ADR-032) ----

/// Re-themes every open vault window, after Windows' mode changed.
pub(crate) fn retheme_all() {
    let open = OPEN.with_borrow(Clone::clone);
    for raw in open {
        apply_theme(HWND(raw as *mut _));
    }
}

/// Dark: a dark title bar, owner-drawn buttons and flat fields; otherwise
/// Windows' own look. The colours come from `WM_CTLCOLOR*`.
fn apply_theme(hwnd: HWND) {
    let dark = crate::theme::is_dark();
    crate::theme::set_title_bar(hwnd, dark);
    let Some(controls) = with_state(hwnd, |s| s.controls.clone()) else {
        return;
    };
    for c in controls {
        // SAFETY: changing the styles of our own child controls; the frame
        // change makes Windows redraw the edge.
        unsafe {
            match c.kind {
                Kind::Button | Kind::Browse => {
                    let button = if dark {
                        BS_OWNERDRAW
                    } else if GetDlgCtrlID(c.hwnd) == ID_OK {
                        BS_DEFPUSHBUTTON
                    } else {
                        BS_PUSHBUTTON
                    };
                    // The documented way to change a button's type.
                    SendMessageW(
                        c.hwnd,
                        BM_SETSTYLE,
                        Some(WPARAM(button as usize)),
                        Some(LPARAM(1)),
                    );
                }
                Kind::Combo => {
                    let theme = if dark {
                        w!("DarkMode_CFD")
                    } else {
                        PCWSTR::null()
                    };
                    let _ = SetWindowTheme(c.hwnd, theme, PCWSTR::null());
                }
                Kind::Edit | Kind::Key | Kind::Field | Kind::Notes => {
                    let edge = WS_EX_CLIENTEDGE.0 as isize;
                    let ex = GetWindowLongPtrW(c.hwnd, GWL_EXSTYLE);
                    let ex = if dark { ex & !edge } else { ex | edge };
                    SetWindowLongPtrW(c.hwnd, GWL_EXSTYLE, ex);
                    let _ = SetWindowPos(
                        c.hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Kind::Text | Kind::Check => {}
            }
        }
    }
    // SAFETY: repainting our own window and its children.
    let _ = unsafe {
        RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
        )
    };
}

/// A control's colours while dark (`WM_CTLCOLOR*`): fields on the raised
/// surface, everything else on the background.
fn control_colours(msg: u32, dc: HDC, control: HWND) -> LRESULT {
    let brushes = crate::theme::brushes();
    // SAFETY: GetDlgCtrlID on a child handle Windows passed us.
    let raised = msg == WM_CTLCOLOREDIT
        || msg == WM_CTLCOLORLISTBOX
        || unsafe { GetDlgCtrlID(control) } == ID_PASSWORD;
    let (colour, brush) = if raised {
        (crate::theme::SURFACE, brushes.surface)
    } else {
        (crate::theme::BACKGROUND, brushes.background)
    };
    // SAFETY: the DC Windows passed for this control's paint.
    unsafe {
        SetTextColor(dc, crate::theme::TEXT);
        SetBkColor(dc, colour);
    }
    LRESULT(brush.0 as isize)
}

/// Draws a button while dark. The main button gets the accent border.
fn draw_button(item: &DRAWITEMSTRUCT) {
    let brushes = crate::theme::brushes();
    let disabled = (item.itemState.0 & ODS_DISABLED.0) != 0;
    let pressed = (item.itemState.0 & ODS_SELECTED.0) != 0;
    let mut rect = item.rcItem;
    let mut label = [0u16; 64];
    // SAFETY: drawing into the DC Windows passed for our own button, with its
    // own font; the old font is put back.
    unsafe {
        FillRect(
            item.hDC,
            &rect,
            if pressed {
                brushes.hover
            } else {
                brushes.surface
            },
        );
        let main = item.CtlID == ID_OK as u32 && !disabled;
        FrameRect(
            item.hDC,
            &rect,
            if main { brushes.accent } else { brushes.border },
        );
        let len = GetWindowTextW(item.hwndItem, &mut label).max(0) as usize;
        let font = SendMessageW(item.hwndItem, WM_GETFONT, None, None);
        let old = SelectObject(item.hDC, HGDIOBJ(font.0 as *mut _));
        SetBkMode(item.hDC, TRANSPARENT);
        SetTextColor(
            item.hDC,
            if disabled {
                crate::theme::TEXT_DISABLED
            } else {
                crate::theme::TEXT
            },
        );
        DrawTextW(
            item.hDC,
            &mut label[..len],
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(item.hDC, old);
        if (item.itemState.0 & ODS_FOCUS.0) != 0 {
            let mut focus = item.rcItem;
            let _ = InflateRect(&mut focus, -3, -3);
            let _ = DrawFocusRect(item.hDC, &focus);
        }
    }
}

// ---- Controls ----

/// Runs `f` on the window's state. `f` must make no Win32 call: most of them
/// send messages back to this window, whose handler would then borrow the
/// state a second time.
fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    // SAFETY: GWLP_USERDATA holds our State pointer from WM_NCCREATE until
    // WM_DESTROY clears it; only this thread uses it, and `f` can't re-enter
    // the window, so this is the only reference while it runs.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
    // SAFETY: as above.
    (!ptr.is_null()).then(|| f(unsafe { &mut *ptr }))
}

fn control(hwnd: HWND, id: i32) -> Option<HWND> {
    // SAFETY: looking up our own child by id.
    unsafe { GetDlgItem(Some(hwnd), id) }.ok()
}

fn enable(hwnd: HWND, id: i32, on: bool) {
    if let Some(c) = control(hwnd, id) {
        // SAFETY: our own control.
        let _ = unsafe { EnableWindow(c, on) };
    }
}

fn focus(hwnd: HWND, id: i32) {
    if let Some(c) = control(hwnd, id) {
        // SAFETY: our own control, on our thread.
        let _ = unsafe { SetFocus(Some(c)) };
    }
}

fn checked(hwnd: HWND, id: i32) -> bool {
    control(hwnd, id).is_some_and(|c| {
        // SAFETY: asking our own checkbox its state.
        unsafe { SendMessageW(c, BM_GETCHECK, None, None) }.0 == 1
    })
}

fn set_check(hwnd: HWND, id: i32, on: bool) {
    if let Some(c) = control(hwnd, id) {
        // SAFETY: setting our own checkbox.
        unsafe { SendMessageW(c, BM_SETCHECK, Some(WPARAM(usize::from(on))), None) };
    }
}

/// Reads a password field into a secret and clears the field.
fn take_secret(hwnd: HWND, id: i32) -> SecretString {
    read_secret(hwnd, id, true)
}

/// Reads a field into a secret, clearing the field if `clear`.
fn read_secret(hwnd: HWND, id: i32, clear: bool) -> SecretString {
    let Some(field) = control(hwnd, id) else {
        return SecretString::from(String::new());
    };
    // SAFETY: reading our own edit control into a buffer one longer than its
    // text, then clearing it if asked.
    let units = unsafe {
        let len = GetWindowTextLengthW(field).max(0) as usize;
        let mut buf = Zeroizing::new(vec![0u16; len + 1]);
        let got = GetWindowTextW(field, &mut buf).max(0) as usize;
        if clear {
            let _ = SetWindowTextW(field, w!(""));
        }
        buf.truncate(got);
        buf
    };
    // Sized exactly, so turning it into a boxed str doesn't reallocate and
    // leave a copy behind.
    let chars: usize = char::decode_utf16(units.iter().copied())
        .map(|c| c.map_or(3, char::len_utf8))
        .sum();
    let mut text = String::with_capacity(chars);
    for c in char::decode_utf16(units.iter().copied()) {
        text.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    SecretString::from(text)
}

/// A plain field's text, trimmed.
fn text_of(hwnd: HWND, id: i32) -> String {
    let Some(field) = control(hwnd, id) else {
        return String::new();
    };
    // SAFETY: reading our own control into a buffer one longer than its text.
    let text = unsafe {
        let len = GetWindowTextLengthW(field).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let got = GetWindowTextW(field, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got])
    };
    text.trim().to_string()
}

/// What the add window's fields hold now. Nothing is cleared: the window
/// keeps them until the agent closes it or clears the passwords.
fn new_entry(hwnd: HWND, container: bool) -> NewEntry {
    let kind = if container {
        NewEntryKind::Container {
            volume: text_of(hwnd, ID_VOLUME),
            password: read_secret(hwnd, ID_PASSWORD, false),
            confirm: read_secret(hwnd, ID_CONFIRM, false),
            keyfile: text_of(hwnd, ID_KEYFILE),
            pim: text_of(hwnd, ID_PIM),
            hash: HASHES.get(selected(hwnd, ID_HASH)).and_then(|(_, v)| *v),
        }
    } else {
        NewEntryKind::GenericSecret {
            value: read_secret(hwnd, ID_VALUE, false),
        }
    };
    NewEntry {
        id: text_of(hwnd, ID_ENTRY_ID),
        notes: read_secret(hwnd, ID_NOTES, false),
        kind,
    }
}

/// Browse: the shell's file dialog, its choice put in the field.
fn browse(hwnd: HWND, field: i32, title: &str) {
    match pick_file(hwnd, title) {
        Ok(Some(path)) => {
            if let Some(c) = control(hwnd, field) {
                // SAFETY: setting our own edit control's text.
                let _ = unsafe { SetWindowTextW(c, &HSTRING::from(path)) };
            }
        }
        Ok(None) => {}
        Err(e) => set_status(
            VaultWindow(hwnd),
            &format!("The file dialog couldn't open ({e}). Type the path instead."),
            false,
        ),
    }
}

/// A file chosen in the shell's dialog, or `None` when it was cancelled. The
/// dialog is modal to `owner` and runs its own message loop; no state is
/// borrowed across it.
fn pick_file(owner: HWND, title: &str) -> windows::core::Result<Option<String>> {
    // SAFETY: COM is initialised on this (the UI) thread by `tray::run`; the
    // dialog is a fresh in-process object, and the path it returns is freed
    // with CoTaskMemFree as documented.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if dialog.Show(Some(owner)).is_err() {
            // Cancelled, or closed: nothing chosen.
            return Ok(None);
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path.ok())
    }
}

/// Queues an event and tells the tray's window to look.
fn post(tray: HWND, event: VaultWindowEvent) {
    EVENTS.with_borrow_mut(|events| events.push_back(event));
    // SAFETY: a private message with no payload to the tray's window.
    let _ = unsafe { PostMessageW(Some(tray), WM_VAULT_WINDOW, WPARAM(0), LPARAM(0)) };
}

fn show_wait(status: HWND, text: &str, seconds: u32) {
    let line = format!("{text} Try again in {seconds} s.");
    // SAFETY: our own static control.
    let _ = unsafe { SetWindowTextW(status, &HSTRING::from(line)) };
}

/// # Safety
/// Called by Windows for our window class only.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE, lparam is the CREATESTRUCTW whose
        // lpCreateParams is our State pointer.
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: storing it in our own window.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        // SAFETY: default processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let Some((mode, tray)) = with_state(hwnd, |s| (s.mode, s.tray)) else {
        // SAFETY: default processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    match msg {
        // Enter presses the main button (IsDialogMessageW asks for it). An
        // owner-drawn button isn't a push button to the dialog manager, so
        // while dark, Enter on a focused Cancel must still mean Cancel.
        DM_GETDEFID => {
            // SAFETY: asking which of this thread's windows has focus.
            let focused = unsafe { GetFocus() };
            let cancel = control(hwnd, ID_CANCEL).is_some_and(|c| c == focused);
            let id = if cancel { ID_CANCEL } else { ID_OK };
            LRESULT(((DC_HASDEFID as isize) << 16) | id as isize)
        }
        WM_ERASEBKGND if crate::theme::is_dark() => {
            let mut rect = RECT::default();
            // SAFETY: filling our own client area on the DC Windows passed.
            unsafe {
                let _ = GetClientRect(hwnd, &mut rect);
                FillRect(
                    HDC(wparam.0 as *mut _),
                    &rect,
                    crate::theme::brushes().background,
                );
            }
            LRESULT(1)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX
            if crate::theme::is_dark() =>
        {
            control_colours(msg, HDC(wparam.0 as *mut _), HWND(lparam.0 as *mut _))
        }
        WM_DRAWITEM => {
            // SAFETY: for WM_DRAWITEM, lparam is a DRAWITEMSTRUCT for this call.
            let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            if item.CtlType == ODT_BUTTON {
                draw_button(item);
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let waiting = with_state(hwnd, |s| s.wait_left > 0).unwrap_or(false);
            match (mode, id) {
                (Mode::Recovery, ID_WRITTEN) if code == BN_CLICKED => {
                    enable(hwnd, ID_OK, checked(hwnd, ID_WRITTEN));
                }
                (Mode::Recovery, ID_OK) if checked(hwnd, ID_WRITTEN) => {
                    post(tray, VaultWindowEvent::RecoveryKeyDone);
                    close(VaultWindow(hwnd));
                }
                (Mode::Unlock | Mode::Create, ID_OK) if !waiting => {
                    let password = take_secret(hwnd, ID_PASSWORD);
                    let confirm = (mode == Mode::Create).then(|| take_secret(hwnd, ID_CONFIRM));
                    let event = VaultWindowEvent::Submitted {
                        password,
                        confirm,
                        remember: checked(hwnd, ID_REMEMBER),
                        recovery_key: checked(hwnd, ID_RECOVERY),
                    };
                    post(tray, event);
                }
                (Mode::Unlock | Mode::Create, ID_CANCEL) => {
                    post(tray, VaultWindowEvent::Cancelled);
                    close(VaultWindow(hwnd));
                }
                (Mode::Add, ID_TYPE) if code == CBN_SELCHANGE => {
                    let container = selected(hwnd, ID_TYPE) == 0;
                    with_state(hwnd, |s| s.container = container);
                    // Nothing secret stays in fields that are hidden now.
                    let hidden: &[i32] = if container {
                        &[ID_VALUE]
                    } else {
                        &[ID_PASSWORD, ID_CONFIRM]
                    };
                    for &id in hidden {
                        if let Some(c) = control(hwnd, id) {
                            // SAFETY: clearing our own edit control.
                            let _ = unsafe { SetWindowTextW(c, w!("")) };
                        }
                    }
                    let mut at = RECT::default();
                    // SAFETY: our own window's place, kept while it resizes.
                    let _ = unsafe { GetWindowRect(hwnd, &mut at) };
                    layout(hwnd, Some(at));
                }
                (Mode::Add, ID_VOLUME_BROWSE) if code == BN_CLICKED => {
                    browse(hwnd, ID_VOLUME, "Choose the Volume");
                }
                (Mode::Add, ID_KEYFILE_BROWSE) if code == BN_CLICKED => {
                    browse(hwnd, ID_KEYFILE, "Choose the Keyfile");
                }
                (Mode::Add, ID_OK) => {
                    let container = with_state(hwnd, |s| s.container).unwrap_or(true);
                    post(tray, VaultWindowEvent::AddEntry(new_entry(hwnd, container)));
                }
                (Mode::Add, ID_CANCEL) => {
                    post(tray, VaultWindowEvent::AddCancelled);
                    close(VaultWindow(hwnd));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            match mode {
                Mode::Recovery if !checked(hwnd, ID_WRITTEN) => {}
                Mode::Recovery => {
                    post(tray, VaultWindowEvent::RecoveryKeyDone);
                    close(VaultWindow(hwnd));
                }
                Mode::Add => {
                    post(tray, VaultWindowEvent::AddCancelled);
                    close(VaultWindow(hwnd));
                }
                _ => {
                    post(tray, VaultWindowEvent::Cancelled);
                    close(VaultWindow(hwnd));
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_WAIT => {
            let Some((left, status, text)) = with_state(hwnd, |s| {
                s.wait_left = s.wait_left.saturating_sub(1);
                (s.wait_left, s.status, s.wait_text.clone())
            }) else {
                return LRESULT(0);
            };
            if left == 0 {
                // SAFETY: our own timer and static control.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_WAIT);
                    let _ = SetWindowTextW(status, w!("You can try again now."));
                }
                enable(hwnd, ID_OK, true);
                focus(hwnd, ID_PASSWORD);
            } else {
                show_wait(status, &text, left);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED, lparam is the suggested RECT.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            layout(hwnd, Some(suggested));
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: our own timer; then the pointer is taken out of the
            // window before the State is reclaimed, so nothing reads it again.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_WAIT);
                let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
                OPEN.with_borrow_mut(|open| open.retain(|&h| h != hwnd.0 as isize));
                if !ptr.is_null() {
                    let owned = Box::from_raw(ptr);
                    delete_fonts([owned.font, owned.mono]);
                }
            }
            LRESULT(0)
        }
        // SAFETY: default processing.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recovery_key_breaks_after_the_middle_group() {
        let text = recovery_key_text("AAAA-BBBB-CCCC");
        assert_eq!(String::from_utf16_lossy(&text), "AAAA-BBBB-\r\nCCCC\0");
        let text = recovery_key_text("AAAA-BBBB-CCCC-DDDD");
        assert_eq!(String::from_utf16_lossy(&text), "AAAA-BBBB-\r\nCCCC-DDDD\0");
    }
}
