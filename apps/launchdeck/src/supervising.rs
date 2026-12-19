//! The supervisor (DESIGN §12.2, §12.3; docs/specs/supervisor.md): what
//! `LaunchDeck.exe` with no mode does. It starts the agent, hears its
//! heartbeat, starts it again after a crash or a hang, and does nothing
//! else: no tray icon, no job, no vault, no network. The decisions are in
//! `launchdeck-supervisor`; this is their Windows side.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use launchdeck_core::config::RecoverySettings;
use launchdeck_core::duration;
use launchdeck_log::crash::{self, CrashContext};
use launchdeck_log::{Category, RECENT_LINES, Redactor};
use launchdeck_platform_win::child::ChildSpec;
use launchdeck_platform_win::watch::{Heard, Watched};
use launchdeck_supervisor::{self as sv, Agent, End, Host, Note, Outcome, Policy, Signal, Start};

use crate::TITLE;

/// Runs the supervisor until the agent ends on purpose. `at_logon`: started
/// by Windows, so it waits for the start delay first (docs/specs/startup.md
/// §4.2). `safe_mode`: the first agent starts in safe mode.
pub fn run(data_dir_arg: Option<PathBuf>, at_logon: bool, safe_mode: bool) -> ExitCode {
    let report = |text: &str| {
        if launchdeck_platform_win::attach_parent_console() {
            eprintln!("{text}");
        } else {
            launchdeck_platform_win::show_error(TITLE, text);
        }
    };
    // One Launch Deck per session: the supervisor holds the mutex, so its
    // agent doesn't claim it, and a second launch hands over to the agent.
    let _instance = match launchdeck_platform_win::claim_single_instance(
        launchdeck_platform_win::INSTANCE_MUTEX,
    ) {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            launchdeck_platform_win::tray::hand_over_to_running_instance();
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            report(&format!(
                "Launch Deck couldn't check for a running copy: {e}"
            ));
            return ExitCode::FAILURE;
        }
    };
    // Handed to the agent whole, as the Run value names it.
    let data_dir = data_dir_arg
        .as_deref()
        .map(|dir| std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()));
    let started = match crate::start(data_dir_arg) {
        Ok(s) => s,
        Err(e) => {
            report(&format!("{e:#}"));
            return ExitCode::FAILURE;
        }
    };
    let recovery = started.config.recovery;
    tracing::info!(
        target: "supervisor",
        "supervisor started, version {}, data folder {}",
        env!("CARGO_PKG_VERSION"),
        started.dd.root().display()
    );
    let delay = started.config.general.start_delay;
    if at_logon && !delay.is_zero() {
        tracing::info!(
            target: "supervisor",
            "started by Windows at logon; waiting {} before anything else",
            duration::show(delay)
        );
        std::thread::sleep(delay);
    }
    let mut host = Windows {
        exe: started.exe.clone(),
        data_dir,
        logs: started.dd.join("logs"),
        crash_dir: started.dd.join("crash"),
        redactor: crate::redactor(&started.exe, &started.dd, &started.config),
        hang_timeout: recovery.hang_timeout,
        epoch: Instant::now(),
        pid: 0,
    };
    let outcome = sv::supervise(&mut host, policy(recovery), safe_mode);
    let code = match &outcome {
        Outcome::Clean(0) => {
            tracing::info!(target: "supervisor", "the agent stopped; the supervisor stops too");
            ExitCode::SUCCESS
        }
        Outcome::Clean(code) => {
            tracing::info!(
                target: "supervisor",
                "the agent stopped with exit code {code}; the supervisor stops too"
            );
            ExitCode::FAILURE
        }
        Outcome::GaveUp => {
            let text = format!(
                "Launch Deck stopped: it crashed {} times within {} in safe mode too, so it isn't started again. The crash reports are in {}. Start Launch Deck again once the cause is fixed.",
                recovery.max_restarts,
                duration::show(recovery.crash_window),
                host.crash_dir.display()
            );
            tracing::error!(target: "supervisor", "{text}");
            started.log.flush(Duration::from_secs(5));
            report(&text);
            ExitCode::FAILURE
        }
        Outcome::CantStart(e) => {
            let text = format!("Launch Deck couldn't start its agent: {e}");
            tracing::error!(target: "supervisor", "{text}");
            started.log.flush(Duration::from_secs(5));
            report(&text);
            ExitCode::FAILURE
        }
    };
    started.log.flush(Duration::from_secs(5));
    code
}

fn policy(r: RecoverySettings) -> Policy {
    Policy {
        max_restarts: r.max_restarts,
        crash_window: r.crash_window,
        hang_timeout: r.hang_timeout,
    }
}

struct Windows {
    exe: PathBuf,
    data_dir: Option<PathBuf>,
    logs: PathBuf,
    crash_dir: PathBuf,
    redactor: Redactor,
    hang_timeout: Duration,
    epoch: Instant,
    /// The agent last started.
    pid: u32,
}

struct Process(Watched);

impl Agent for Process {
    fn wait(&mut self, timeout: Duration) -> Signal {
        match self.0.wait(timeout) {
            Heard::Byte(byte) => Signal::from_byte(byte),
            Heard::Exited(code) => Signal::Exited(code),
            Heard::Nothing => Signal::Silent,
        }
    }

    fn kill(&mut self) {
        self.0.kill();
    }

    fn wait_exit(&mut self) -> u32 {
        self.0.wait_exit()
    }
}

impl Host for Windows {
    type Agent = Process;

    fn start(&mut self, start: Start) -> Result<Process, String> {
        let mut spec = ChildSpec::new(&self.exe);
        spec.args.push(OsString::from("--agent"));
        if let Some(dir) = &self.data_dir {
            spec.args.push(OsString::from("--data-dir"));
            spec.args.push(dir.clone().into_os_string());
        }
        if start.safe_mode {
            spec.args.push(OsString::from("--safe-mode"));
        }
        if start.notify {
            spec.args.push(OsString::from("--restarted"));
        }
        let watched = Watched::start(spec).map_err(|e| e.to_string())?;
        self.pid = watched.pid();
        Ok(Process(watched))
    }

    fn now(&mut self) -> Duration {
        self.epoch.elapsed()
    }

    fn sleep(&mut self, time: Duration) {
        std::thread::sleep(time);
    }

    fn crashed(&mut self, end: End) {
        let what = match end {
            End::Hang => format!(
                "The agent (process {}) stopped answering: no heartbeat for {}. The supervisor ended it.",
                self.pid,
                duration::show(self.hang_timeout)
            ),
            End::Exited(code) => format!(
                "The agent (process {}) ended with exit code {code} ({code:#010x}) without saying it would.",
                self.pid
            ),
        };
        tracing::warn!(target: "supervisor", "{what}");
        if !writes_report(end) {
            // A panic: the agent wrote its own report, with the backtrace.
            return;
        }
        let ctx = CrashContext {
            crash_dir: self.crash_dir.clone(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: launchdeck_platform_win::windows_build(),
            redactor: self.redactor.clone(),
            recent: Arc::new(Mutex::new(agent_lines(&self.logs))),
        };
        let backtrace = "None: the supervisor wrote this report. The jobs that were running are in the run history, and the agent's last log lines follow.";
        match crash::write_report(&ctx, &what, backtrace) {
            Ok(path) => {
                tracing::info!(target: "supervisor", "crash report written: {}", path.display())
            }
            Err(e) => {
                tracing::error!(target: "supervisor", "the crash report couldn't be written: {e}")
            }
        }
    }

    fn note(&mut self, note: Note) {
        match note {
            Note::Started(start) => tracing::info!(
                target: "supervisor",
                "agent started (process {}){}{}",
                self.pid,
                if start.safe_mode { " in safe mode" } else { "" },
                if start.notify { "; it tells the user it was restarted" } else { "" }
            ),
            Note::Waiting(time) => tracing::info!(
                target: "supervisor",
                "starting the agent again in {}",
                duration::show(time)
            ),
            Note::SafeMode { crashes } => tracing::warn!(
                target: "supervisor",
                "{crashes} crashes within the crash window: the agent starts in safe mode"
            ),
            Note::LeftSafeMode => tracing::info!(
                target: "supervisor",
                "safe mode left by the user: the agent starts normally"
            ),
        }
    }
}

/// The agent's last log lines, from the files it wrote (already redacted):
/// the activity and scheduler logs merged by time, the newest
/// [`RECENT_LINES`].
fn agent_lines(logs: &Path) -> VecDeque<String> {
    let mut lines: Vec<String> = [Category::Activity, Category::Scheduler]
        .iter()
        .flat_map(|c| {
            let text = std::fs::read_to_string(logs.join(c.file_name())).unwrap_or_default();
            let all: Vec<&str> = text.lines().collect();
            let from = all.len().saturating_sub(RECENT_LINES);
            all[from..]
                .iter()
                .map(|l| (*l).to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    // Each line starts with its time, written the same way in every file.
    lines.sort();
    let from = lines.len().saturating_sub(RECENT_LINES);
    lines.drain(..from);
    lines.into()
}

/// Whether the supervisor writes a crash report: not for a panic, whose
/// report the agent wrote itself, with the backtrace.
fn writes_report(end: End) -> bool {
    end != End::Exited(sv::PANIC_EXIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_has_the_agents_own_report_and_anything_else_one_from_here() {
        assert!(!writes_report(End::Exited(sv::PANIC_EXIT)));
        assert!(writes_report(End::Exited(1)));
        assert!(writes_report(End::Hang));
    }

    #[test]
    fn the_agents_last_lines_are_merged_by_time_and_cut_to_the_newest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let activity: String = (0..150)
            .map(|i| format!("2026-12-19 10:00:{:02}.{i:03} INFO a{i}\n", i % 60))
            .collect();
        std::fs::write(dir.path().join("activity.log"), activity).expect("write");
        std::fs::write(
            dir.path().join("scheduler.log"),
            "2026-12-19 10:59:59.999 INFO the last\n2026-12-19 09:00:00.000 INFO the first\n",
        )
        .expect("write");
        let lines = agent_lines(dir.path());
        assert_eq!(lines.len(), 152);
        assert_eq!(
            lines.front().map(String::as_str),
            Some("2026-12-19 09:00:00.000 INFO the first")
        );
        assert_eq!(
            lines.back().map(String::as_str),
            Some("2026-12-19 10:59:59.999 INFO the last")
        );
        // Missing files are no lines, not an error.
        assert!(agent_lines(&dir.path().join("none")).is_empty());
    }
}
