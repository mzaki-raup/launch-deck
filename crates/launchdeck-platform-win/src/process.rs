//! Another process's memory and CPU time, and its children: what the
//! perf-smoke tool measures (DESIGN §15, FEAT-0032).

use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

/// One reading of a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// The private working set, in bytes: Task Manager's "Memory" column.
    pub private_working_set: u64,
    /// User and kernel time together, over the process's whole life.
    pub cpu_time: Duration,
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess or CreateToolhelp32Snapshot
        // and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Reads a running process's private working set and CPU time.
pub fn usage(pid: u32) -> std::io::Result<Usage> {
    // SAFETY: plain values in; the handle returned is owned by `Handle`,
    // which closes it once.
    let process = Handle(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
            false,
            pid,
        )?
    });
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: the EX2 structure starts with PROCESS_MEMORY_COUNTERS and its
    // size is passed, as the function documents; it lives for the call.
    unsafe {
        GetProcessMemoryInfo(
            process.0,
            (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            memory.cb,
        )?;
    }
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: four FILETIMEs that live for the call.
    unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user)? };
    if memory.PrivateWorkingSetSize == 0 {
        // A Windows older than 10 1809 doesn't fill the EX2 fields.
        return Err(std::io::Error::other(
            "this Windows doesn't report a private working set",
        ));
    }
    Ok(Usage {
        private_working_set: memory.PrivateWorkingSetSize as u64,
        cpu_time: from_filetime(kernel) + from_filetime(user),
    })
}

/// A process whose parent is the one asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Child {
    pub pid: u32,
    /// The exe's file name, such as `LaunchDeck.exe`.
    pub exe: String,
}

/// The processes whose parent is `pid`.
pub fn children(pid: u32) -> std::io::Result<Vec<Child>> {
    // SAFETY: a snapshot of every process; the result is owned by `Handle`.
    let snapshot = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? });
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: the entry's size is set as the functions require, and it lives
    // for each call; the snapshot handle is valid until `snapshot` drops.
    let mut next = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while next.is_ok() {
        if entry.th32ParentProcessID == pid && entry.th32ProcessID != pid {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            found.push(Child {
                pid: entry.th32ProcessID,
                exe: String::from_utf16_lossy(&name[..len]),
            });
        }
        // SAFETY: as above.
        next = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    match next {
        Err(e) if e.code() != ERROR_NO_MORE_FILES.to_hresult() => Err(e.into()),
        _ => Ok(found),
    }
}

/// A FILETIME duration counts 100 ns ticks.
fn from_filetime(time: FILETIME) -> Duration {
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Duration::from_nanos(ticks.saturating_mul(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_shows_its_memory_and_cpu_time() {
        let before = usage(std::process::id()).expect("reads itself");
        // 32 MiB, written so that the pages are in the working set.
        let block = vec![1u8; 32 << 20];
        let mut spin = 0u64;
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(200) {
            spin = spin.wrapping_add(std::hint::black_box(1));
        }
        let after = usage(std::process::id()).expect("reads itself");
        assert!(
            after.private_working_set >= before.private_working_set + (24 << 20),
            "{before:?} then {after:?}"
        );
        assert!(
            after.cpu_time >= before.cpu_time + Duration::from_millis(100),
            "{before:?} then {after:?}"
        );
        std::hint::black_box((block, spin));
    }

    #[test]
    fn a_child_is_found_under_its_parent() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut spec = crate::child::ChildSpec::new("cmd.exe");
        spec.args = vec!["/c".into(), "ping -n 3 127.0.0.1 >nul".into()];
        spec.timeout = Some(Duration::from_secs(30));
        spec.on_start = Some(Box::new(move |pid| {
            let _ = tx.send(pid);
        }));
        let running = std::thread::spawn(move || crate::child::run(&spec));
        let pid = rx.recv_timeout(Duration::from_secs(10)).expect("started");
        let found = children(std::process::id()).expect("lists");
        running.join().expect("joins").expect("runs");
        assert!(
            found
                .iter()
                .any(|c| c.pid == pid && c.exe.eq_ignore_ascii_case("cmd.exe")),
            "{pid} not in {found:?}"
        );
    }

    #[test]
    fn a_process_that_is_gone_is_an_error() {
        assert!(usage(u32::MAX - 3).is_err());
    }
}
