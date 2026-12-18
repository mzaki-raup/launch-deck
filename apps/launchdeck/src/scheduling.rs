//! The job engine in the agent (docs/specs/scheduler.md §6, §9;
//! docs/specs/runner.md): starts the `scheduler` thread and the runner pool,
//! passes runs from one to the other and outcomes back, and logs what
//! happens.

use std::path::Path;
use std::sync::Arc;

use crossbeam_channel::TrySendError;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use launchdeck_core::conditions::{self, Probe};
use launchdeck_core::config::RetrySettings;
use launchdeck_core::duration;
use launchdeck_core::jobs::{Jobs, Runtime, ScriptJob, Trigger, Window, Work};
use launchdeck_core::paths::TokenValues;
use launchdeck_core::runner::{self, Pool};
use launchdeck_core::runs::{
    DependencyState, NotStarted, RetryDelays, RunEvent, RunOutcome, RunRequest, TriggerKind,
};
use launchdeck_core::scheduler::{ClockMove, Event, Message, Scheduler, SystemClock};
use launchdeck_platform_win::child::{self, Cancel, ChildEnd, ChildError, ChildSpec, WindowMode};
use launchdeck_platform_win::system;

/// The scheduler and the runner pool. Dropping it cancels what is running
/// and stops both.
pub struct Scheduling {
    // Dropped in this order: the scheduler first, which closes the queue the
    // runners wait on.
    scheduler: Option<Scheduler>,
    pool: Option<Pool>,
    cancel: Arc<Cancel>,
}

impl Scheduling {
    pub fn start(
        jobs: Jobs,
        tokens: TokenValues,
        data_root: &Path,
        retry: RetrySettings,
    ) -> std::io::Result<Self> {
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
        // A job has one run at a time, so the queue can't hold more than
        // there are jobs, and a send into it never waits.
        let (start, queue) = crossbeam_channel::bounded::<RunRequest>(jobs.jobs.len().max(1));
        let delays = RetryDelays {
            scheduled: retry.scheduled_delay,
            realtime: retry.realtime_delay,
        };
        let scheduler = Scheduler::start(&jobs, Arc::new(SystemClock), delays, move |event| {
            log(&event);
            if let Event::Run(RunEvent::Start(request)) = event {
                match start.try_send(request) {
                    Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                    Err(TrySendError::Full(request)) => tracing::error!(
                        target: "scheduler",
                        "job '{}': its run couldn't be queued; this is a bug in Launch Deck",
                        request.job_id
                    ),
                }
            }
        })?;
        let cancel = Cancel::new()?;
        let runner = Runner {
            jobs,
            tokens,
            data_root: data_root.display().to_string(),
            cancel: Arc::clone(&cancel),
        };
        let outcomes = scheduler.sender();
        let pool = Pool::start(
            runner::pool_size(),
            queue,
            move |request| runner.run(request),
            move |request, outcome| {
                outcomes.send(Message::RunEnded {
                    run: request.run,
                    outcome,
                });
            },
        )?;
        Ok(Self {
            scheduler: Some(scheduler),
            pool: Some(pool),
            cancel,
        })
    }

    pub fn paused(&self, paused: bool) {
        self.send(Message::Paused(paused));
    }

    /// The PC woke, or the clock or time zone changed.
    pub fn clock_moved(&self, why: ClockMove) {
        self.send(Message::ClockMoved(why));
    }

    /// A manual run, from the tray: one attempt, never retried.
    pub fn run_now(&self, job_id: String) {
        self.send(Message::Trigger {
            job_id,
            kind: TriggerKind::Manual,
        });
    }

    fn send(&self, message: Message) {
        if let Some(scheduler) = &self.scheduler {
            scheduler.send(message);
        }
    }
}

impl Drop for Scheduling {
    fn drop(&mut self) {
        // Exit: stop every child tree, so no runner is held by a script, and
        // start nothing more. A run that was in hand is logged as cancelled
        // by its runner; nothing reads its outcome any more.
        self.cancel.cancel();
        drop(self.scheduler.take());
        drop(self.pool.take());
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

/// What a runner thread does with one attempt.
struct Runner {
    jobs: Jobs,
    tokens: TokenValues,
    data_root: String,
    cancel: Arc<Cancel>,
}

impl Runner {
    fn run(&self, request: &RunRequest) -> RunOutcome {
        let Some(job) = self.jobs.jobs.iter().find(|j| j.id == request.job_id) else {
            return not_retried("the job is no longer in jobs.toml".into());
        };
        if self.cancel.is_cancelled() {
            // Exit: what was still queued isn't started.
            return RunOutcome::Cancelled;
        }
        let job = job.expanded(&self.tokens, &self.data_root);
        // Checked here, on a runner: a reachability check can take seconds.
        if let Some(reason) = conditions::first_unmet(&job.conditions, str::to_string, &Windows) {
            return RunOutcome::Skipped { reason };
        }
        tracing::info!(
            target: "scheduler",
            "job '{}' ({}): started ({}, attempt {})",
            job.id, job.name, request.trigger.name(), request.attempt
        );
        match &job.work {
            Work::Script(script) => self.run_script(&job.id, script),
            Work::VeraCrypt(_) => {
                not_retried("this version can't run VeraCrypt mount jobs yet (FEAT-0026)".into())
            }
            Work::Share(_) => {
                not_retried("this version can't run network share jobs yet (FEAT-0027)".into())
            }
        }
    }

    /// Runs an inline `cmd` command. The other runtimes, vault values in the
    /// environment and "run as admin" come with FEAT-0028.
    fn run_script(&self, job_id: &str, script: &ScriptJob) -> RunOutcome {
        let (Runtime::Cmd, Some(command)) = (script.runtime, &script.command) else {
            return not_retried(
                "this version runs only the cmd runtime; the others come with FEAT-0028".into(),
            );
        };
        if !script.secret_env.is_empty() || script.run_as_admin {
            return not_retried(
                "this version can't give a script vault values or run it as admin yet (FEAT-0028)"
                    .into(),
            );
        }
        let Some(comspec) = std::env::var_os("ComSpec") else {
            return not_retried("%ComSpec% isn't set, so cmd.exe can't be found".into());
        };
        let mut spec = ChildSpec::new(comspec);
        // `/s` with the whole command in quotes: cmd strips exactly that
        // pair and leaves the command's own quotes alone. `/d`: no AutoRun.
        spec.raw_args = Some(format!("/d /s /c \"{command}\"").into());
        spec.working_dir = script.working_dir.as_ref().map(Into::into);
        spec.env = script
            .env
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        spec.window = match script.window {
            Window::Hidden => WindowMode::Hidden,
            Window::Visible => WindowMode::Visible,
            Window::Minimized => WindowMode::Minimized,
        };
        spec.timeout = script.timeout;
        spec.cancel = Some(Arc::clone(&self.cancel));
        match child::run(&spec) {
            Ok(out) => match out.end {
                ChildEnd::Exited(code) => exit_outcome(script, code),
                ChildEnd::TimedOut => RunOutcome::Failure {
                    // Question 37: a hang is often a network or a lock.
                    retryable: true,
                    error: format!(
                        "it was stopped after its timeout of {}",
                        script.timeout.map(duration::show).unwrap_or_default()
                    ),
                },
                ChildEnd::Cancelled => {
                    // Exit: the scheduler has stopped and won't log it.
                    tracing::warn!(
                        target: "scheduler",
                        "job '{job_id}': its script was stopped and the run cancelled: Launch Deck is exiting"
                    );
                    RunOutcome::Cancelled
                }
            },
            // The helper's errors name the program only (DESIGN §9.1).
            Err(e @ ChildError::Start { .. }) => not_retried(e.to_string()),
            Err(e) => RunOutcome::Failure {
                retryable: true,
                error: e.to_string(),
            },
        }
    }
}

fn not_retried(error: String) -> RunOutcome {
    RunOutcome::Failure {
        retryable: false,
        error,
    }
}

/// Success for a code the job lists as one; otherwise a failure, retried
/// unless the job lists the code as final (DESIGN §4.4).
fn exit_outcome(script: &ScriptJob, code: u32) -> RunOutcome {
    // Windows exit codes are unsigned; a job may list either reading.
    let listed = |codes: &[i64]| {
        codes
            .iter()
            .any(|c| *c == i64::from(code) || *c == i64::from(code as i32))
    };
    if listed(&script.success_codes) {
        RunOutcome::Success {
            summary: format!("exit code {code}"),
        }
    } else {
        RunOutcome::Failure {
            retryable: !listed(&script.final_codes),
            error: format!("exit code {code}"),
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
        Event::Run(run) => log_run(run),
    }
}

/// One line per decision. A failure that ends a run is an error line, which
/// the `error` log gets too; a retry to come is a warning.
fn log_run(event: &RunEvent) {
    match event {
        // The runner logs the start, once the conditions hold.
        RunEvent::Start(_) => {}
        RunEvent::Waiting { job_id, on } => tracing::info!(
            target: "scheduler",
            "job '{job_id}': waiting for job '{on}', which it depends on"
        ),
        RunEvent::Blocked {
            job_id,
            trigger,
            dependency,
            state,
        } => tracing::error!(
            target: "scheduler",
            "job '{job_id}': blocked ({}): job '{dependency}', which it depends on, {}",
            trigger.name(),
            match state {
                DependencyState::Disabled => "is disabled".to_string(),
                DependencyState::NeverRan => "hasn't run since Launch Deck started".to_string(),
                DependencyState::Last(ended) => format!("ended its latest run as {}", ended.name()),
            }
        ),
        RunEvent::NotStarted {
            job_id,
            trigger,
            why,
        } => tracing::warn!(
            target: "scheduler",
            "job '{job_id}': not started ({}): {}",
            trigger.name(),
            match why {
                NotStarted::StillRunning => "its earlier run is still going",
                NotStarted::Paused => "everything is paused",
                NotStarted::Disabled => "the job is disabled",
                NotStarted::UnknownJob => "there is no such job",
            }
        ),
        RunEvent::PendingDropped {
            job_id,
            trigger,
            retries,
            paused,
        } => {
            let why = if *paused {
                "everything was paused"
            } else {
                "a newer trigger arrived"
            };
            match retries {
                0 => tracing::warn!(
                    target: "scheduler",
                    "job '{job_id}': its {} run was still waiting for a dependency when {why}; dropped",
                    trigger.name()
                ),
                n => tracing::warn!(
                    target: "scheduler",
                    "job '{job_id}': {n} pending {} of its {} run dropped: {why}",
                    if *n == 1 { "retry" } else { "retries" },
                    trigger.name()
                ),
            }
        }
        RunEvent::Ended {
            request,
            outcome,
            retry_at,
        } => log_ended(request, outcome, *retry_at),
    }
}

fn log_ended(request: &RunRequest, outcome: &RunOutcome, retry_at: Option<Timestamp>) {
    let (id, attempt) = (&request.job_id, request.attempt);
    match outcome {
        RunOutcome::Success { summary } => tracing::info!(
            target: "scheduler",
            "job '{id}': success (attempt {attempt}): {summary}"
        ),
        RunOutcome::Warning { summary } => tracing::warn!(
            target: "scheduler",
            "job '{id}': finished with warnings (attempt {attempt}): {summary}"
        ),
        RunOutcome::Skipped { reason } => tracing::info!(
            target: "scheduler",
            "job '{id}': skipped: {reason}"
        ),
        RunOutcome::Cancelled => tracing::warn!(
            target: "scheduler",
            "job '{id}': cancelled (attempt {attempt})"
        ),
        RunOutcome::Stopped { reason } => tracing::error!(
            target: "scheduler",
            "job '{id}': stopped by a guard: {reason}"
        ),
        RunOutcome::Failure { error, .. } => match retry_at {
            Some(at) => tracing::warn!(
                target: "scheduler",
                "job '{id}': attempt {attempt} failed: {error}; retry {} of {} at {}",
                attempt,
                request.trigger.retries(),
                local(at)
            ),
            None => tracing::error!(
                target: "scheduler",
                "job '{id}': failed for good after {attempt} {} ({}): {error}",
                if attempt == 1 { "attempt" } else { "attempts" },
                why_no_retry(request, outcome)
            ),
        },
    }
}

/// Why no retry follows.
fn why_no_retry(request: &RunRequest, outcome: &RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Failure {
            retryable: false, ..
        } => "this kind of failure isn't retried",
        _ if request.trigger.retries() == 0 => "a run started by hand isn't retried",
        _ if request.attempt <= request.trigger.retries() => "everything is paused",
        _ => "no retries left",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launchdeck_core::jobs;

    fn runner(extra: &str) -> Runner {
        let text = format!("[[job]]\nid = \"j\"\nname = \"j\"\nkind = \"macro.script\"\n{extra}\n");
        let dir = std::env::temp_dir().display().to_string();
        Runner {
            jobs: jobs::parse(&text, "jobs.toml").expect("parses"),
            tokens: TokenValues {
                ld_drive: String::new(),
                ld_data: dir.clone(),
                ld_exe_dir: dir.clone(),
                userprofile: dir.clone(),
                desktop: dir.clone(),
            },
            data_root: dir,
            cancel: Cancel::new().expect("an event"),
        }
    }

    fn run(runner: &Runner) -> RunOutcome {
        runner.run(&RunRequest {
            run: 1,
            job_id: "j".into(),
            trigger: TriggerKind::Schedule,
            attempt: 1,
        })
    }

    fn cmd(command: &str, extra: &str) -> RunOutcome {
        run(&runner(&format!(
            "runtime = \"cmd\"\ncommand = '{command}'\n{extra}"
        )))
    }

    #[test]
    fn exit_codes_decide_success_failure_and_retry() {
        assert!(matches!(cmd("exit 0", ""), RunOutcome::Success { .. }));
        assert!(matches!(
            cmd("exit 3", ""),
            RunOutcome::Failure {
                retryable: true,
                ..
            }
        ));
        assert!(matches!(
            cmd("exit 3", "success_codes = [0, 3]"),
            RunOutcome::Success { .. }
        ));
        assert!(matches!(
            cmd("exit 7", "final_codes = [7]"),
            RunOutcome::Failure {
                retryable: false,
                ..
            }
        ));
        // An exit code written either way (docs/specs/runner.md §5.3).
        for listed in ["-1", "4294967295"] {
            assert!(
                matches!(
                    cmd("exit -1", &format!("success_codes = [{listed}]")),
                    RunOutcome::Success { .. }
                ),
                "{listed}"
            );
        }
    }

    #[test]
    fn a_command_keeps_its_own_quotes() {
        // cmd without `/s` would strip the first and the last quote.
        assert!(matches!(
            cmd(
                r#""%ComSpec%" /c if "a b"=="a b" (exit 0) else (exit 5)"#,
                ""
            ),
            RunOutcome::Success { .. }
        ));
    }

    #[test]
    fn a_timeout_is_retried_and_what_isnt_built_is_not() {
        assert!(matches!(
            cmd("ping -n 30 127.0.0.1", "timeout = \"1s\""),
            RunOutcome::Failure {
                retryable: true,
                ..
            }
        ));
        let python = run(&runner("runtime = \"python\"\nscript = 'x.py'"));
        assert!(
            matches!(&python, RunOutcome::Failure { retryable: false, error } if error.contains("FEAT-0028")),
            "{python:?}"
        );
    }

    #[test]
    fn a_false_condition_skips_and_a_cancel_starts_nothing() {
        let skipped = cmd(
            "exit 3",
            "conditions = { path_exists = '{LD_DATA}\\launchdeck-test-no-such-folder' }",
        );
        assert!(matches!(skipped, RunOutcome::Skipped { .. }), "{skipped:?}");
        let runner = runner("runtime = \"cmd\"\ncommand = 'exit 3'");
        runner.cancel.cancel();
        assert_eq!(run(&runner), RunOutcome::Cancelled);
    }
}
