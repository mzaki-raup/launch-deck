//! The one-time pipe that hands a keyfile to VeraCrypt (ADR-024;
//! docs/specs/mounts.md §4.6), so the key touches neither the disk nor a
//! command line.
//!
//! The pipe has a random name, exists once (`FILE_FLAG_FIRST_PIPE_INSTANCE`,
//! one instance), allows only the current user, and writes the bytes once,
//! to the one process it was told to expect. Any other client is
//! disconnected. It is closed as soon as the bytes are written, or when
//! [`KeyPipe::finish`] is called.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;

use secrecy::{ExposeSecret, SecretSlice};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES,
    PIPE_ACCESS_OUTBOUND, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::{HSTRING, PCWSTR};

/// What the pipe did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Served {
    /// The expected process connected and the whole key was written.
    pub served: bool,
    /// Clients that weren't the expected process, and were disconnected.
    pub refused: u32,
}

/// Names the step only, never the key.
#[derive(Debug, thiserror::Error)]
#[error("the keyfile pipe couldn't be made: {0}")]
pub struct KeyPipeError(String);

/// A handle closed when dropped.
pub(crate) struct Owned(pub(crate) HANDLE);

// SAFETY: a pipe or event handle may be used from any thread; it is closed
// once, by the one owner.
unsafe impl Send for Owned {}
// SAFETY: as above; shared use is SetEvent and waiting.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateNamedPipeW or CreateEventW and
        // is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn event() -> windows::core::Result<Owned> {
    // SAFETY: no security attributes and no name; manual reset, so it stays
    // set; the handle is owned by the returned value.
    unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map(Owned)
}

/// A pipe waiting to serve one keyfile.
pub struct KeyPipe {
    path: String,
    expected: Arc<AtomicU32>,
    stop: Arc<Owned>,
    thread: Option<JoinHandle<Served>>,
}

impl KeyPipe {
    /// Makes the pipe, so its name exists before VeraCrypt is started, and
    /// starts the `keyfile-pipe` thread that serves it. Nothing is served
    /// until [`KeyPipe::expect`] names the process.
    pub fn serve(key: SecretSlice<u8>) -> Result<Self, KeyPipeError> {
        let fail = |e: windows::core::Error| KeyPipeError(e.message());
        let buffer = u32::try_from(key.expose_secret().len()).unwrap_or(u32::MAX);
        let (path, pipe) =
            private_pipe("LaunchDeck-", PIPE_ACCESS_OUTBOUND, buffer, 0).map_err(KeyPipeError)?;

        let stop = Arc::new(event().map_err(fail)?);
        let expected = Arc::new(AtomicU32::new(0));
        let thread = {
            let stop = Arc::clone(&stop);
            let expected = Arc::clone(&expected);
            std::thread::Builder::new()
                .name("keyfile-pipe".into())
                .spawn(move || serve(&pipe, &key, &expected, &stop))
                .map_err(|e| KeyPipeError(e.to_string()))?
        };
        Ok(Self {
            path,
            expected,
            stop,
            thread: Some(thread),
        })
    }

    /// The pipe's name, for VeraCrypt's `/k`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The process that may read the key. Call it before that process runs.
    pub fn expect(&self, pid: u32) {
        self.expected.store(pid, Ordering::SeqCst);
    }

    /// Closes the pipe, served or not, and says what it did. Call it when
    /// VeraCrypt has exited.
    pub fn finish(mut self) -> Served {
        self.close()
    }

    fn close(&mut self) -> Served {
        // SAFETY: the event handle is valid while `self.stop` lives.
        let _ = unsafe { SetEvent(self.stop.0) };
        self.thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_default()
    }
}

impl Drop for KeyPipe {
    fn drop(&mut self) {
        self.close();
    }
}

/// Makes a pipe with a random name that starts with `prefix`: one
/// instance, first instance only (a pipe of that name made by anyone else
/// makes this fail instead of joining it), overlapped, local clients only,
/// and a DACL that lets the current user in and nobody else. The handle
/// isn't inherited by children. Returns the pipe's path and its handle; an
/// error names the step.
pub(crate) fn private_pipe(
    prefix: &str,
    access: FILE_FLAGS_AND_ATTRIBUTES,
    out_buffer: u32,
    in_buffer: u32,
) -> Result<(String, Owned), String> {
    let fail = |e: windows::core::Error| e.message();
    let mut random = [0u8; 16];
    // SAFETY: fills the buffer from the system's random generator.
    unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(fail)?;
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let path = format!(r"\\.\pipe\{prefix}{hex}");

    let sid = crate::dpapi::user_sid().map_err(|e| e.to_string())?;
    // Protected, with one entry: everything for the current user and
    // nothing for anyone else.
    let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: a NUL-terminated SDDL string; Windows allocates the
    // descriptor, freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(fail)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: a NUL-terminated name and security attributes that live for
    // the call.
    let pipe = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(path.as_str()),
            access | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            out_buffer,
            in_buffer,
            0,
            Some(&attributes),
        )
    };
    // SAFETY: freeing the descriptor Windows allocated above; the pipe has
    // its own copy.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    if pipe.is_invalid() {
        return Err(fail(windows::core::Error::from_thread()));
    }
    Ok((path, Owned(pipe)))
}

/// Waits for an overlapped operation on `pipe`, or for `stop`. `None`:
/// stopped, and the operation cancelled.
fn wait(pipe: &Owned, overlapped: &OVERLAPPED, stop: &Owned) -> Option<windows::core::Result<u32>> {
    // SAFETY: both handles are valid while their owners live.
    let waited = unsafe { WaitForMultipleObjects(&[overlapped.hEvent, stop.0], false, INFINITE) };
    let mut done = 0u32;
    if waited != WAIT_OBJECT_0 {
        // Stopped (or the wait failed): end the operation and wait until it
        // has ended, so `overlapped` isn't written to after this returns.
        // SAFETY: the pipe handle and `overlapped` are valid; `overlapped`
        // is the operation started on this handle.
        unsafe {
            let _ = CancelIoEx(pipe.0, Some(overlapped));
            let _ = GetOverlappedResult(pipe.0, overlapped, &mut done, true);
        }
        return None;
    }
    // SAFETY: as above; the operation has finished, so this doesn't wait.
    Some(unsafe { GetOverlappedResult(pipe.0, overlapped, &mut done, false) }.map(|()| done))
}

fn serve(pipe: &Owned, key: &SecretSlice<u8>, expected: &AtomicU32, stop: &Owned) -> Served {
    let mut served = Served::default();
    let Ok(done) = event() else {
        return served;
    };
    loop {
        let mut overlapped = OVERLAPPED {
            hEvent: done.0,
            ..OVERLAPPED::default()
        };
        // SAFETY: the pipe handle is valid, and `overlapped` lives until
        // the operation has ended (`wait` sees to that).
        let connected = match unsafe { ConnectNamedPipe(pipe.0, Some(&mut overlapped)) } {
            Ok(()) => true,
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                match wait(pipe, &overlapped, stop) {
                    None => return served,
                    Some(result) => result.is_ok(),
                }
            }
            Err(_) => return served,
        };
        if !connected {
            return served;
        }
        let mut client = 0u32;
        // SAFETY: the pipe handle is valid and `client` is a u32.
        let known = unsafe { GetNamedPipeClientProcessId(pipe.0, &mut client) }.is_ok();
        let wanted = expected.load(Ordering::SeqCst);
        if !known || wanted == 0 || client != wanted {
            served.refused += 1;
            // SAFETY: the pipe handle is valid; this ends the client's end
            // and lets the pipe wait for the next one.
            let _ = unsafe { DisconnectNamedPipe(pipe.0) };
            continue;
        }
        let bytes = key.expose_secret();
        let mut overlapped = OVERLAPPED {
            hEvent: done.0,
            ..OVERLAPPED::default()
        };
        // SAFETY: the pipe handle is valid; `bytes` and `overlapped` live
        // until the write has ended.
        let written = match unsafe { WriteFile(pipe.0, Some(bytes), None, Some(&mut overlapped)) } {
            Ok(()) => wait(pipe, &overlapped, stop),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => wait(pipe, &overlapped, stop),
            Err(_) => return served,
        };
        served.served = matches!(written, Some(Ok(n)) if n as usize == bytes.len());
        // Returning closes the pipe. The client still reads what was
        // written, then sees the end of the file; nobody else can open it.
        return served;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::child::{self, ChildEnd, ChildSpec};

    /// Not a real key: an obvious fixture, as the secret-leak test expects.
    const KEY: &[u8] = b"test-password-keyfile-bytes-0123456789";

    fn pipe() -> KeyPipe {
        KeyPipe::serve(SecretSlice::from(KEY.to_vec())).expect("a pipe")
    }

    /// `cmd /c sort < <pipe>`: cmd opens the pipe itself for the
    /// redirection, once, so the client is the process the helper started.
    /// (`type` opens it twice and finds it busy.)
    fn reader(pipe: &Arc<KeyPipe>) -> ChildSpec {
        let mut spec = ChildSpec::new(std::env::var_os("ComSpec").expect("ComSpec"));
        spec.raw_args = Some(format!("/d /c sort < {}", pipe.path()).into());
        spec.timeout = Some(std::time::Duration::from_secs(20));
        let expecting = Arc::clone(pipe);
        spec.on_start = Some(Box::new(move |pid| expecting.expect(pid)));
        spec
    }

    fn finish(pipe: Arc<KeyPipe>) -> Served {
        Arc::into_inner(pipe).expect("the only owner").finish()
    }

    #[test]
    fn the_started_process_reads_the_key_once_and_then_nothing_is_there() {
        let pipe = Arc::new(pipe());
        assert!(pipe.path().starts_with(r"\\.\pipe\LaunchDeck-"));
        assert_eq!(pipe.path().len(), r"\\.\pipe\LaunchDeck-".len() + 32);
        let out = child::run(&reader(&pipe)).expect("runs");
        assert_eq!(out.end, ChildEnd::Exited(0));
        assert_eq!(out.stdout.text.trim_end().as_bytes(), KEY);
        // Served once: the pipe is gone, for the same process too.
        let again = child::run(&reader(&pipe)).expect("runs");
        assert_ne!(again.end, ChildEnd::Exited(0));
        assert!(again.stdout.text.is_empty());
        assert!(std::fs::File::open(pipe.path()).is_err());
        assert_eq!(
            finish(pipe),
            Served {
                served: true,
                refused: 0
            }
        );
    }

    #[test]
    fn another_process_is_disconnected_and_the_right_one_still_served() {
        let pipe = Arc::new(pipe());
        // This test process isn't the expected one, before or after a
        // process id is set.
        pipe.expect(1);
        let mut wrong = std::fs::File::open(pipe.path()).expect("connects");
        let mut got = Vec::new();
        let _ = wrong.read_to_end(&mut got);
        assert!(got.is_empty(), "the wrong process read the key");
        drop(wrong);
        let out = child::run(&reader(&pipe)).expect("runs");
        assert_eq!(out.stdout.text.trim_end().as_bytes(), KEY);
        assert_eq!(
            finish(pipe),
            Served {
                served: true,
                refused: 1
            }
        );
    }

    #[test]
    fn nothing_is_served_before_a_process_is_named() {
        let pipe = pipe();
        let mut early = std::fs::File::open(pipe.path()).expect("connects");
        let mut got = Vec::new();
        let _ = early.read_to_end(&mut got);
        assert!(got.is_empty());
        assert_eq!(
            pipe.finish(),
            Served {
                served: false,
                refused: 1
            }
        );
    }

    #[test]
    fn a_pipe_nobody_read_is_closed_by_finish() {
        let pipe = pipe();
        let path = pipe.path().to_string();
        assert_eq!(pipe.finish(), Served::default());
        assert!(std::fs::File::open(path).is_err());
    }

    #[test]
    fn two_pipes_have_different_names() {
        assert_ne!(pipe().path(), pipe().path());
    }
}
