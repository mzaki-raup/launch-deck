//! The job engine in the agent (docs/specs/scheduler.md §6, §9;
//! docs/specs/runner.md): starts the `scheduler` thread and the runner pool,
//! passes runs from one to the other and outcomes back, and logs what
//! happens.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crossbeam_channel::TrySendError;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use launchdeck_core::conditions::{self, Probe};
use launchdeck_core::config::RetrySettings;
use launchdeck_core::duration;
use launchdeck_core::history::{Attempt, End, History, Record, Recorder};
use launchdeck_core::jobs::{Job, Jobs, ScriptJob, Trigger, Window, Work};
use launchdeck_core::mount::Known;
use launchdeck_core::paths::TokenValues;
use launchdeck_core::runner::{self, Pool};
use launchdeck_core::runs::{
    DependencyState, Ended, NotStarted, RetryDelays, RunEvent, RunOutcome, RunRequest, TriggerKind,
};
use launchdeck_core::scheduler::{ClockMove, Event, Message, Scheduler, Startup, SystemClock};
use launchdeck_core::startup::Step;
use launchdeck_log::Redactor;
use launchdeck_macro::Lookup;
use launchdeck_platform_win::child::{
    self, Cancel, Captured, ChildEnd, ChildError, ChildOutput, ChildSpec, WindowMode,
};
use launchdeck_platform_win::elevated::{self, Elevated, ElevatedEnd};
use launchdeck_platform_win::system;
use secrecy::{ExposeSecret, SecretString};

use crate::mounts::Mounts;
use crate::shares::Shares;
use crate::vault_desk::{Refused, VaultDesk};

/// The scheduler and the runner pool. Dropping it cancels what is running
/// and stops both.
pub struct Scheduling {
    // Dropped in this order: the scheduler first, which closes the queue the
    // runners wait on.
    scheduler: Option<Scheduler>,
    pool: Option<Pool>,
    cancel: Arc<Cancel>,
    desk: Arc<VaultDesk>,
    // Dropped after both, so what they recorded last is written.
    _history: History,
}

/// What the run history gives the job engine (docs/specs/history.md).
pub struct HistoryPart {
    pub history: History,
    /// Since when each scheduled job's times count as missed.
    pub since: HashMap<String, Timestamp>,
    /// The volume each mount job mounted last.
    pub mounts: HashMap<String, Known>,
    pub redactor: Redactor,
    /// The startup jobs this start runs first (docs/specs/startup.md).
    pub startup: Startup,
    /// Where runs that failed for good go: the digest and the notices
    /// (docs/specs/notifications.md).
    pub failures: Arc<crate::notices::FailureFeed>,
}

impl Scheduling {
    pub fn start(
        jobs: Jobs,
        tokens: TokenValues,
        data_root: &Path,
        retry: RetrySettings,
        history: HistoryPart,
        desk: Arc<VaultDesk>,
        shares: Arc<Shares>,
    ) -> std::io::Result<Self> {
        let HistoryPart {
            history,
            since,
            mounts,
            redactor,
            startup,
            failures,
        } = history;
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
        let names: HashMap<String, (String, &'static str)> = jobs
            .jobs
            .iter()
            .map(|j| (j.id.clone(), (j.name.clone(), kind(j))))
            .collect();
        let recorder = history.recorder();
        let notice_redactor = redactor.clone();
        let on_event = move |event: Event| {
            log(&event);
            record_event(&event, &names, &recorder);
            journal_event(&event, &recorder);
            failure_event(&event, &names, &notice_redactor, &failures);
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
        };
        let scheduler = Scheduler::start_with_startup(
            &jobs,
            Arc::new(SystemClock),
            delays,
            &since,
            startup,
            on_event,
        )?;
        let cancel = Cancel::new()?;
        let lookup = Lookup::from_env(data_root);
        warn_about_interpreters(&jobs, &tokens, data_root, &lookup);
        let data_root = data_root.display().to_string();
        let runner = Runner {
            lookup,
            jobs,
            mounts: Mounts {
                desk: Arc::clone(&desk),
                known: Mutex::new(mounts),
                history: history.recorder(),
                cancel: Arc::clone(&cancel),
                tokens: tokens.clone(),
                data_root: data_root.clone(),
            },
            shares,
            tokens,
            data_root,
            cancel: Arc::clone(&cancel),
            history: history.recorder(),
            redactor,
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
            desk,
            _history: history,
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
        // A run waiting for the vault is let go too.
        self.desk.close();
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

    fn network_names(&self) -> Option<Vec<String>> {
        system::network_names()
    }
}

/// What a runner thread does with one attempt.
struct Runner {
    jobs: Jobs,
    tokens: TokenValues,
    data_root: String,
    cancel: Arc<Cancel>,
    history: Recorder,
    /// For what goes into the history, as the log redacts its own lines.
    redactor: Redactor,
    mounts: Mounts,
    shares: Arc<Shares>,
    /// Where interpreters are looked for.
    lookup: Lookup,
}

impl Runner {
    /// Runs one attempt and records it (docs/specs/history.md §4.1).
    fn run(&self, request: &RunRequest) -> RunOutcome {
        let found = self.jobs.jobs.iter().find(|j| j.id == request.job_id);
        let attempt = Attempt {
            job_id: request.job_id.clone(),
            job_name: found.map_or_else(|| request.job_id.clone(), |j| j.name.clone()),
            kind: found.map_or("script", kind),
            trigger: request.trigger,
            attempt: request.attempt,
        };
        let job = match found.map(|job| self.ready(job)) {
            Some(Ok(job)) => job,
            not_run => {
                let outcome = match not_run {
                    Some(Err(outcome)) => outcome,
                    _ => not_retried("the job is no longer in jobs.toml".into()),
                };
                self.history.record(Record::Whole {
                    attempt,
                    at: Timestamp::now(),
                    end: self.end(&outcome, None),
                });
                return outcome;
            }
        };
        self.history.record(Record::Started {
            key: request.run,
            attempt,
            at: Timestamp::now(),
        });
        tracing::info!(
            target: "scheduler",
            "job '{}' ({}): started ({}, attempt {})",
            job.id, job.name, request.trigger.name(), request.attempt
        );
        let (outcome, output) = match &job.work {
            Work::Script(script) => self.run_script(&job.id, script),
            // Nothing VeraCrypt writes is kept (docs/specs/mounts.md §7).
            Work::VeraCrypt(veracrypt) => (self.mounts.run(&job.id, veracrypt), None),
            Work::Share(share) => (self.shares.run(&job.id, share, &self.cancel), None),
        };
        self.history.record(Record::Ended {
            key: request.run,
            at: Timestamp::now(),
            end: self.end(&outcome, output),
        });
        outcome
    }

    /// The job with its paths expanded, or why this attempt doesn't run.
    fn ready(&self, job: &Job) -> Result<Job, RunOutcome> {
        if self.cancel.is_cancelled() {
            // Exit: what was still queued isn't started.
            return Err(RunOutcome::Cancelled);
        }
        let job = job.expanded(&self.tokens, &self.data_root);
        // Checked here, on a runner: a reachability check can take seconds.
        match conditions::first_unmet(&job.conditions, str::to_string, &Windows) {
            Some(reason) => Err(RunOutcome::Skipped { reason }),
            None => Ok(job),
        }
    }

    /// How the attempt ended, for the history: redacted like a log line.
    fn end(&self, outcome: &RunOutcome, output: Option<String>) -> End {
        let (summary, error) = match outcome {
            RunOutcome::Success { summary } | RunOutcome::Warning { summary } => {
                (Some(summary), None)
            }
            RunOutcome::Failure { error: why, .. }
            | RunOutcome::Skipped { reason: why }
            | RunOutcome::Blocked { reason: why }
            | RunOutcome::Stopped { reason: why } => (None, Some(why)),
            RunOutcome::Cancelled => (None, None),
        };
        let redact = |text: &String| self.redactor.apply(text);
        End {
            outcome: outcome.ended(),
            summary: summary.map(redact),
            error: error.map(redact),
            output: output.as_ref().map(redact),
        }
    }

    /// Runs a script job (docs/specs/scripts.md): finds its program, gets
    /// its vault values, and starts it through the child-process helper.
    fn run_script(&self, job_id: &str, script: &ScriptJob) -> (RunOutcome, Option<String>) {
        let command = match launchdeck_macro::command(script, &self.lookup) {
            Ok(command) => command,
            Err(e) => {
                return (
                    RunOutcome::Failure {
                        retryable: e.retryable(),
                        error: e.to_string(),
                    },
                    None,
                );
            }
        };
        let name = command
            .program
            .file_name()
            .unwrap_or(command.program.as_os_str())
            .to_string_lossy()
            .into_owned();
        if script.run_as_admin {
            return (self.run_elevated(job_id, script, &command, &name), None);
        }
        // The vault's values for its environment, and again for masking.
        let mut secrets = Vec::with_capacity(script.secret_env.len());
        for (variable, entry) in &script.secret_env {
            match self.mounts.desk.secret(entry) {
                Ok(value) => secrets.push((variable.into(), value)),
                Err(refused) => return (secret_refused(entry, refused), None),
            }
        }
        let values = masked_forms(secrets.iter().map(|(_, v)| v));

        let mut spec = ChildSpec::new(command.program);
        spec.args = command.args;
        spec.raw_args = command.raw_args.map(Into::into);
        spec.working_dir = command.working_dir;
        spec.env = script
            .env
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        spec.secret_env = secrets;
        spec.window = window_mode(script.window);
        if script.detach {
            return match child::start_detached(&spec) {
                Ok(pid) => {
                    tracing::info!(
                        target: "macro",
                        "job '{job_id}': started {name} as process {pid} and left it running (detach)"
                    );
                    (
                        RunOutcome::Success {
                            summary: format!("started {name} and left it running"),
                        },
                        None,
                    )
                }
                Err(e) => (not_retried(e.to_string()), None),
            };
        }
        spec.timeout = script.timeout;
        spec.cancel = Some(Arc::clone(&self.cancel));
        tracing::info!(target: "macro", "job '{job_id}': starting {name}");
        let started = Instant::now();
        let out = match child::run(&spec) {
            Ok(out) => out,
            // The helper's errors name the program only (DESIGN §9.1).
            Err(e @ ChildError::Start { .. }) => return (not_retried(e.to_string()), None),
            Err(e) => {
                return (
                    RunOutcome::Failure {
                        retryable: true,
                        error: e.to_string(),
                    },
                    None,
                );
            }
        };
        let took = started.elapsed().as_millis();
        let outcome = match out.end {
            ChildEnd::Exited(code) => {
                tracing::info!(
                    target: "macro",
                    "job '{job_id}': {name} exited with code {code} after {took} ms"
                );
                exit_outcome(script, code)
            }
            ChildEnd::TimedOut => {
                let timeout = script.timeout.map(duration::show).unwrap_or_default();
                tracing::warn!(
                    target: "macro",
                    "job '{job_id}': {name} was stopped after its timeout of {timeout}"
                );
                RunOutcome::Failure {
                    // Question 37: a hang is often a network or a lock.
                    retryable: true,
                    error: format!("it was stopped after its timeout of {timeout}"),
                }
            }
            ChildEnd::Cancelled => {
                // Exit: the scheduler has stopped and won't log it.
                tracing::warn!(
                    target: "scheduler",
                    "job '{job_id}': its script was stopped and the run cancelled: Launch Deck is exiting"
                );
                RunOutcome::Cancelled
            }
        };
        // A script may print what it was given: no vault value is kept.
        let output = output_text(&out, &values);
        for line in output.iter().flat_map(|text| text.lines()) {
            tracing::info!(target: "macro", "job '{job_id}': | {line}");
        }
        (outcome, output)
    }

    /// "Run as admin" (§4.6): Windows' `runas`, with its UAC prompt. No
    /// output, and Launch Deck can't stop what it started.
    fn run_elevated(
        &self,
        job_id: &str,
        script: &ScriptJob,
        command: &launchdeck_macro::Command,
        name: &str,
    ) -> RunOutcome {
        let parameters = match &command.raw_args {
            Some(raw) => raw.clone(),
            // Windows hands a batch file's line to cmd as it is, whatever
            // runtime the job names: an `exe` job may point at a `.cmd`.
            None if is_batch(&command.program)
                && command
                    .args
                    .iter()
                    .any(|a| launchdeck_macro::unsafe_for_cmd(&a.to_string_lossy())) =>
            {
                return not_retried(
                    "an argument holds a character cmd.exe reads as a command (one of \" & | < > ^ % !), which a batch file run as admin can't be given safely. Remove it, or call the batch file from a PowerShell script.".into(),
                );
            }
            None => launchdeck_macro::command_line(&command.args),
        };
        tracing::info!(
            target: "macro",
            "job '{job_id}': asking Windows to start {name} as admin (a UAC prompt)"
        );
        let started = Instant::now();
        let end = elevated::run(&Elevated {
            program: &command.program,
            parameters: &parameters,
            working_dir: command.working_dir.as_deref(),
            window: window_mode(script.window),
            timeout: script.timeout,
            cancel: Some(&self.cancel),
        });
        let took = started.elapsed().as_millis();
        match end {
            Ok(ElevatedEnd::Exited(code)) => {
                tracing::info!(
                    target: "macro",
                    "job '{job_id}': {name} (as admin) exited with code {code} after {took} ms"
                );
                exit_outcome(script, code)
            }
            Ok(ElevatedEnd::Declined) => {
                tracing::warn!(target: "macro", "job '{job_id}': the UAC prompt was declined");
                not_retried("the UAC prompt was declined, so the script didn't run".into())
            }
            Ok(ElevatedEnd::StillRunning) => {
                let timeout = script.timeout.map(duration::show).unwrap_or_default();
                tracing::error!(
                    target: "macro",
                    "job '{job_id}': {name} (as admin) is still running after its timeout of {timeout} and can't be stopped from here"
                );
                // Not retried: a retry would start a second one beside it.
                not_retried(format!(
                    "it was still running after its timeout of {timeout}. Launch Deck can't stop a program that runs as admin, so it was left running; end it in Task Manager if it hangs."
                ))
            }
            Ok(ElevatedEnd::Cancelled) => {
                tracing::warn!(
                    target: "scheduler",
                    "job '{job_id}': the run was cancelled: Launch Deck is exiting. What runs as admin was left running."
                );
                RunOutcome::Cancelled
            }
            Err(e @ ChildError::Start { .. }) => not_retried(e.to_string()),
            Err(e) => RunOutcome::Failure {
                retryable: true,
                error: e.to_string(),
            },
        }
    }
}

/// At start: says which enabled script jobs have no interpreter now, so
/// it isn't first heard of when the job is due. The run looks again.
fn warn_about_interpreters(jobs: &Jobs, tokens: &TokenValues, data_root: &Path, lookup: &Lookup) {
    let root = data_root.display().to_string();
    for job in jobs.jobs.iter().filter(|j| j.enabled) {
        let job = job.expanded(tokens, &root);
        if let Work::Script(script) = &job.work
            && let Err(e) = launchdeck_macro::interpreter(script, lookup)
        {
            tracing::warn!(target: "macro", "job '{}' can't run as things are: {e}", job.id);
        }
    }
}

/// Whether Windows runs `program` with `cmd.exe`.
fn is_batch(program: &Path) -> bool {
    program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

fn window_mode(window: Window) -> WindowMode {
    match window {
        Window::Hidden => WindowMode::Hidden,
        Window::Visible => WindowMode::Visible,
        Window::Minimized => WindowMode::Minimized,
    }
}

/// Every way a run's vault values can read in its captured output: as they
/// are, and as a code page shows them. Longest first, so that a value that
/// starts with another is replaced whole.
fn masked_forms<'a>(values: impl Iterator<Item = &'a SecretString>) -> Vec<SecretString> {
    let mut forms = Vec::new();
    for value in values {
        if value.expose_secret().is_empty() {
            continue;
        }
        forms.extend(child::as_printed(value));
        forms.push(value.clone());
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.expose_secret().len()));
    forms
}

/// One stream's text with every vault value the script was given replaced
/// by `***`. Where the start was cut, the cut may have gone through a
/// value, so the end of one at the very start goes too.
fn mask(stream: &Captured, forms: &[SecretString]) -> String {
    let mut text = stream.text.clone();
    for form in forms {
        text = text.replace(form.expose_secret(), "***");
    }
    if stream.truncated {
        let cut = forms
            .iter()
            .flat_map(|form| {
                let form = form.expose_secret();
                form.char_indices().skip(1).map(move |(at, _)| &form[at..])
            })
            .filter(|end| text.starts_with(end))
            .map(str::len)
            .max();
        if let Some(cut) = cut {
            text.replace_range(..cut, "***");
        }
    }
    text
}

/// A script's vault value couldn't be had (§4.5, as for a mount).
fn secret_refused(entry: &str, refused: Refused) -> RunOutcome {
    match refused {
        Refused::Locked => RunOutcome::Blocked {
            reason: "the vault is locked. Unlock it from the tray, then run the job again.".into(),
        },
        Refused::Closed => RunOutcome::Cancelled,
        Refused::NoVault => not_retried(format!(
            "the vault doesn't exist yet, so there is no value '{entry}' for this script."
        )),
        Refused::NoEntry => not_retried(format!("the vault has no entry '{entry}'.")),
        Refused::NotASecret | Refused::NotAContainer => not_retried(format!(
            "the vault entry '{entry}' isn't a generic_secret, so it has no value to give a script."
        )),
    }
}

/// `mount`, `share` or `script`: the job's kind in the history.
fn kind(job: &Job) -> &'static str {
    match job.work {
        Work::VeraCrypt(_) => "mount",
        Work::Share(_) => "share",
        Work::Script(_) => "script",
    }
}

/// What a script wrote, for the history: stdout, then stderr under its own
/// line, with no vault value in it. `None` when it wrote nothing.
fn output_text(out: &ChildOutput, forms: &[SecretString]) -> Option<String> {
    const CUT: &str = "[the start of this output was not kept]\n";
    let mut text = String::new();
    for (stream, heading) in [(&out.stdout, ""), (&out.stderr, "--- stderr ---\n")] {
        if stream.text.is_empty() {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(heading);
        if stream.truncated {
            text.push_str(CUT);
        }
        text.push_str(&mask(stream, forms));
    }
    (!text.is_empty()).then_some(text)
}

/// A run that failed for good goes to the digest and the notices
/// (docs/specs/notifications.md §4.1), its error redacted as the history
/// stores it: Windows keeps a toast in its notification centre.
fn failure_event(
    event: &Event,
    names: &HashMap<String, (String, &'static str)>,
    redactor: &Redactor,
    to: &crate::notices::FailureFeed,
) {
    let Event::Run(RunEvent::Ended {
        request,
        outcome,
        retry_at: None,
    }) = event
    else {
        return;
    };
    let error = match outcome {
        RunOutcome::Failure { error, .. } => error.clone(),
        RunOutcome::Stopped { reason } => format!("stopped by a guard: {reason}"),
        _ => return,
    };
    let (name, kind) = names
        .get(&request.job_id)
        .map_or((request.job_id.as_str(), "job"), |(n, k)| (n.as_str(), *k));
    to.push(crate::notices::Failure {
        run: launchdeck_core::notify::FailedRun {
            job_id: request.job_id.clone(),
            job_name: name.to_string(),
            kind: kind.to_string(),
            ended_at: Timestamp::now(),
            attempts: request.attempt,
        },
        error: redactor.apply(&error),
    });
}

/// The scheduler's own rows: a run a dependency blocked, and a missed time
/// that was let go.
fn record_event(event: &Event, names: &HashMap<String, (String, &'static str)>, to: &Recorder) {
    match event {
        Event::Run(RunEvent::Blocked {
            job_id,
            trigger,
            dependency,
            state,
        }) => {
            let (name, kind) = names
                .get(job_id)
                .cloned()
                .unwrap_or_else(|| (job_id.clone(), "script"));
            to.record(Record::Whole {
                attempt: Attempt {
                    job_id: job_id.clone(),
                    job_name: name,
                    kind,
                    trigger: *trigger,
                    attempt: 1,
                },
                at: Timestamp::now(),
                end: End {
                    outcome: Ended::Blocked,
                    summary: None,
                    error: Some(format!(
                        "job '{dependency}', which it depends on, {}",
                        dependency_text(*state)
                    )),
                    output: None,
                },
            });
        }
        Event::MissedSkipped { job_id, .. } => to.record(Record::Settled {
            job_id: job_id.clone(),
            at: Timestamp::now(),
        }),
        _ => {}
    }
}

/// How far a startup job got, for the startup journal (§5).
fn journal_event(event: &Event, to: &Recorder) {
    if let Some((job_id, state)) = journal_step(event) {
        to.record(Record::Startup {
            job_id: job_id.to_string(),
            state,
            at: Timestamp::now(),
        });
    }
}

fn journal_step(event: &Event) -> Option<(&str, Step)> {
    match event {
        Event::Run(RunEvent::Start(request)) if request.trigger == TriggerKind::AtStartup => {
            Some((&request.job_id, Step::Running))
        }
        Event::Run(RunEvent::Ended {
            request,
            outcome,
            retry_at: None,
        }) if request.trigger == TriggerKind::AtStartup => {
            let state = match outcome {
                // Exit: the journal is closed; a crash: it runs again.
                RunOutcome::Cancelled => return None,
                RunOutcome::Failure { .. }
                | RunOutcome::Blocked { .. }
                | RunOutcome::Stopped { .. } => Step::Failed,
                RunOutcome::Skipped { .. } => Step::Skipped,
                RunOutcome::Success { .. } | RunOutcome::Warning { .. } => Step::Done,
            };
            Some((&request.job_id, state))
        }
        Event::Run(RunEvent::Blocked {
            job_id,
            trigger: TriggerKind::AtStartup,
            ..
        }) => Some((job_id, Step::Failed)),
        _ => None,
    }
}

fn dependency_text(state: DependencyState) -> String {
    match state {
        DependencyState::Disabled => "is disabled".to_string(),
        DependencyState::NeverRan => "hasn't run since Launch Deck started".to_string(),
        DependencyState::Last(ended) => format!("ended its latest run as {}", ended.name()),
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
        Event::StartupOver => tracing::info!(
            target: "scheduler",
            "the startup sequence is over: every startup job has ended"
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
            dependency_text(*state)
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
        RunOutcome::Blocked { reason } => tracing::error!(
            target: "scheduler",
            "job '{id}': blocked: {reason}"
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
    use launchdeck_core::history::{Db, Row};
    use launchdeck_core::jobs;

    use crate::vault_desk::{Given, Want};

    /// A runner with a run history of its own in a temporary folder.
    struct Fixture {
        runner: Runner,
        history: History,
        state: tempfile::TempDir,
    }

    impl Fixture {
        /// Stops the history thread and reads what it wrote.
        fn rows(self) -> Vec<Row> {
            let Self {
                runner,
                history,
                state,
            } = self;
            drop(runner);
            drop(history);
            let db = Db::open(state.path()).expect("opens").db;
            db.rows().expect("reads")
        }
    }

    fn runner(extra: &str) -> Fixture {
        let text =
            format!("[[job]]\nid = \"j\"\nname = \"The job\"\nkind = \"macro.script\"\n{extra}\n");
        let dir = std::env::temp_dir().display().to_string();
        let state = tempfile::tempdir().expect("temp dir");
        let now = Timestamp::now();
        let db = Db::open(state.path()).expect("opens").db;
        let history =
            History::start(db, 90, now, |e, lost| panic!("{lost} lost: {e}")).expect("starts");
        let runner = Runner {
            history: history.recorder(),
            redactor: Redactor::new(true, Some(state.path()), None, None),
            jobs: jobs::parse(&text, "jobs.toml").expect("parses"),
            tokens: TokenValues {
                ld_drive: String::new(),
                ld_data: dir.clone(),
                ld_exe_dir: dir.clone(),
                userprofile: dir.clone(),
                desktop: dir.clone(),
            },
            data_root: dir.clone(),
            cancel: Cancel::new().expect("an event"),
            shares: Arc::default(),
            lookup: Lookup::from_env(state.path()),
            mounts: Mounts {
                desk: Arc::new(VaultDesk::default()),
                known: Mutex::new(HashMap::new()),
                history: history.recorder(),
                cancel: Cancel::new().expect("an event"),
                tokens: TokenValues {
                    ld_drive: String::new(),
                    ld_data: dir.clone(),
                    ld_exe_dir: dir.clone(),
                    userprofile: dir.clone(),
                    desktop: dir.clone(),
                },
                data_root: dir,
            },
        };
        Fixture {
            runner,
            history,
            state,
        }
    }

    fn run(fixture: &Fixture) -> RunOutcome {
        fixture.runner.run(&RunRequest {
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
    fn a_timeout_is_retried() {
        assert!(matches!(
            cmd("ping -n 30 127.0.0.1", "timeout = \"1s\""),
            RunOutcome::Failure {
                retryable: true,
                ..
            }
        ));
    }

    /// A runner whose job runs `name`, a file with `text` in the fixture's
    /// folder, with `extra` after it.
    fn script(runtime: &str, name: &str, text: &str, extra: &str) -> Fixture {
        let mut fixture = runner(&format!("runtime = \"{runtime}\"\nscript = 'x'\n{extra}"));
        let file = fixture.state.path().join(name);
        std::fs::write(&file, text).expect("writes the script");
        let Work::Script(script) = &mut fixture.runner.jobs.jobs[0].work else {
            panic!("a script job");
        };
        script.script = Some(file.display().to_string());
        fixture
    }

    fn output(fixture: Fixture) -> String {
        let rows = fixture.rows();
        rows[0].output.clone().unwrap_or_default()
    }

    #[test]
    fn a_batch_file_gets_its_arguments_and_runs_in_its_own_folder() {
        let fixture = script(
            "batch",
            "go.bat",
            "@echo off\r\necho first=%~1 second=%~2\r\ncd\r\nexit /b 4\r\n",
            "args = [\"one\", \"two words\"]\nsuccess_codes = [4]",
        );
        let outcome = run(&fixture);
        assert!(matches!(outcome, RunOutcome::Success { .. }), "{outcome:?}");
        let output = output(fixture);
        assert!(output.contains("first=one second=two words"), "{output}");
        // Its folder, which the history shows as the data folder it is in.
        assert!(
            output.lines().any(|l| l.trim_end().ends_with("<data>")),
            "{output}"
        );
    }

    #[test]
    fn a_batch_file_is_never_given_an_argument_cmd_would_run() {
        let dir = tempfile::tempdir().expect("temp dir");
        let marker = dir.path().join("injected.txt");
        let fixture = script(
            "batch",
            "go.bat",
            "@echo %1\r\n",
            &format!("args = ['\" & echo x> \"{}\" & rem \"']", marker.display()),
        );
        let _ = run(&fixture);
        assert!(!marker.exists(), "the argument ran as a command");
    }

    #[test]
    fn windows_powershell_runs_a_script_with_arguments() {
        let fixture = script(
            "powershell",
            "a.ps1",
            "Write-Output \"got $($args[0])|$($args[1])\"\r\nexit 0\r\n",
            "args = [\"one\", \"two words\"]",
        );
        let outcome = run(&fixture);
        assert!(matches!(outcome, RunOutcome::Success { .. }), "{outcome:?}");
        let output = output(fixture);
        assert!(output.contains("got one|two words"), "{output}");
    }

    #[test]
    fn a_missing_interpreter_isnt_retried_and_a_missing_script_is() {
        let mut gone = script("python", "a.py", "", "");
        let Work::Script(s) = &mut gone.runner.jobs.jobs[0].work else {
            panic!("a script job");
        };
        s.interpreter = Some(r"C:\launchdeck-test-no-such-folder\python.exe".into());
        let outcome = run(&gone);
        assert!(
            matches!(&outcome, RunOutcome::Failure { retryable: false, error } if error.contains("doesn't exist. Check interpreter in the job")),
            "{outcome:?}"
        );

        let no_script = runner("runtime = \"powershell\"\nscript = 'launchdeck-test-no-such.ps1'");
        let outcome = run(&no_script);
        assert!(
            matches!(&outcome, RunOutcome::Failure { retryable: true, error } if error.contains("launchdeck-test-no-such.ps1 doesn't exist")),
            "{outcome:?}"
        );
    }

    /// Runs the job while a thread plays the UI thread at the vault desk.
    fn run_with_vault(
        fixture: &Fixture,
        reply: &(dyn Fn(&str) -> Result<Given, Refused> + Sync),
    ) -> RunOutcome {
        let done = std::sync::atomic::AtomicBool::new(false);
        let desk = &fixture.runner.mounts.desk;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    for waiting in desk.waiting() {
                        assert_eq!(waiting.want, Want::Secret);
                        desk.reply(waiting.ticket, reply(&waiting.entry));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            });
            let outcome = run(fixture);
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            outcome
        })
    }

    #[test]
    fn a_vault_value_reaches_the_script_and_never_the_history() {
        const VALUE: &str = "test-password-script-token";
        let fixture = runner(
            "runtime = \"cmd\"\ncommand = 'echo token is %LD_TOKEN% and plain is %LD_PLAIN%'\nenv = { LD_PLAIN = \"visible\" }\nsecret_env = { LD_TOKEN = \"api-token\" }",
        );
        let outcome = run_with_vault(&fixture, &|entry| {
            assert_eq!(entry, "api-token");
            Ok(Given::Secret(SecretString::from(VALUE)))
        });
        assert!(matches!(outcome, RunOutcome::Success { .. }), "{outcome:?}");
        // The agent's own environment was not touched.
        assert!(std::env::var_os("LD_TOKEN").is_none());
        let output = output(fixture);
        // It got the value (cmd would have printed the name otherwise).
        // No output in the message: a failure would print the value.
        assert!(
            output.trim() == "token is *** and plain is visible",
            "the value wasn't masked, or didn't arrive"
        );
    }

    #[test]
    fn a_locked_vault_blocks_a_script_that_needs_a_value() {
        let fixture = runner(
            "runtime = \"cmd\"\ncommand = 'exit 0'\nsecret_env = { LD_TOKEN = \"api-token\" }",
        );
        for (refused, says) in [
            (Refused::NoEntry, "the vault has no entry 'api-token'"),
            (Refused::NotASecret, "isn't a generic_secret"),
            (Refused::NoVault, "the vault doesn't exist yet"),
        ] {
            let outcome = run_with_vault(&fixture, &move |_| Err(refused));
            assert!(
                matches!(&outcome, RunOutcome::Failure { retryable: false, error } if error.contains(says)),
                "{outcome:?}"
            );
        }
        let outcome = run_with_vault(&fixture, &|_| Err(Refused::Locked));
        assert!(
            matches!(&outcome, RunOutcome::Blocked { reason } if reason.starts_with("the vault is locked")),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_detached_program_is_started_and_not_waited_for() {
        let dir = tempfile::tempdir().expect("temp dir");
        let marker = dir.path().join("ran.txt");
        let mut fixture = runner("runtime = \"cmd\"\ncommand = 'exit 0'\ndetach = true");
        let Work::Script(s) = &mut fixture.runner.jobs.jobs[0].work else {
            panic!("a script job");
        };
        s.command = Some(format!(
            "ping -n 3 127.0.0.1 >nul & echo done> \"{}\"",
            marker.display()
        ));
        let outcome = run(&fixture);
        // The run didn't wait: the program is still at its two seconds.
        assert!(!marker.exists());
        assert_eq!(
            outcome,
            RunOutcome::Success {
                summary: "started cmd.exe and left it running".into()
            }
        );
        // The run is over, and the runner gone; the program goes on.
        drop(fixture);
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(marker.exists(), "it was stopped with the run");
    }

    #[test]
    #[ignore = "needs Python, Node.js, Java and PowerShell 7 installed"]
    fn the_runtimes_that_have_to_be_installed_each_run_a_script() {
        for (runtime, name, text) in [
            (
                "python",
                "a.py",
                "import sys\nprint('python got', sys.argv[1])\n",
            ),
            (
                "node",
                "a.js",
                "console.log('node got', process.argv[2]);\n",
            ),
            (
                "pwsh",
                "a.ps1",
                "Write-Output \"pwsh got $($args[0]) on $($PSVersionTable.PSVersion.Major)\"\n",
            ),
            (
                "java",
                "A.java",
                "public class A { public static void main(String[] a) { System.out.println(\"java got \" + a[0]); } }\n",
            ),
        ] {
            let fixture = script(runtime, name, text, "args = [\"two words\"]");
            let outcome = run(&fixture);
            assert!(
                matches!(outcome, RunOutcome::Success { .. }),
                "{runtime}: {outcome:?}"
            );
            let output = output(fixture);
            assert!(
                output.contains(&format!("{runtime} got two words")),
                "{runtime}: {output}"
            );
        }
    }

    fn captured(text: &str, truncated: bool) -> Captured {
        Captured {
            text: text.into(),
            truncated,
        }
    }

    #[test]
    fn masking_takes_every_given_value_out() {
        let values = [
            SecretString::from("test-password-a"),
            SecretString::from(""),
            SecretString::from("b+c"),
        ];
        let forms = masked_forms(values.iter());
        assert_eq!(
            mask(
                &captured("x test-password-a y b+c z test-password-a", false),
                &forms
            ),
            "x *** y *** z ***"
        );
        assert_eq!(mask(&captured("nothing", false), &[]), "nothing");
    }

    #[test]
    fn a_value_that_starts_with_another_is_masked_whole() {
        let values = [
            SecretString::from("test-password"),
            SecretString::from("test-password-longer"),
        ];
        let forms = masked_forms(values.iter());
        assert_eq!(
            mask(
                &captured("a test-password-longer b test-password c", false),
                &forms
            ),
            "a *** b *** c"
        );
    }

    #[test]
    fn the_end_of_a_value_at_a_cut_start_is_masked_too() {
        let values = [SecretString::from("test-password-token")];
        let forms = masked_forms(values.iter());
        // The kept 64 KiB began in the middle of the value.
        assert_eq!(
            mask(
                &captured("word-token\nnext test-password-token", true),
                &forms
            ),
            "***\nnext ***"
        );
        // Not cut: the same text is somebody else's words.
        assert_eq!(
            mask(&captured("word-token\n", false), &forms),
            "word-token\n"
        );
    }

    #[test]
    fn a_batch_file_run_as_admin_is_known_by_its_extension() {
        assert!(is_batch(Path::new(r"C:\t\go.CMD")));
        assert!(is_batch(Path::new(r"C:\t\go.bat")));
        assert!(!is_batch(Path::new(r"C:\t\go.exe")));
        assert!(!is_batch(Path::new(r"C:\t\go")));
    }

    #[test]
    fn a_false_condition_skips_and_a_cancel_starts_nothing() {
        let skipped = cmd(
            "exit 3",
            "conditions = { path_exists = '{LD_DATA}\\launchdeck-test-no-such-folder' }",
        );
        assert!(matches!(skipped, RunOutcome::Skipped { .. }), "{skipped:?}");
        let fixture = runner("runtime = \"cmd\"\ncommand = 'exit 3'");
        fixture.runner.cancel.cancel();
        assert_eq!(run(&fixture), RunOutcome::Cancelled);
        // Never started, so one whole row.
        let rows = fixture.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome.as_deref(), Some("cancelled"));
        assert_eq!(rows[0].ended_at, Some(rows[0].started_at));
    }

    #[test]
    fn a_run_is_a_row_with_its_output_redacted() {
        // The script prints the data folder's path, as a script well might.
        let mut fixture = runner("runtime = \"cmd\"\ncommand = 'exit 0'");
        let folder = fixture.state.path().display().to_string();
        let Work::Script(script) = &mut fixture.runner.jobs.jobs[0].work else {
            panic!("a script job");
        };
        script.command = Some(format!(r"echo out {folder}\x.txt& echo err 1>&2& exit 3"));
        let outcome = run(&fixture);
        assert!(matches!(outcome, RunOutcome::Failure { .. }), "{outcome:?}");
        let rows = fixture.rows();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(
            (
                row.job_id.as_str(),
                row.job_name.as_str(),
                row.kind.as_str()
            ),
            ("j", "The job", "script")
        );
        assert_eq!((row.trigger.as_str(), row.attempt), ("schedule", 1));
        assert_eq!(row.outcome.as_deref(), Some("failure"));
        assert_eq!(row.error.as_deref(), Some("exit code 3"));
        assert!(row.ended_at.is_some_and(|end| end >= row.started_at));
        let output = row.output.as_deref().expect("it wrote something");
        assert!(output.contains(r"out <data>\x.txt"), "{output}");
        assert!(output.contains("--- stderr ---\nerr"), "{output}");
        assert!(!output.contains(&folder), "{output}");
    }

    #[test]
    fn a_skipped_run_is_one_row_with_its_reason() {
        let fixture = runner(
            "runtime = \"cmd\"\ncommand = 'exit 0'\nconditions = { path_exists = '{LD_DATA}\\launchdeck-test-no-such-folder' }",
        );
        assert!(matches!(run(&fixture), RunOutcome::Skipped { .. }));
        let rows = fixture.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome.as_deref(), Some("skipped"));
        assert!(rows[0].error.is_some());
        assert_eq!(rows[0].output, None);
    }

    #[test]
    fn the_journal_gets_each_step_of_a_startup_job_and_of_no_other() {
        let request = |trigger| RunRequest {
            run: 1,
            job_id: "j".into(),
            trigger,
            attempt: 1,
        };
        let ended = |trigger, outcome, retry_at| {
            Event::Run(RunEvent::Ended {
                request: request(trigger),
                outcome,
                retry_at,
            })
        };
        let startup = TriggerKind::AtStartup;
        let failure = || RunOutcome::Failure {
            retryable: true,
            error: String::new(),
        };
        assert_eq!(
            journal_step(&Event::Run(RunEvent::Start(request(startup)))),
            Some(("j", Step::Running))
        );
        for (outcome, step) in [
            (
                RunOutcome::Success {
                    summary: String::new(),
                },
                Some(Step::Done),
            ),
            (
                RunOutcome::Warning {
                    summary: String::new(),
                },
                Some(Step::Done),
            ),
            // Had its turn, but satisfies no dependency after a restart.
            (
                RunOutcome::Skipped {
                    reason: String::new(),
                },
                Some(Step::Skipped),
            ),
            (failure(), Some(Step::Failed)),
            (
                RunOutcome::Blocked {
                    reason: String::new(),
                },
                Some(Step::Failed),
            ),
            (
                RunOutcome::Stopped {
                    reason: String::new(),
                },
                Some(Step::Failed),
            ),
            // Exit: it keeps its state.
            (RunOutcome::Cancelled, None),
        ] {
            assert_eq!(
                journal_step(&ended(startup, outcome.clone(), None)),
                step.map(|s| ("j", s)),
                "{outcome:?}"
            );
        }
        // A retry is to come: still running.
        assert_eq!(
            journal_step(&ended(startup, failure(), Some(Timestamp::now()))),
            None
        );
        // Another trigger's run of the same job is not the sequence's.
        assert_eq!(
            journal_step(&Event::Run(RunEvent::Start(request(TriggerKind::Manual)))),
            None
        );
        assert_eq!(
            journal_step(&ended(TriggerKind::Schedule, failure(), None)),
            None
        );
    }
}
