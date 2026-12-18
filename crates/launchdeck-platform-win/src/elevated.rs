//! "Run as admin" for a script job (DESIGN §9.1, docs/specs/scripts.md
//! §4.6): Windows' own `runas`, which shows the UAC prompt every time.
//! Launch Deck stays unelevated, so it can wait for the program and read
//! its exit code, and nothing more: no output, no environment additions,
//! no Job Object, and no way to stop it.

use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use crate::child::{Cancel, ChildError, WindowMode};

/// What to start elevated.
pub struct Elevated<'a> {
    pub program: &'a Path,
    /// The whole argument string, already quoted. Never a secret: any
    /// process can read a command line.
    pub parameters: &'a str,
    pub working_dir: Option<&'a Path>,
    pub window: WindowMode,
    /// `None` waits for as long as it runs.
    pub timeout: Option<Duration>,
    pub cancel: Option<&'a Cancel>,
}

/// How an elevated run ended, as far as Launch Deck can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevatedEnd {
    Exited(u32),
    /// The UAC prompt was answered No, or closed.
    Declined,
    /// Still running at the timeout. It was not stopped: an unelevated
    /// process can't stop an elevated one.
    StillRunning,
    /// Launch Deck is exiting; the program was left running.
    Cancelled,
}

/// Closes the process handle on every way out.
struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle `ShellExecuteExW` gave, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Shows the UAC prompt, starts the program elevated if the user agrees,
/// and waits for it. Blocks for as long as the prompt is open.
pub fn run(spec: &Elevated) -> Result<ElevatedEnd, ChildError> {
    let program = spec.program.display().to_string();
    let wait_error = |reason: String| ChildError::Wait {
        program: program.clone(),
        reason,
    };
    if spec.cancel.is_some_and(Cancel::is_cancelled) {
        return Ok(ElevatedEnd::Cancelled);
    }
    let file = HSTRING::from(spec.program.as_os_str());
    let parameters = HSTRING::from(spec.parameters);
    let directory = spec.working_dir.map(|d| HSTRING::from(d.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The handle is wanted; no error dialog of the shell's own; and the
        // call returns only once the program has started or not.
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: match spec.window {
            WindowMode::Hidden => SW_HIDE,
            WindowMode::Visible => SW_SHOWNORMAL,
            WindowMode::Minimized => SW_SHOWMINNOACTIVE,
        }
        .0,
        ..Default::default()
    };
    // SAFETY: `info` is fully set up and its strings outlive the call.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        if e.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(ElevatedEnd::Declined);
        }
        return Err(ChildError::Start {
            program,
            source: std::io::Error::other(e.message()),
        });
    }
    if info.hProcess.is_invalid() {
        return Err(wait_error(
            "Windows started it without a process to wait for".into(),
        ));
    }
    let process = Process(info.hProcess);

    let wait_ms = spec.timeout.map_or(INFINITE, |t| {
        u32::try_from(t.as_millis()).map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
    });
    let waited = match spec.cancel {
        // SAFETY: both handles are valid while `process` and `spec` live.
        Some(cancel) => unsafe {
            WaitForMultipleObjects(&[process.0, cancel.handle()], false, wait_ms)
        },
        // SAFETY: the process handle is valid while `process` lives.
        None => unsafe { WaitForSingleObject(process.0, wait_ms) },
    };
    if waited == WAIT_TIMEOUT {
        return Ok(ElevatedEnd::StillRunning);
    }
    if waited.0 == WAIT_OBJECT_0.0 + 1 {
        return Ok(ElevatedEnd::Cancelled);
    }
    if waited != WAIT_OBJECT_0 {
        return Err(wait_error(windows::core::Error::from_thread().message()));
    }
    let mut code = 0u32;
    // SAFETY: a valid process handle and a u32 to write to.
    unsafe { GetExitCodeProcess(process.0, &mut code) }.map_err(|e| wait_error(e.message()))?;
    Ok(ElevatedEnd::Exited(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_asked_once_launch_deck_is_exiting() {
        // No prompt may open in a test; a cancelled run never reaches it.
        let cancel = Cancel::new().expect("an event");
        cancel.cancel();
        let end = run(&Elevated {
            program: Path::new(r"C:\launchdeck-test-no-such-folder\none.exe"),
            parameters: "",
            working_dir: None,
            window: WindowMode::Hidden,
            timeout: None,
            cancel: Some(&cancel),
        })
        .expect("no error");
        assert_eq!(end, ElevatedEnd::Cancelled);
    }
}
