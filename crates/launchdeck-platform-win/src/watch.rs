//! Watching the agent (DESIGN §12.2; docs/specs/supervisor.md §4): the
//! supervisor's end of the heartbeat pipe together with the agent's
//! process, and the agent's end of the pipe.
//!
//! The pipe is made by the supervisor before the agent starts, with a
//! random name, one instance, a current-user-only DACL and local clients
//! only, and its handle isn't inherited. The agent opens it by name and
//! writes single bytes; only the process the supervisor started is read
//! (client process id check). What a byte means is for the caller.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Write as _;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, ReadFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, DisconnectNamedPipe, GetNamedPipeClientProcessId,
};
use windows::Win32::System::Threading::{ResetEvent, WaitForMultipleObjects};

use crate::child::{ChildError, ChildSpec};
use crate::keypipe::{Owned, event, private_pipe};

/// The start of every heartbeat pipe's name.
const PREFIX: &str = r"\\.\pipe\LaunchDeck-heartbeat-";

/// What [`Watched::wait`] heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// A byte from the agent.
    Byte(u8),
    /// The process ended, with this exit code.
    Exited(u32),
    /// Nothing within the time given.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pipe {
    /// Waiting for nothing: the next step is to wait for a client.
    Listening,
    Connecting,
    /// Connected; the next step is to read.
    Connected,
    Reading,
    /// The client is gone; only the process is watched.
    Closed,
}

/// The overlapped structure and the buffer, at an address that doesn't move
/// while an operation is pending.
struct Io {
    overlapped: OVERLAPPED,
    buffer: [u8; 64],
}

/// The agent's process and the supervisor's end of its pipe.
pub struct Watched {
    child: std::process::Child,
    pipe: Owned,
    done: Owned,
    io: Box<Io>,
    state: Pipe,
    heard: VecDeque<u8>,
    /// Clients that weren't the agent, and were disconnected.
    refused: u32,
    /// The pipe's name, for the tests.
    #[cfg_attr(not(test), allow(dead_code, reason = "read by the tests only"))]
    path: String,
}

impl Watched {
    /// Makes the pipe, then starts `spec` with `--heartbeat <pipe>` added to
    /// its arguments, in no Job Object ([`crate::child::start_watched`]).
    pub fn start(mut spec: ChildSpec) -> Result<Self, ChildError> {
        let program = spec.program.display().to_string();
        let fail = |reason: String| ChildError::Job {
            program: program.clone(),
            reason,
        };
        let prefix = PREFIX.trim_start_matches(r"\\.\pipe\");
        let (path, pipe) = private_pipe(prefix, PIPE_ACCESS_INBOUND, 0, 4096).map_err(fail)?;
        let done = event().map_err(|e| fail(e.message()))?;
        spec.args.push(OsString::from("--heartbeat"));
        spec.args.push(OsString::from(path.as_str()));
        let child = crate::child::start_watched(&spec)?;
        Ok(Self {
            child,
            pipe,
            done,
            io: Box::new(Io {
                overlapped: OVERLAPPED::default(),
                buffer: [0; 64],
            }),
            state: Pipe::Listening,
            heard: VecDeque::new(),
            refused: 0,
            path,
        })
    }

    /// The process id of the agent.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Clients that opened the pipe and weren't the agent.
    pub fn refused(&self) -> u32 {
        self.refused
    }

    /// Waits for the next byte or the end of the process, for at most
    /// `timeout`. Bytes the agent wrote before it ended come first.
    pub fn wait(&mut self, timeout: Duration) -> Heard {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(byte) = self.heard.pop_front() {
                return Heard::Byte(byte);
            }
            match self.state {
                Pipe::Listening => self.connect(),
                Pipe::Connected => self.read(),
                Pipe::Connecting | Pipe::Reading | Pipe::Closed => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX - 1);
                    let process = HANDLE(self.child.as_raw_handle());
                    let both = [self.done.0, process];
                    let handles: &[HANDLE] = if self.state == Pipe::Closed {
                        &both[1..]
                    } else {
                        &both
                    };
                    // SAFETY: both handles are valid while `self` lives.
                    let waited = unsafe { WaitForMultipleObjects(handles, false, ms) };
                    if waited == WAIT_TIMEOUT {
                        return Heard::Nothing;
                    }
                    let index = waited.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                    if index >= handles.len() {
                        // The wait failed: the process can't be watched any
                        // more, so it is ended rather than left beside the
                        // next one.
                        self.kill();
                        return Heard::Exited(self.exit_code());
                    }
                    if handles.get(index) == Some(&process) {
                        return Heard::Exited(self.exit_code());
                    }
                    self.finish();
                }
            }
        }
    }

    /// Ends the process, and returns when it has ended.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Waits for the process to end, however long that takes.
    pub fn wait_exit(&mut self) -> u32 {
        let _ = self.child.wait();
        self.exit_code()
    }

    fn exit_code(&mut self) -> u32 {
        match self.child.try_wait() {
            // An NTSTATUS such as 0xC0000005 is a negative i32.
            Ok(Some(status)) => status.code().map_or(1, |c| c as u32),
            _ => 1,
        }
    }

    fn fresh(&mut self) {
        self.io.overlapped = OVERLAPPED {
            hEvent: self.done.0,
            ..OVERLAPPED::default()
        };
        // SAFETY: our own event.
        let _ = unsafe { ResetEvent(self.done.0) };
    }

    fn connect(&mut self) {
        self.fresh();
        // SAFETY: the pipe handle is valid, and `io` stays at its address
        // until the operation has ended (`finish`, or Drop's cancel).
        match unsafe { ConnectNamedPipe(self.pipe.0, Some(&mut self.io.overlapped)) } {
            Ok(()) => self.check_client(),
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => self.check_client(),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => self.state = Pipe::Connecting,
            // A client came and went before this listened. It can't have
            // been the agent's own pipe for good, so listen again.
            Err(e) if e.code() == ERROR_NO_DATA.to_hresult() => self.refuse(),
            Err(_) => self.state = Pipe::Closed,
        }
    }

    fn read(&mut self) {
        self.fresh();
        let io = &mut *self.io;
        // SAFETY: as in `connect`; the buffer is in the same box.
        let started = unsafe {
            ReadFile(
                self.pipe.0,
                Some(&mut io.buffer),
                None,
                Some(&mut io.overlapped),
            )
        };
        match started {
            Ok(()) => {
                self.state = Pipe::Reading;
                self.finish();
            }
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => self.state = Pipe::Reading,
            Err(_) => self.state = Pipe::Closed,
        }
    }

    /// The pending connect or read has ended.
    fn finish(&mut self) {
        let mut n = 0u32;
        // SAFETY: the operation on this handle and structure has ended (its
        // event is set, or it finished at once), so this doesn't wait.
        let result =
            unsafe { GetOverlappedResult(self.pipe.0, &self.io.overlapped, &mut n, false) };
        match (self.state, result) {
            (Pipe::Connecting, Ok(())) => self.check_client(),
            (Pipe::Reading, Ok(())) => {
                let got = &self.io.buffer[..(n as usize).min(self.io.buffer.len())];
                self.heard.extend(got.iter().copied());
                self.state = Pipe::Connected;
            }
            // The agent closed its end, or it ended.
            _ => self.state = Pipe::Closed,
        }
    }

    fn check_client(&mut self) {
        let mut client = 0u32;
        // SAFETY: the pipe handle is valid and `client` is a u32.
        let known = unsafe { GetNamedPipeClientProcessId(self.pipe.0, &mut client) }.is_ok();
        if known && client == self.child.id() {
            self.state = Pipe::Connected;
        } else {
            self.refuse();
        }
    }

    fn refuse(&mut self) {
        self.refused += 1;
        // SAFETY: the pipe handle is valid; this ends that client's end and
        // lets the pipe wait for the next one.
        let _ = unsafe { DisconnectNamedPipe(self.pipe.0) };
        self.state = Pipe::Listening;
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if matches!(self.state, Pipe::Connecting | Pipe::Reading) {
            let mut n = 0u32;
            // SAFETY: the pending operation is on this handle and structure;
            // waiting for it to end means `io` isn't written to after it's
            // freed.
            unsafe {
                let _ = CancelIoEx(self.pipe.0, Some(&self.io.overlapped));
                let _ = GetOverlappedResult(self.pipe.0, &self.io.overlapped, &mut n, true);
            }
        }
    }
}

/// The agent's end of the pipe.
#[derive(Debug)]
pub struct Heartbeat {
    pipe: std::fs::File,
    beat: u8,
}

/// The pipe named on the command line isn't one, or couldn't be opened.
#[derive(Debug, thiserror::Error)]
#[error("the supervisor's pipe {name} couldn't be opened: {reason}")]
pub struct HeartbeatError {
    name: String,
    reason: String,
}

impl Heartbeat {
    /// Opens the supervisor's pipe. `beat` is the byte [`Heartbeat::beat`]
    /// writes. Only a heartbeat pipe's name is accepted, so a mistyped
    /// argument can't make this write into a file.
    pub fn connect(name: &str, beat: u8) -> Result<Self, HeartbeatError> {
        let refuse = |reason: String| HeartbeatError {
            name: name.to_string(),
            reason,
        };
        if !name.starts_with(PREFIX) {
            return Err(refuse("it isn't a heartbeat pipe's name".into()));
        }
        // The standard library opens it without inheritance, so no program
        // the agent starts holds it (docs/specs/scripts.md §10).
        let pipe = std::fs::OpenOptions::new()
            .write(true)
            .open(PathBuf::from(name))
            .map_err(|e| refuse(e.to_string()))?;
        Ok(Self { pipe, beat })
    }

    /// Writes the heartbeat byte. `false`: the supervisor is gone.
    pub fn beat(&mut self) -> bool {
        self.pipe.write_all(&[self.beat]).is_ok()
    }

    /// Writes a last byte and closes the pipe.
    pub fn last(mut self, byte: u8) {
        let _ = self.pipe.write_all(&[byte]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in agent: a script run by `cmd`, which gets `--heartbeat
    /// <pipe>` as `%1 %2`.
    fn agent(dir: &tempfile::TempDir, body: &str) -> ChildSpec {
        let script = dir.path().join("agent.cmd");
        std::fs::write(&script, body).expect("write the script");
        let mut spec = ChildSpec::new(std::env::var_os("ComSpec").expect("ComSpec"));
        spec.args = vec!["/d".into(), "/c".into(), script.into_os_string()];
        spec
    }

    /// Everything heard until the process ends.
    fn everything(w: &mut Watched) -> (Vec<u8>, u32) {
        let mut bytes = Vec::new();
        loop {
            match w.wait(Duration::from_secs(20)) {
                Heard::Byte(b) => bytes.push(b),
                Heard::Exited(code) => return (bytes, code),
                Heard::Nothing => panic!("nothing within 20 s"),
            }
        }
    }

    #[test]
    fn what_the_agent_wrote_comes_before_its_exit_code() {
        let dir = tempfile::tempdir().expect("temp dir");
        // `cmd` opens the pipe itself for the redirection, so the client is
        // the process that was started.
        let mut w = Watched::start(agent(&dir, "@echo S> %2\r\n@exit 7\r\n")).expect("starts");
        assert!(w.path.starts_with(PREFIX));
        let (bytes, code) = everything(&mut w);
        assert_eq!(code, 7);
        assert_eq!(bytes.first(), Some(&b'S'), "{bytes:?}");
        assert_eq!(w.refused(), 0);
    }

    #[test]
    fn an_agent_that_never_writes_is_silent_and_can_be_ended() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut w = Watched::start(agent(&dir, "@ping -n 30 127.0.0.1 >nul\r\n")).expect("starts");
        assert_eq!(w.wait(Duration::from_millis(500)), Heard::Nothing);
        w.kill();
        assert!(matches!(w.wait(Duration::from_secs(5)), Heard::Exited(_)));
    }

    #[test]
    fn another_process_that_opens_the_pipe_is_not_heard() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut w = Watched::start(agent(&dir, "@ping -n 3 127.0.0.1 >nul\r\n@exit 0\r\n"))
            .expect("starts");
        // This test process isn't the agent: what it writes is never read.
        let mut intruder = std::fs::OpenOptions::new()
            .write(true)
            .open(&w.path)
            .expect("opens");
        let _ = intruder.write_all(b"S");
        let (bytes, code) = everything(&mut w);
        assert_eq!(code, 0);
        assert!(bytes.is_empty(), "{bytes:?}");
        assert_eq!(w.refused(), 1);
    }

    #[test]
    fn the_heartbeat_writes_its_byte_and_a_last_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        // The script hands the pipe's name back through a file, then waits.
        let named = dir.path().join("name.txt");
        let body = format!(
            "@echo %2> \"{}\"\r\n@ping -n 30 127.0.0.1 >nul\r\n",
            named.display()
        );
        let mut w = Watched::start(agent(&dir, &body)).expect("starts");
        // Not this process: written by the test, refused, as in real use
        // only the agent is heard. The client side is what is checked here.
        let mut name = String::new();
        for _ in 0..100 {
            name = std::fs::read_to_string(&named).unwrap_or_default();
            if !name.trim().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(name.trim(), w.path);
        let mut beat = Heartbeat::connect(name.trim(), b'.').expect("connects");
        assert!(beat.beat());
        beat.last(b'S');
        assert_eq!(w.wait(Duration::from_millis(500)), Heard::Nothing);
        assert_eq!(w.refused(), 1);
        w.kill();
    }

    #[test]
    fn only_a_heartbeat_pipe_is_opened() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("not-a-pipe.txt");
        std::fs::write(&file, "x").expect("write");
        assert!(Heartbeat::connect(&file.display().to_string(), b'.').is_err());
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "x");
        assert!(Heartbeat::connect(&format!("{PREFIX}0000"), b'.').is_err());
    }
}
