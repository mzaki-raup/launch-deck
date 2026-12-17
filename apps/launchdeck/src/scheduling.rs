//! The scheduler in the agent (docs/specs/scheduler.md §6, §9): starts the
//! `scheduler` thread, logs what it does, and hands each fired trigger to a
//! runner thread that checks the job's conditions.
//!
//! Until the runner pool exists (FEAT-0024) that thread only says what would
//! run; a condition that doesn't hold is logged as `skipped`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, TrySendError};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use launchdeck_core::conditions::{self, Probe};
use launchdeck_core::jobs::{Jobs, Trigger};
use launchdeck_core::paths::{self, TokenValues};
use launchdeck_core::scheduler::{
    ClockMove, Event, ExitOnPanic, Fired, Message, Scheduler, SystemClock,
};
use launchdeck_platform_win::system;

/// Fired triggers waiting for the runner thread. Full means the runner is
/// far behind; a trigger that doesn't fit is dropped and logged as an error,
/// never waited for, so the scheduler thread can't block.
const QUEUE: usize = 64;

/// The scheduler and its runner thread. Dropping it stops both.
pub struct Scheduling {
    scheduler: Option<Scheduler>,
    runner: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

impl Scheduling {
    pub fn start(jobs: Jobs, tokens: TokenValues, data_root: &Path) -> std::io::Result<Self> {
        match TimeZone::try_system() {
            Ok(tz) => tracing::info!(
                target: "scheduler",
                "schedules use Windows' time zone, {}",
                tz.iana_name().unwrap_or("with no name")
            ),
            // Said, not silent: every clock time would be off.
            Err(e) => tracing::error!(
                target: "scheduler",
                "Windows' time zone couldn't be read, so schedules use UTC until it can: {e}"
            ),
        }
        for job in jobs.jobs.iter().filter(|j| j.enabled) {
            for trigger in &job.triggers {
                if let Trigger::Schedule(schedule) = trigger {
                    let skipped = schedule.months_skipped();
                    if !skipped.is_empty() {
                        tracing::info!(
                            target: "scheduler",
                            "job '{}': its monthly schedule never runs in months {skipped:?}, which don't have that day",
                            job.id
                        );
                    }
                }
            }
        }
        let (fired, queue) = crossbeam_channel::bounded::<Fired>(QUEUE);
        let scheduler = Scheduler::start(&jobs, Arc::new(SystemClock), move |event| {
            log(&event);
            if let Event::Fired(f) = event {
                match fired.try_send(f) {
                    Ok(()) => {}
                    Err(TrySendError::Full(f)) => tracing::error!(
                        target: "scheduler",
                        "job '{}': dropped, {QUEUE} runs are already waiting",
                        f.job_id
                    ),
                    Err(TrySendError::Disconnected(_)) => {}
                }
            }
        })?;
        let data_root = data_root.display().to_string();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let runner = std::thread::Builder::new()
            .name("runner-0".into())
            .spawn(move || {
                let _exit_if_panicking = ExitOnPanic;
                run_queue(&queue, &stop, &jobs, &tokens, &data_root);
            })?;
        Ok(Self {
            scheduler: Some(scheduler),
            runner: Some(runner),
            stopping,
        })
    }

    pub fn paused(&self, paused: bool) {
        self.send(Message::Paused(paused));
    }

    /// The PC woke, or the clock or time zone changed.
    pub fn clock_moved(&self, why: ClockMove) {
        self.send(Message::ClockMoved(why));
    }

    fn send(&self, message: Message) {
        if let Some(scheduler) = &self.scheduler {
            scheduler.send(message);
        }
    }
}

impl Drop for Scheduling {
    fn drop(&mut self) {
        // The runner leaves what is still queued: a check on a dead share
        // can take most of a minute, and Exit shouldn't wait for 64 of them.
        self.stopping.store(true, Ordering::SeqCst);
        // Stopping the scheduler closes the queue, which ends the runner.
        drop(self.scheduler.take());
        if let Some(runner) = self.runner.take() {
            let _ = runner.join();
        }
    }
}

/// The values of the path tokens for this run (DESIGN §10.4).
pub fn token_values(exe: &Path, data_root: &Path) -> TokenValues {
    let exe_text = exe.display().to_string();
    let drive = match exe_text.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => exe_text[..2].to_string(),
        _ => String::new(),
    };
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    TokenValues {
        ld_drive: drive,
        ld_data: data_root.display().to_string(),
        ld_exe_dir: exe
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        desktop: system::desktop_folder()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| format!(r"{profile}\Desktop")),
        userprofile: profile,
    }
}

struct Windows;

impl Probe for Windows {
    fn on_ac_power(&self) -> Option<bool> {
        system::on_ac_power()
    }

    fn path_exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn host_reachable(&self, host: &str) -> bool {
        conditions::tcp_reachable(host, conditions::HOST_PORT, conditions::HOST_TIMEOUT)
    }

    fn idle_time(&self) -> Option<std::time::Duration> {
        Some(system::idle_time())
    }
}

fn run_queue(
    queue: &Receiver<Fired>,
    stopping: &AtomicBool,
    jobs: &Jobs,
    tokens: &TokenValues,
    data_root: &str,
) {
    for fired in queue {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let Some(job) = jobs.jobs.iter().find(|j| j.id == fired.job_id) else {
            continue;
        };
        let unmet = conditions::first_unmet(
            &job.conditions,
            |path| paths::expand(path, tokens, data_root),
            &Windows,
        );
        match unmet {
            Some(reason) => tracing::info!(
                target: "scheduler",
                "job '{}' ({}): skipped: {reason}",
                job.id, job.name
            ),
            None => tracing::info!(
                target: "scheduler",
                "job '{}' ({}): its conditions hold; it would run now (the runner arrives with FEAT-0024)",
                job.id, job.name
            ),
        }
    }
}

fn local(time: Timestamp) -> String {
    time.to_zoned_datetime(TimeZone::system())
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn log(event: &Event) {
    match event {
        Event::Planned { job_id, next } => match next {
            Some(next) => {
                tracing::info!(target: "scheduler", "job '{job_id}': next due {}", local(*next));
            }
            None => tracing::warn!(
                target: "scheduler",
                "job '{job_id}': nothing is due in the next eight years"
            ),
        },
        Event::Fired(f) if f.catch_up => tracing::info!(
            target: "scheduler",
            "job '{}': catching up once for the time it missed at {}",
            f.job_id,
            local(f.slot)
        ),
        Event::Fired(f) => tracing::info!(
            target: "scheduler",
            "job '{}': due at {}, fired {} ms late; next due {}",
            f.job_id,
            local(f.slot),
            f.late.as_millis(),
            f.next.map_or_else(|| "never".to_string(), local)
        ),
        Event::MissedSkipped { job_id, slot } => tracing::info!(
            target: "scheduler",
            "job '{job_id}': missed {} and catch_up is \"skip\", so it waits for its next time",
            local(*slot)
        ),
        Event::DroppedWhilePaused { job_id, slot } => tracing::info!(
            target: "scheduler",
            "job '{job_id}': due at {} while everything is paused; dropped",
            local(*slot)
        ),
        Event::Rebuilt(why) => tracing::info!(
            target: "scheduler",
            "the plan was rebuilt: {}",
            match why {
                ClockMove::Resumed => "the PC woke from sleep",
                ClockMove::Changed => "the clock or the time zone changed",
            }
        ),
    }
}
