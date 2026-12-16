//! Dark, Light and System for the vault windows and the tray menu (DESIGN
//! §5.5, Q25, ADR-032), with documented calls only.
//!
//! Light is Windows' own look, left untouched. Dark colours the vault windows
//! through `WM_CTLCOLOR*` and owner-draws their buttons and the tray menu's
//! items. High Contrast always keeps Windows' colours. The choice and the
//! resolved look live on the UI thread; `System` is re-read on
//! `WM_SETTINGCHANGE`, never polled.

use std::cell::Cell;

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, HBRUSH};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, w};

/// What the user set in `[ui] theme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    Dark,
    Light,
    /// Follows Windows' app mode.
    System,
}

/// Dark colours, as `0x00BBGGRR`.
pub(crate) const TEXT: COLORREF = COLORREF(0x00F0_F0F0);
pub(crate) const TEXT_DISABLED: COLORREF = COLORREF(0x0088_8888);
pub(crate) const BACKGROUND: COLORREF = COLORREF(0x0020_2020);
pub(crate) const SURFACE: COLORREF = COLORREF(0x002D_2D2D);
const HOVER: COLORREF = COLORREF(0x0042_4242);
const BORDER: COLORREF = COLORREF(0x005A_5A5A);
/// A light blue, for the main button's border.
const ACCENT: COLORREF = COLORREF(0x00FF_C24C);

/// The dark brushes. Made once, on first use, and kept for the process.
#[derive(Clone, Copy)]
pub(crate) struct Brushes {
    pub background: HBRUSH,
    pub surface: HBRUSH,
    pub hover: HBRUSH,
    pub border: HBRUSH,
    pub accent: HBRUSH,
}

thread_local! {
    static CHOICE: Cell<ThemeChoice> = const { Cell::new(ThemeChoice::Dark) };
    static DARK: Cell<bool> = const { Cell::new(false) };
    static BRUSHES: Cell<Option<Brushes>> = const { Cell::new(None) };
}

/// Sets the user's choice on the UI thread, before the first window, and
/// returns whether it came out dark.
pub fn set_choice(choice: ThemeChoice) -> bool {
    CHOICE.set(choice);
    refresh();
    DARK.get()
}

/// Resolves the choice again (start, `WM_SETTINGCHANGE`); returns whether the
/// look changed.
pub(crate) fn refresh() -> bool {
    let dark = resolve(CHOICE.get(), apps_use_light_theme(), high_contrast());
    let changed = dark != DARK.get();
    DARK.set(dark);
    changed
}

/// Whether the vault windows and the menu are drawn dark now. No Win32 call,
/// so state closures may use it.
pub(crate) fn is_dark() -> bool {
    DARK.get()
}

/// Dark, or Windows' own look: High Contrast wins over any choice.
fn resolve(choice: ThemeChoice, apps_light: bool, high_contrast: bool) -> bool {
    !high_contrast
        && match choice {
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
            ThemeChoice::System => !apps_light,
        }
}

pub(crate) fn brushes() -> Brushes {
    if let Some(b) = BRUSHES.get() {
        return b;
    }
    // SAFETY: solid brushes, never deleted: they live as long as the process
    // and are returned from WM_CTLCOLOR* and used in owner-drawing only.
    let b = unsafe {
        Brushes {
            background: CreateSolidBrush(BACKGROUND),
            surface: CreateSolidBrush(SURFACE),
            hover: CreateSolidBrush(HOVER),
            border: CreateSolidBrush(BORDER),
            accent: CreateSolidBrush(ACCENT),
        }
    };
    BRUSHES.set(Some(b));
    b
}

/// A dark or light title bar for a top-level window.
pub(crate) fn set_title_bar(hwnd: HWND, dark: bool) {
    let value = BOOL::from(dark);
    // SAFETY: a documented attribute with a BOOL of the size given; it fails
    // harmlessly on a Windows without it.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        )
    };
}

/// Windows' app mode; light when the value is missing, as Windows does.
fn apps_use_light_theme() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: a read of one REG_DWORD into a u32 of `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.is_err() || value != 0
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct is sized as the call expects.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&mut info as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && (info.dwFlags.0 & HCF_HIGHCONTRASTON.0) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_resolves() {
        use ThemeChoice::*;
        // (choice, Windows apps light, high contrast) → dark
        for (choice, light, hc, dark) in [
            (Dark, true, false, true),
            (Dark, false, false, true),
            (Light, true, false, false),
            (Light, false, false, false),
            (System, true, false, false),
            (System, false, false, true),
            (Dark, false, true, false),
            (System, false, true, false),
        ] {
            assert_eq!(resolve(choice, light, hc), dark, "{choice:?} {light} {hc}");
        }
    }
}
