//! The one place a child process is started (DESIGN §3, §9.1): scripts,
//! `VeraCrypt.exe` and `cmd.exe` all go through [`run`], and nothing else in
//! the workspace calls `std::process::Command::new`.
//!
//! Every child starts suspended, joins a Job Object with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and only then runs, so a process it
//! starts can't escape the job. The job is ended when the child exits or
//! its timeout passes, and Windows ends it if the agent dies, so the whole
//! tree goes each time. stdout and stderr are read on their own threads, and
//! the last 64 KiB of each is kept.

use std::ffi::OsString;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::{ChildExt, CommandExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Globalization::{
    CP_ACP, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar, WideCharToMultiByte,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateEventW, INFINITE, ResumeThread,
    SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE;
use windows::core::{PCSTR, PCWSTR};
use zeroize::Zeroizing;

/// How much of stdout and of stderr a run keeps: the last 64 KiB (DESIGN §9.1).
pub const OUTPUT_LIMIT: usize = 64 * 1024;

/// The child's window (DESIGN §9.1). Hidden is `CREATE_NO_WINDOW`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowMode {
    #[default]
    Hidden,
    Visible,
    Minimized,
}

/// What to start. No `Debug`: the arguments and the environment can hold a
/// secret (VeraCrypt's `/p`, a vault value).
pub struct ChildSpec {
    pub program: PathBuf,
    /// Quoted for the child by the standard library's rules.
    pub args: Vec<OsString>,
    /// Arguments that follow `args` and are secret: VeraCrypt's password
    /// after `/p`, the one secret that goes on a command line (ADR-024).
    pub secret_args: Vec<SecretString>,
    /// Appended to the command line as written, for `cmd /c <command>`, whose
    /// own parsing the usual quoting would break.
    pub raw_args: Option<OsString>,
    pub working_dir: Option<PathBuf>,
    /// Added to the child's environment only, never the agent's.
    pub env: Vec<(OsString, OsString)>,
    /// The same, for values that come from the vault.
    pub secret_env: Vec<(OsString, SecretString)>,
    pub window: WindowMode,
    /// `None` waits for as long as the child runs.
    pub timeout: Option<Duration>,
    /// Stops the tree when it is cancelled: Exit, or a cancelled run.
    pub cancel: Option<Arc<Cancel>>,
    /// Called with the child's process id once it is in its job and before
    /// it runs, so whoever will serve it knows it first (the keyfile pipe).
    pub on_start: Option<Box<dyn Fn(u32) + Send + Sync>>,
}

/// Cancels every child that was given it, now and from now on. One per
/// agent is enough for Exit.
pub struct Cancel(HANDLE);

impl Cancel {
    /// The event, for a wait beside a process handle.
    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }
}

// SAFETY: an event handle may be set and waited on from any thread, and it
// is closed only when the last owner drops it.
unsafe impl Send for Cancel {}
// SAFETY: as above; `cancel` only calls SetEvent.
unsafe impl Sync for Cancel {}

impl Cancel {
    pub fn new() -> std::io::Result<Arc<Self>> {
        // SAFETY: no security attributes and no name; manual reset, so every
        // waiter sees it and it stays set; the handle is owned by `Cancel`.
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(std::io::Error::other)?;
        Ok(Arc::new(Self(event)))
    }

    pub fn cancel(&self) {
        // SAFETY: the handle is valid while `self` lives.
        let _ = unsafe { SetEvent(self.0) };
    }

    pub fn is_cancelled(&self) -> bool {
        // SAFETY: the handle is valid while `self` lives; a zero wait only
        // asks whether the event is set.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateEventW and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl ChildSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            secret_args: Vec::new(),
            raw_args: None,
            working_dir: None,
            env: Vec::new(),
            secret_env: Vec::new(),
            window: WindowMode::Hidden,
            timeout: None,
            cancel: None,
            on_start: None,
        }
    }
}

/// How the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildEnd {
    /// The child's exit code.
    Exited(u32),
    /// The timeout passed and the whole tree was stopped.
    TimedOut,
    /// It was cancelled and the whole tree was stopped.
    Cancelled,
}

/// The end of one output stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    pub text: String,
    /// The child wrote more than [`OUTPUT_LIMIT`]; `text` is the end of it.
    pub truncated: bool,
}

#[derive(Debug)]
pub struct ChildOutput {
    pub end: ChildEnd,
    pub stdout: Captured,
    pub stderr: Captured,
}

/// Names the program only, never its arguments or environment.
#[derive(Debug, thiserror::Error)]
pub enum ChildError {
    #[error("Couldn't start {program}: {source}")]
    Start {
        program: String,
        source: std::io::Error,
    },
    #[error("Couldn't run {program} inside a job object, so it was stopped: {reason}")]
    Job { program: String, reason: String },
    #[error("Couldn't wait for {program}, so it was stopped: {reason}")]
    Wait { program: String, reason: String },
}

/// The program, its arguments, folder, environment additions and window,
/// as both ways of starting a child need them.
fn command(spec: &ChildSpec) -> Command {
    let mut command = Command::new(&spec.program);
    command.args(&spec.args);
    for secret in &spec.secret_args {
        command.arg(secret.expose_secret());
    }
    if let Some(raw) = &spec.raw_args {
        command.raw_arg(raw);
    }
    if let Some(dir) = &spec.working_dir {
        command.current_dir(dir);
    }
    command.envs(spec.env.iter().map(|(k, v)| (k, v)));
    for (name, value) in &spec.secret_env {
        command.env(name, value.expose_secret());
    }
    if spec.window == WindowMode::Minimized {
        command.show_window(SW_SHOWMINNOACTIVE.0 as u16);
    }
    command
}

/// Starts a program and leaves it running: the one child that is in no Job
/// Object, for a job that says `detach = true` (ROADMAP question 26,
/// ADR-034). Nothing waits for it, nothing it writes is read, no timeout
/// applies, and it outlives the agent. Returns its process id.
pub fn start_detached(spec: &ChildSpec) -> Result<u32, ChildError> {
    let window = match spec.window {
        WindowMode::Hidden => CREATE_NO_WINDOW,
        WindowMode::Visible | WindowMode::Minimized => CREATE_NEW_CONSOLE,
    };
    let mut command = command(spec);
    command.creation_flags(window.0);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let child = command.spawn().map_err(|source| ChildError::Start {
        program: spec.program.display().to_string(),
        source,
    })?;
    // Dropping the handles leaves the process alone.
    Ok(child.id())
}

/// Starts the agent for the supervisor (docs/specs/supervisor.md §4.2): in
/// no Job Object, so it outlives a supervisor that is ended, with the
/// supervisor's console and standard handles, and no timeout. The caller
/// keeps the process, to wait for it or end it.
pub fn start_watched(spec: &ChildSpec) -> Result<std::process::Child, ChildError> {
    let mut command = command(spec);
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    command.spawn().map_err(|source| ChildError::Start {
        program: spec.program.display().to_string(),
        source,
    })
}

/// Pipe handles are inheritable from the moment the standard library makes
/// them until the child exists. Two threads starting children at once would
/// hand each child the other's pipes, and a run's output would then stay open
/// until the *other* child exited. One start at a time; it takes milliseconds.
static STARTING: Mutex<()> = Mutex::new(());

struct Job(HANDLE);

impl Job {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: no security attributes (so the handle isn't inherited by
        // the child) and no name; the handle is owned by the returned Job.
        let job = Self(unsafe { CreateJobObjectW(None, PCWSTR::null())? });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` is the structure this information class takes,
        // alive for the call, with its exact size.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }
        Ok(job)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateJobObjectW and is closed only
        // here. Closing the last handle ends every process still in the job.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Starts the child, waits for it or for its timeout, and returns its exit
/// code and the end of its output. Blocks, so it belongs on a runner thread.
/// Whatever the child started is stopped when it ends.
pub fn run(spec: &ChildSpec) -> Result<ChildOutput, ChildError> {
    let program = spec.program.display().to_string();
    let job_error = |reason: String| ChildError::Job {
        program: program.clone(),
        reason,
    };
    let wait_error = |reason: String| ChildError::Wait {
        program: program.clone(),
        reason,
    };

    if spec.cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
        // Nothing is started once cancelled.
        return Ok(ChildOutput {
            end: ChildEnd::Cancelled,
            stdout: Captured::default(),
            stderr: Captured::default(),
        });
    }
    let job = Job::new().map_err(|e| job_error(e.message()))?;

    let window = match spec.window {
        WindowMode::Hidden => CREATE_NO_WINDOW,
        WindowMode::Visible | WindowMode::Minimized => CREATE_NEW_CONSOLE,
    };
    let mut child = {
        let mut command = command(spec);
        command.creation_flags((CREATE_SUSPENDED | window).0);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        command.spawn().map_err(|source| ChildError::Start {
            program: program.clone(),
            source,
        })?
    };

    let process = HANDLE(child.as_raw_handle());
    // SAFETY: both handles are valid and owned by `job` and `child`.
    if let Err(e) = unsafe { AssignProcessToJobObject(job.0, process) } {
        // Not in the job, so dropping the job wouldn't stop it: it would stay
        // suspended for good.
        let _ = child.kill();
        let _ = child.wait();
        return Err(job_error(e.message()));
    }
    // From here every early return drops `job`, which stops the child.

    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(wait_error("its output pipes are missing".into()));
    };
    let stdout = capture("child-stdout", stdout).map_err(|e| wait_error(e.to_string()))?;
    let stderr = capture("child-stderr", stderr).map_err(|e| wait_error(e.to_string()))?;

    if let Some(on_start) = &spec.on_start {
        on_start(child.id());
    }
    let thread = HANDLE(child.main_thread_handle().as_raw_handle());
    // SAFETY: the main thread's handle is valid while `child` lives.
    if unsafe { ResumeThread(thread) } == u32::MAX {
        return Err(wait_error(windows::core::Error::from_thread().message()));
    }

    let wait_ms = spec.timeout.map_or(INFINITE, |t| {
        u32::try_from(t.as_millis()).map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
    });
    let waited = match &spec.cancel {
        // SAFETY: both handles are valid while `child` and `spec` live.
        Some(cancel) => unsafe { WaitForMultipleObjects(&[process, cancel.0], false, wait_ms) },
        // SAFETY: the process handle is valid while `child` lives.
        None => unsafe { WaitForSingleObject(process, wait_ms) },
    };
    let timed_out = waited == WAIT_TIMEOUT;
    // The second handle is the cancel event. An exit wins when both are set.
    let cancelled = waited.0 == WAIT_OBJECT_0.0 + 1;
    if !timed_out && !cancelled && waited != WAIT_OBJECT_0 {
        return Err(wait_error(windows::core::Error::from_thread().message()));
    }

    // Stops the tree after a timeout or a cancel, and after a normal exit whatever the
    // child left running: those processes hold the output pipes open.
    // If that fails, the return drops `job`, which stops it instead; waiting
    // for the child here could outlast its timeout.
    // SAFETY: the job handle is valid and owned by `job`.
    unsafe { TerminateJobObject(job.0, 1) }.map_err(|e| wait_error(e.message()))?;
    let status = child.wait().map_err(|e| wait_error(e.to_string()))?;

    let end = if cancelled {
        ChildEnd::Cancelled
    } else if timed_out {
        ChildEnd::TimedOut
    } else {
        // Windows exit codes are unsigned (0xC0000005); `code` is their i32.
        ChildEnd::Exited(status.code().unwrap_or(-1) as u32)
    };
    Ok(ChildOutput {
        end,
        stdout: collect(stdout),
        stderr: collect(stderr),
    })
}

type Capture = JoinHandle<(Vec<u8>, bool)>;

/// Reads a pipe to its end on a thread of its own, so a child that fills one
/// pipe while the other is being read can't stall. Keeps the last
/// [`OUTPUT_LIMIT`] bytes.
fn capture(name: &str, mut pipe: impl Read + Send + 'static) -> std::io::Result<Capture> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut kept = Vec::with_capacity(8 * 1024);
            let mut truncated = false;
            let mut chunk = [0u8; 8 * 1024];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => kept.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    // A broken pipe: the tree was stopped mid-write.
                    Err(_) => break,
                }
                // Cut in large steps, not once per read.
                if kept.len() > 2 * OUTPUT_LIMIT {
                    kept.drain(..kept.len() - OUTPUT_LIMIT);
                    truncated = true;
                }
            }
            if kept.len() > OUTPUT_LIMIT {
                kept.drain(..kept.len() - OUTPUT_LIMIT);
                truncated = true;
            }
            (kept, truncated)
        })
}

fn collect(capture: Capture) -> Captured {
    let (bytes, truncated) = capture.join().unwrap_or_default();
    Captured {
        text: to_text(&bytes, truncated),
        truncated,
    }
}

/// UTF-8 where the bytes are UTF-8, otherwise the OEM code page that console
/// programs write by default (DESIGN §9.1).
fn to_text(bytes: &[u8], truncated: bool) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    if truncated {
        // The cut may have split a UTF-8 character at the start.
        let split = bytes
            .iter()
            .take(3)
            .take_while(|b| (**b & 0xC0) == 0x80)
            .count();
        if let Ok(text) = std::str::from_utf8(&bytes[split..]) {
            return text.to_owned();
        }
    }
    from_oem(bytes)
}

fn from_oem(bytes: &[u8]) -> String {
    // SAFETY: the input is a valid slice; no output buffer asks for the length.
    let len =
        unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None) };
    // 0 is a failure, or no bytes at all; lossy UTF-8 is right for both.
    let len = usize::try_from(len).unwrap_or(0);
    if len == 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; len];
    // SAFETY: both slices are valid, and `wide` has the length just asked for.
    let written = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        )
    };
    let written = usize::try_from(written).unwrap_or(0).min(wide.len());
    String::from_utf16_lossy(&wide[..written])
}

/// How else `value` can read in captured output: a child that prints it in
/// the ANSI or the OEM code page writes other bytes than UTF-8, and
/// [`to_text`] then decodes them to other characters (`ä` printed by Python
/// into a pipe comes back as `õ`). Whoever masks a value in output masks
/// these too. Empty for a value that is all ASCII.
pub fn as_printed(value: &SecretString) -> Vec<SecretString> {
    let text = value.expose_secret();
    if text.is_ascii() {
        return Vec::new();
    }
    let wide: Zeroizing<Vec<u16>> = Zeroizing::new(text.encode_utf16().collect());
    let mut forms = Vec::new();
    for page in [CP_ACP, CP_OEMCP] {
        // SAFETY: the input is a valid slice; no output buffer asks for the length.
        let len = unsafe { WideCharToMultiByte(page, 0, &wide, None, PCSTR::null(), None) };
        let len = usize::try_from(len).unwrap_or(0);
        if len == 0 {
            continue;
        }
        let mut bytes = Zeroizing::new(vec![0u8; len]);
        // SAFETY: both slices are valid, and `bytes` has the length just asked for.
        let written =
            unsafe { WideCharToMultiByte(page, 0, &wide, Some(&mut bytes), PCSTR::null(), None) };
        let written = usize::try_from(written).unwrap_or(0).min(bytes.len());
        let shown = SecretString::from(to_text(&bytes[..written], false));
        if shown.expose_secret() != text {
            forms.push(shown);
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::Instant;

    /// Set for the copy of this test binary that plays the agent in
    /// `the_tree_is_stopped_when_the_agent_dies`.
    const HELD_FILE_VAR: &str = "LAUNCHDECK_TEST_CHILD_HELD_FILE";

    fn cmd(command: &str) -> ChildSpec {
        let mut spec = ChildSpec::new(std::env::var_os("ComSpec").expect("ComSpec is set"));
        spec.raw_args = Some(format!("/c {command}").into());
        spec.timeout = Some(Duration::from_secs(60));
        spec
    }

    /// `cmd` (the child) and `ping` (the grandchild) both hold `file` open
    /// for about a minute, so it can't be deleted while either is alive.
    fn hold(file: &Path) -> ChildSpec {
        cmd(&format!("ping -n 60 127.0.0.1 > \"{}\"", file.display()))
    }

    fn deletable_within(file: &Path, limit: Duration) -> bool {
        let start = Instant::now();
        loop {
            if std::fs::remove_file(file).is_ok() {
                return true;
            }
            if start.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn output_and_the_exit_code_come_back() {
        let out = run(&cmd("echo to-stdout& echo to-stderr 1>&2& exit 3")).expect("ran");
        assert_eq!(out.end, ChildEnd::Exited(3));
        assert_eq!(out.stdout.text.trim(), "to-stdout");
        assert_eq!(out.stderr.text.trim(), "to-stderr");
        assert!(!out.stdout.truncated && !out.stderr.truncated);
    }

    #[test]
    fn environment_additions_reach_the_child_only() {
        let mut spec = cmd("echo %LD_TEST_PLAIN% %LD_TEST_FROM_VAULT%");
        spec.env
            .push(("LD_TEST_PLAIN".into(), "plain-value".into()));
        spec.secret_env.push((
            "LD_TEST_FROM_VAULT".into(),
            SecretString::from("test-password-child-env"),
        ));
        let out = run(&spec).expect("ran");
        assert_eq!(
            out.stdout.text.trim(),
            "plain-value test-password-child-env"
        );
        assert!(std::env::var_os("LD_TEST_PLAIN").is_none());
        assert!(std::env::var_os("LD_TEST_FROM_VAULT").is_none());
    }

    #[test]
    fn the_working_folder_is_the_one_asked_for() {
        let dir = tempfile::tempdir().expect("temp folder");
        let mut spec = cmd("cd");
        spec.working_dir = Some(dir.path().to_path_buf());
        let out = run(&spec).expect("ran");
        let shown = std::fs::canonicalize(out.stdout.text.trim()).expect("a real folder");
        assert_eq!(
            shown,
            std::fs::canonicalize(dir.path()).expect("a real folder")
        );
    }

    #[test]
    fn a_chatty_child_finishes_and_only_the_end_is_kept() {
        // About 100 KiB on each stream at once: more than a pipe holds, so
        // reading them one after the other would stall the child.
        let out = run(&cmd(
            "for /L %i in (1,1,5000) do @(echo out-line-%i-padding& echo err-line-%i-padding 1>&2)",
        ))
        .expect("ran");
        assert_eq!(out.end, ChildEnd::Exited(0));
        for (captured, last) in [
            (&out.stdout, "out-line-5000-padding"),
            (&out.stderr, "err-line-5000-padding"),
        ] {
            assert!(captured.truncated);
            assert!(captured.text.len() <= OUTPUT_LIMIT);
            assert!(captured.text.trim_end().ends_with(last));
            assert!(!captured.text.contains("line-1-padding"));
        }
    }

    #[test]
    fn a_timeout_stops_the_child_and_what_it_started() {
        let dir = tempfile::tempdir().expect("temp folder");
        let held = dir.path().join("held.txt");
        let mut spec = hold(&held);
        spec.timeout = Some(Duration::from_secs(5));
        let start = Instant::now();
        let out = run(&spec).expect("ran");
        assert_eq!(out.end, ChildEnd::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(30));
        assert!(held.exists(), "the child ran");
        assert!(
            deletable_within(&held, Duration::from_secs(10)),
            "cmd or ping still holds the file"
        );
    }

    #[test]
    fn a_cancel_stops_the_child_and_what_it_started() {
        let dir = tempfile::tempdir().expect("temp folder");
        let held = dir.path().join("held.txt");
        let mut spec = hold(&held);
        spec.timeout = Some(Duration::from_secs(50));
        let cancel = Cancel::new().expect("an event");
        spec.cancel = Some(Arc::clone(&cancel));
        let cancel_again = Arc::clone(&cancel);
        let start = Instant::now();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            cancel.cancel();
        });
        let out = run(&spec).expect("ran");
        canceller.join().expect("the canceller");
        assert_eq!(out.end, ChildEnd::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(30));
        assert!(held.exists(), "the child ran");
        assert!(
            deletable_within(&held, Duration::from_secs(10)),
            "cmd or ping still holds the file"
        );
        // Still cancelled: nothing more is started.
        let second = dir.path().join("second.txt");
        let mut spec = hold(&second);
        spec.cancel = Some(cancel_again);
        assert_eq!(run(&spec).expect("returns").end, ChildEnd::Cancelled);
        assert!(!second.exists(), "a child was started after the cancel");
    }

    /// Does nothing in a normal test run. In the copy started by the test
    /// below it is the agent: it runs a child tree and never gets to finish.
    #[test]
    fn stand_in_agent() {
        if let Some(held) = std::env::var_os(HELD_FILE_VAR) {
            let mut spec = hold(Path::new(&held));
            spec.timeout = None;
            let _ = run(&spec);
        }
    }

    #[test]
    fn the_tree_is_stopped_when_the_agent_dies() {
        let dir = tempfile::tempdir().expect("temp folder");
        let held = dir.path().join("held.txt");
        // The test's own stand-in for the agent, not a child of the app.
        let mut agent = Command::new(std::env::current_exe().expect("test exe"))
            .args(["--exact", "child::tests::stand_in_agent", "--nocapture"])
            .env(HELD_FILE_VAR, &held)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stand-in agent starts");

        let start = Instant::now();
        while !held.exists() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let started = held.exists();
        let held_while_running = std::fs::remove_file(&held).is_err();

        // Before any assert, so a failure doesn't leave the stand-in behind.
        agent.kill().expect("the stand-in agent is killed");
        agent.wait().expect("and is gone");
        assert!(started, "the tree never started");
        assert!(
            held_while_running,
            "the file should be held while the tree runs"
        );
        assert!(
            deletable_within(&held, Duration::from_secs(10)),
            "cmd or ping outlived the agent"
        );
    }

    #[test]
    fn a_missing_program_is_named_without_its_arguments() {
        let mut spec = ChildSpec::new(r"C:\no-such-folder\no-such-program.exe");
        spec.args.push("test-password-argument".into());
        let message = run(&spec).expect_err("can't start").to_string();
        assert!(message.contains("no-such-program.exe"), "{message}");
        assert!(!message.contains("argument"), "{message}");
    }

    #[test]
    fn utf8_is_kept_and_other_bytes_fall_back_to_the_oem_code_page() {
        assert_eq!(to_text("héllo ✓".as_bytes(), false), "héllo ✓");
        // 0xFF is one character in every OEM code page, and never UTF-8.
        let text = to_text(b"abc\xFF", false);
        assert!(text.starts_with("abc"), "{text}");
        assert_eq!(text.chars().count(), 4, "{text}");
        assert_eq!(to_text(b"", false), "");
    }

    #[test]
    fn a_cut_through_a_utf8_character_is_not_taken_for_another_encoding() {
        let whole = "é tail".as_bytes();
        assert_eq!(to_text(&whole[1..], true), " tail");
    }

    #[test]
    fn a_detached_program_outlives_the_call_and_is_in_no_job() {
        let dir = tempfile::tempdir().expect("temp dir");
        let marker = dir.path().join("still-here.txt");
        let mut spec = ChildSpec::new(std::env::var_os("ComSpec").expect("ComSpec"));
        // Waits two seconds on its own, then writes the marker.
        spec.raw_args = Some(
            format!(
                "/d /s /c \"ping -n 3 127.0.0.1 >nul & echo %LD_TEST%> \"{}\"\"",
                marker.display()
            )
            .into(),
        );
        spec.env = vec![("LD_TEST".into(), "detached".into())];
        let pid = start_detached(&spec).expect("starts");
        assert!(pid > 0);
        // The call doesn't wait for it: it is still at its two seconds.
        assert!(!marker.exists());
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let text = std::fs::read_to_string(&marker).expect("it ran on after the call");
        assert_eq!(text.trim(), "detached");
    }

    #[test]
    fn a_value_is_also_known_as_a_code_page_would_show_it() {
        assert!(as_printed(&SecretString::from("test-password-plain")).is_empty());
        let value = "test-p\u{e4}ssw\u{f6}rt";
        for form in as_printed(&SecretString::from(value)) {
            // Only the readings that differ are given, and never an empty one.
            assert!(form.expose_secret() != value);
            assert!(!form.expose_secret().is_empty());
            assert!(form.expose_secret().starts_with("test-p"));
        }
    }
}
