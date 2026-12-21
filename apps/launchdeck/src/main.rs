// A release build is a GUI-subsystem exe, so no console window opens behind
// the tray icon; a debug build keeps its console (FEAT-0001).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod mounts;
mod notices;
mod scheduling;
mod shares;
mod startup;
mod supervising;
mod vault_add;
mod vault_desk;
mod vault_ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context as _, bail};
use launchdeck_core::config::{self, Config, LogLevel, Theme};
use launchdeck_core::data_dir::{self, DataDir};
use launchdeck_core::history::{self, Db, History};
use launchdeck_core::jobs::Trigger;
use launchdeck_core::jobs::{self, Jobs, Work};
use launchdeck_core::paths;
use launchdeck_core::scheduler::ClockMove;
use launchdeck_log::crash::{self, CrashContext};
use launchdeck_log::{Category, LogConfig, LogHandle, Redactor};
use launchdeck_platform_win::theme::{self, ThemeChoice};
use launchdeck_platform_win::tray::{self, TrayOptions, UiEvent};
use launchdeck_platform_win::watch::Heartbeat;
use tracing_subscriber::filter::LevelFilter;
use vault_ui::{LockReason, VaultUi};

use cli::Mode;

const TITLE: &str = "Launch Deck";

fn main() -> ExitCode {
    let parsed = cli::parse(std::env::args().skip(1));
    let cli = match parsed {
        Ok(cli) => cli,
        Err(e) => {
            let text = format!("{e}\n\n{}", cli::USAGE);
            if launchdeck_platform_win::attach_parent_console() {
                eprintln!("{text}");
            } else {
                launchdeck_platform_win::show_error(TITLE, &text);
            }
            return ExitCode::from(2);
        }
    };
    match cli.mode {
        Mode::Version => {
            launchdeck_platform_win::attach_parent_console();
            println!("launchdeck {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Mode::Help => {
            launchdeck_platform_win::attach_parent_console();
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Mode::SelfTest => {
            launchdeck_platform_win::attach_parent_console();
            self_test(cli.data_dir)
        }
        Mode::VaultAdd => vault_add(),
        Mode::Default => supervising::run(cli.data_dir, false, cli.safe_mode),
        Mode::Autostart => supervising::run(cli.data_dir, true, cli.safe_mode),
        Mode::Agent => agent(AgentArgs {
            data_dir: cli.data_dir,
            safe_mode: cli.safe_mode,
            heartbeat: cli.heartbeat,
            restarted: cli.restarted,
        }),
        #[cfg(debug_assertions)]
        Mode::DebugPanic => debug_panic(cli.data_dir),
    }
}

/// Everything a run needs before it does anything.
struct Started {
    dd: DataDir,
    log: LogHandle,
    config: Config,
    exe: PathBuf,
    jobs: Jobs,
}

/// What Exit does once every run has stopped, and what the end of the
/// Windows session does too (docs/specs/startup.md §4.4). Once.
struct Leaving {
    dismount: bool,
    portable_veracrypt: Option<String>,
    shares: std::sync::Arc<shares::Shares>,
    state_dir: PathBuf,
    done: std::cell::Cell<bool>,
}

impl Leaving {
    /// Leaving safe mode: the normal agent goes on from here, so nothing is
    /// dismounted and the journal stays as it is.
    fn skip(&self) {
        self.done.set(true);
    }

    fn leave(&self) {
        if self.done.replace(true) {
            return;
        }
        if self.dismount {
            mounts::dismount_all(self.portable_veracrypt.as_deref());
            // After the volumes: a container file may be on a share.
            self.shares.disconnect_ours();
        }
        startup::close(&self.state_dir);
    }
}

/// How the agent was started.
struct AgentArgs {
    data_dir: Option<PathBuf>,
    safe_mode: bool,
    /// The supervisor's pipe, when a supervisor started it.
    heartbeat: Option<String>,
    /// The supervisor started it again after a problem.
    restarted: bool,
}

/// Tells the supervisor, if there is one, that the agent ends on purpose:
/// on every way out of `agent` but a panic, which is a crash.
struct Farewell(Option<Heartbeat>);

impl Farewell {
    /// A beat between slow steps of the start, before the tray's timer runs
    /// (a failure shows later, as `SupervisorGone`).
    fn beat(&mut self) {
        if let Some(heartbeat) = &mut self.0 {
            heartbeat.beat();
        }
    }

    /// Says it now: before an error box, which may stay up for longer than
    /// the supervisor waits for a heartbeat.
    fn say(&mut self) {
        if let Some(heartbeat) = self.0.take() {
            heartbeat.last(launchdeck_supervisor::wire::STOPPING);
        }
    }
}

impl Drop for Farewell {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.say();
        }
    }
}

/// `--vault-add`: asks the running agent to open its add-entry window, so no
/// secret crosses processes (FEAT-0033, Q19).
fn vault_add() -> ExitCode {
    if launchdeck_platform_win::tray::hand_over_vault_add() {
        return ExitCode::SUCCESS;
    }
    let text = "Launch Deck isn't running. Start it, then run --vault-add again.";
    if launchdeck_platform_win::attach_parent_console() {
        eprintln!("{text}");
    } else {
        launchdeck_platform_win::show_error(TITLE, text);
    }
    ExitCode::FAILURE
}

/// The agent: it sits in the tray until Exit (DESIGN §3, §5.5).
fn agent(args: AgentArgs) -> ExitCode {
    let report = |farewell: &mut Farewell, text: &str| {
        farewell.say();
        if launchdeck_platform_win::attach_parent_console() {
            eprintln!("{text}");
        } else {
            launchdeck_platform_win::show_error(TITLE, text);
        }
    };
    let AgentArgs {
        data_dir: data_dir_arg,
        safe_mode,
        heartbeat,
        restarted,
    } = args;
    let supervised = heartbeat.is_some();
    // First, so that every way out below says it was on purpose.
    let mut farewell = match heartbeat {
        None => Farewell(None),
        Some(name) => match Heartbeat::connect(&name, launchdeck_supervisor::wire::BEAT) {
            Ok(h) => Farewell(Some(h)),
            Err(e) => {
                report(
                    &mut Farewell(None),
                    &format!("Launch Deck couldn't reach its supervisor: {e}"),
                );
                return ExitCode::FAILURE;
            }
        },
    };
    // One instance per session: a second launch hands over and exits. A
    // supervisor holds the mutex for the agent it started.
    let instance = if supervised {
        None
    } else {
        match launchdeck_platform_win::claim_single_instance(
            launchdeck_platform_win::INSTANCE_MUTEX,
        ) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                launchdeck_platform_win::tray::hand_over_to_running_instance();
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                report(
                    &mut farewell,
                    &format!("Launch Deck couldn't check for a running copy: {e}"),
                );
                return ExitCode::FAILURE;
            }
        }
    };
    // As the Run value must name it: whole, since Windows starts it elsewhere.
    let named_data_dir = data_dir_arg
        .as_deref()
        .map(|dir| std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()));
    let mut started = match start(data_dir_arg) {
        Ok(s) => s,
        Err(e) => {
            report(&mut farewell, &format!("{e:#}"));
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(
        "agent started, version {}, data folder {}, {} jobs{}{}",
        env!("CARGO_PKG_VERSION"),
        started.dd.root().display(),
        started.jobs.jobs.len(),
        if supervised {
            ", watched by the supervisor"
        } else {
            ", with no supervisor"
        },
        if safe_mode {
            ", in safe mode: only manual runs"
        } else {
            ""
        }
    );
    let general = started.config.general;
    startup::keep_run_value(
        general.start_with_windows,
        &started.exe,
        named_data_dir.as_deref(),
        &launchdeck_platform_win::autostart::RunKey::real(),
    );
    let mut options = TrayOptions {
        tooltip: TITLE.to_string(),
        state_file: started.dd.join("state").join("tray-window.txt"),
        // Handed over at the last moment, so every error before then is
        // said to the supervisor first.
        heartbeat: None,
        safe_mode,
    };
    // Before the first window, so the vault windows are sharp at any scale.
    tray::set_dpi_aware();
    let choice = match started.config.ui.theme {
        Theme::Dark => ThemeChoice::Dark,
        Theme::Light => ThemeChoice::Light,
        Theme::System => ThemeChoice::System,
    };
    let dark = theme::set_choice(choice);
    tracing::info!(
        "theme {choice:?}: {}",
        if dark { "dark" } else { "Windows' own look" }
    );
    let mut vault = VaultUi::new(
        &started.dd.join("vault"),
        started.config.vault.clone(),
        started.jobs.use_the_vault(),
    );
    // The tray's Run Job menu: the enabled jobs, in jobs.toml order.
    let mut menu_jobs = Some(
        started
            .jobs
            .jobs
            .iter()
            .filter(|j| j.enabled)
            .map(|j| (j.id.clone(), j.name.clone()))
            .collect::<Vec<_>>(),
    );
    farewell.beat();
    let failures = std::sync::Arc::new(notices::FailureFeed::default());
    let (history, cut_off, failed) =
        match start_history(&started, safe_mode, std::sync::Arc::clone(&failures)) {
            Ok(h) => h,
            Err(e) => {
                tracing::error!("the run history can't be used: {e:#}");
                started.log.flush(Duration::from_secs(5));
                report(
                    &mut farewell,
                    &format!("Launch Deck can't use its run history. {e:#}"),
                );
                return ExitCode::FAILURE;
            }
        };
    farewell.beat();
    // What the user is told once the icon is up (docs/specs/supervisor.md §4.5).
    let mut notice = restarted.then(|| {
        let names: Vec<&str> = cut_off
            .iter()
            .map(|id| {
                started
                    .jobs
                    .jobs
                    .iter()
                    .find(|j| &j.id == id)
                    .map_or(id.as_str(), |j| j.name.as_str())
            })
            .collect();
        notice_text(safe_mode, &names, started.config.recovery)
    });
    let mut notices = notices::Notices::new(
        started.config.notify,
        started.dd.join("state"),
        failed,
        failures,
        started
            .jobs
            .jobs
            .iter()
            .filter(|j| j.notify_on_failure)
            .map(|j| j.id.clone())
            .collect(),
    );
    if safe_mode {
        // Only manual runs: no trigger fires, so no startup sequence and no
        // catch-up runs either. The history kept the scheduled jobs'
        // baselines above, so what is missed meanwhile is caught up later.
        for job in &mut started.jobs.jobs {
            job.triggers.clear();
        }
    }
    let tokens = scheduling::token_values(&started.exe, started.dd.root());
    // For Exit, when no VeraCrypt is installed: a job's portable copy.
    let portable_veracrypt = started.jobs.jobs.iter().find_map(|j| match &j.work {
        Work::VeraCrypt(v) => v
            .veracrypt_path
            .as_ref()
            .map(|p| paths::expand(p, &tokens, &started.dd.root().display().to_string())),
        _ => None,
    });
    let shares = std::sync::Arc::new(shares::Shares::default());
    let leaving = std::rc::Rc::new(Leaving {
        dismount: general.dismount_on_exit,
        portable_veracrypt,
        shares: std::sync::Arc::clone(&shares),
        state_dir: started.dd.join("state"),
        done: std::cell::Cell::new(false),
    });
    farewell.beat();
    let scheduling = match scheduling::Scheduling::start(
        started.jobs,
        tokens,
        started.dd.root(),
        started.config.retry,
        history,
        vault.desk(),
        std::sync::Arc::clone(&shares),
    ) {
        Ok(s) => s,
        Err(e) => {
            report(
                &mut farewell,
                &format!("Launch Deck couldn't start its scheduler: {e}"),
            );
            return ExitCode::FAILURE;
        }
    };
    let mut scheduling = Some(scheduling);
    let at_session_end = std::rc::Rc::clone(&leaving);
    let log = std::rc::Rc::new(started.log);
    let log_at_session_end = std::rc::Rc::clone(&log);
    let at_leave_safe_mode = std::rc::Rc::clone(&leaving);
    options.heartbeat = farewell.0.take();
    // Held for the agent by the supervisor, or by the agent itself, until
    // the agent has left (dismounts included).
    let instance = std::rc::Rc::new(std::cell::RefCell::new(instance));
    let at_supervisor_gone = std::rc::Rc::clone(&instance);
    let result = tray::run(options, move |event, ui| {
        if matches!(event, UiEvent::SessionEnding) {
            // Windows ends the process when this returns: stop every run,
            // then do what Exit does (question 57).
            tracing::info!("Windows is ending the session");
            // Dismounting may take longer than the hang time.
            tray::end_heartbeat(launchdeck_supervisor::wire::STOPPING);
            drop(scheduling.take());
            at_session_end.leave();
            tracing::info!("agent stopped with the session");
            // Nothing after this handler runs: what was just logged, a
            // volume left mounted among it, is written now or never.
            log_at_session_end.flush(Duration::from_secs(3));
            return;
        }
        if matches!(event, UiEvent::LeaveSafeMode) {
            tracing::info!("leave safe mode chosen: a normal agent takes over");
            // Leaving safe mode is a restart, not an Exit. A start without a
            // supervisor has nobody to start the next agent: it just ends.
            tray::end_heartbeat(launchdeck_supervisor::wire::LEAVE_SAFE_MODE);
            drop(scheduling.take());
            at_leave_safe_mode.skip();
            return;
        }
        // After the session's end nothing runs any more.
        let Some(scheduling) = &scheduling else {
            return;
        };
        match event {
            UiEvent::PauseChanged(paused) => {
                tracing::info!("pause all: {paused}");
                scheduling.paused(paused);
            }
            UiEvent::Ready => {
                if let Some(jobs) = menu_jobs.take() {
                    ui.set_jobs(jobs);
                }
                notices.ready(ui);
                if let Some((title, text)) = notice.take() {
                    // After the digest: a balloon replaces the one that is up,
                    // and why it restarted matters more.
                    ui.notify(title, &text);
                    notices.other_shown();
                }
                vault.ready(ui);
            }
            UiEvent::SupervisorGone => {
                tracing::warn!(
                    "the supervisor is gone: nothing will start Launch Deck again if it stops. Exit and start it again to be watched."
                );
                // The supervisor held the single-instance mutex: without it a
                // new start would run a second agent beside this one.
                let mut held = at_supervisor_gone.borrow_mut();
                if held.is_none() {
                    match launchdeck_platform_win::claim_single_instance(
                        launchdeck_platform_win::INSTANCE_MUTEX,
                    ) {
                        Ok(Some(guard)) => *held = Some(guard),
                        Ok(None) => tracing::warn!(
                            "another Launch Deck started meanwhile and holds the single-instance mutex"
                        ),
                        Err(e) => {
                            tracing::warn!("the single-instance mutex couldn't be taken: {e}")
                        }
                    }
                }
            }
            UiEvent::Exit => {
                tracing::info!("exit chosen");
                // Dismounting may take longer than the hang time.
                tray::end_heartbeat(launchdeck_supervisor::wire::STOPPING);
            }
            UiEvent::RunJob(id) => {
                tracing::info!("run job chosen in the tray: '{id}'");
                scheduling.run_now(id);
            }
            UiEvent::UnlockVault => vault.open_window(ui),
            UiEvent::LockVault => vault.lock(ui, LockReason::Tray),
            UiEvent::Idle => vault.lock(ui, LockReason::Idle),
            UiEvent::Wake => {
                vault.collect(ui);
                notices.collect(ui);
            }
            UiEvent::OpenSettings => {
                tracing::info!("open settings (placeholder until M3)");
                notices.open_settings(ui);
            }
            UiEvent::NoticeClicked => {
                tracing::info!("a notice was clicked");
                notices.clicked(ui);
            }
            UiEvent::NoticeSuppressed => notices.suppressed(),
            UiEvent::DigestDue => notices.digest_due(ui),
            UiEvent::VaultWindow(e) => vault.window_event(e, ui),
            UiEvent::VaultAdd => vault.add_entry(ui),
            other => {
                tracing::info!("{}", ui_event_text(&other));
                match other {
                    UiEvent::SessionLocked => vault.session_locked(ui),
                    UiEvent::SessionUnlocked => vault.session_unlocked(ui),
                    UiEvent::Suspending => vault.suspending(ui),
                    UiEvent::Resumed => {
                        vault.resumed(ui);
                        scheduling.clock_moved(ClockMove::Resumed);
                        notices.clock_moved(ui);
                    }
                    UiEvent::ClockChanged => {
                        scheduling.clock_moved(ClockMove::Changed);
                        notices.clock_moved(ui);
                    }
                    _ => {}
                }
            }
        }
        // Whatever happened may be what a run is waiting for.
        vault.serve_desk(ui);
    });
    // Every run has been stopped by now: the handler, and the scheduler and
    // runners in it, are gone.
    if result.is_ok() {
        leaving.leave();
    }
    if let Err(e) = &result {
        tracing::error!("the tray icon failed: {e}");
    }
    tracing::info!("agent stopped");
    log.flush(Duration::from_secs(5));
    drop(instance);
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// What the agent says once its icon is up after a restart: a title and a
/// text (docs/specs/supervisor.md §4.5). `cut_off`: the names of the jobs
/// that were running at the crash.
fn notice_text(
    safe_mode: bool,
    cut_off: &[&str],
    recovery: launchdeck_core::config::RecoverySettings,
) -> (&'static str, String) {
    // A balloon holds 255 characters: the instructions after the names must
    // still fit.
    const SHOWN: usize = 3;
    let mut names: Vec<String> = cut_off
        .iter()
        .take(SHOWN)
        .map(|name| tray::shorten_middle(name, 32))
        .collect();
    if cut_off.len() > SHOWN {
        names.push(format!("{} more", cut_off.len() - SHOWN));
    }
    let running = match names.as_slice() {
        [] => String::new(),
        names => format!(" Running when it stopped: {}.", names.join(", ")),
    };
    if safe_mode {
        (
            "Launch Deck is in safe mode",
            format!(
                "It stopped {} times within {}, so nothing runs unless you start it.{running} Choose Leave Safe Mode in the tray menu to start normally.",
                recovery.max_restarts,
                launchdeck_core::duration::show(recovery.crash_window)
            ),
        )
    } else {
        (
            "Launch Deck restarted",
            format!(
                "It stopped after a problem and was started again.{running} The crash report is in its crash folder."
            ),
        )
    }
}

/// Opens `state\launchdeck.db`, says what it found, and starts the `history`
/// thread (docs/specs/history.md §5.3, §6). Also returns the ids of the jobs
/// whose runs the last stop cut off. In safe mode the startup journal is
/// left as it is: no startup job runs, and a normal start goes on from it.
fn start_history(
    started: &Started,
    safe_mode: bool,
    failures: std::sync::Arc<notices::FailureFeed>,
) -> anyhow::Result<(
    scheduling::HistoryPart,
    Vec<String>,
    Vec<launchdeck_core::notify::FailedRun>,
)> {
    let now = jiff::Timestamp::now();
    let scheduled: Vec<&str> = started
        .jobs
        .jobs
        .iter()
        .filter(|j| j.enabled && j.triggers.iter().any(|t| matches!(t, Trigger::Schedule(_))))
        .map(|j| j.id.as_str())
        .collect();
    let begun = Db::begin(&started.dd.join("state"), &scheduled, now)?;
    if let Some(aside) = &begun.set_aside {
        tracing::error!(
            "the run history was damaged and couldn't be read; it was set aside as {} and a new one started",
            aside.display()
        );
    }
    match begun.was {
        0 => tracing::info!("a new run history was made (version {})", history::SCHEMA),
        history::SCHEMA => {}
        old => tracing::info!(
            "the run history was upgraded from version {old} to {}",
            history::SCHEMA
        ),
    }
    if begun.interrupted > 0 {
        tracing::warn!(
            "{} {} still going when Launch Deck last stopped; recorded as failed",
            begun.interrupted,
            if begun.interrupted == 1 {
                "run was"
            } else {
                "runs were"
            }
        );
    }
    // For the digest and the tray's error state (docs/specs/notifications.md
    // §4.1): the last two days' failed runs, the interrupted ones included.
    let failed = begun
        .db
        .failed_runs(jiff::Timestamp::now() - launchdeck_core::notify::KEEP)
        .unwrap_or_else(|e| {
            tracing::warn!("the failed runs couldn't be read for the digest: {e}");
            Vec::new()
        });
    let (db, since, mounts) = (begun.db, begun.since, begun.mounts);
    let (journal, startup) = if safe_mode {
        (None, launchdeck_core::scheduler::Startup::default())
    } else {
        startup::begin(&started.dd.join("state"), &started.jobs)
    };
    let on_error = |e, lost| {
        if lost == 0 {
            tracing::error!("old runs couldn't be removed from the run history: {e}");
        } else {
            tracing::error!(
                "the run history couldn't be written, and {lost} {} lost: {e}",
                if lost == 1 {
                    "record was"
                } else {
                    "records were"
                }
            );
        }
    };
    let history = History::start_with_journal(
        db,
        started.config.history.keep_days,
        now,
        on_error,
        journal,
        |e| tracing::error!("{e}. After a crash the startup jobs would run again."),
    )
    .context("Couldn't start the history thread")?;
    Ok((
        scheduling::HistoryPart {
            history,
            since,
            mounts,
            redactor: redactor(&started.exe, &started.dd, &started.config),
            startup,
            failures,
        },
        begun.interrupted_jobs,
        failed,
    ))
}

fn ui_event_text(event: &UiEvent) -> &'static str {
    match event {
        UiEvent::IconShown => "tray icon shown",
        UiEvent::StaleIconRemoved => "removed a previous run's tray icon",
        UiEvent::IconVersionRefused => {
            "the shell refused the tray icon's version 4: a right-click may not open the menu"
        }
        UiEvent::MenuClosed {
            chose: true,
            came_forward: true,
        } => "tray menu: an item chosen",
        UiEvent::MenuClosed {
            chose: true,
            came_forward: false,
        } => "tray menu: an item chosen, but the window didn't come forward",
        UiEvent::MenuClosed {
            chose: false,
            came_forward: true,
        } => "tray menu closed with nothing chosen",
        UiEvent::MenuClosed {
            chose: false,
            came_forward: false,
        } => "tray menu closed with nothing chosen, and the window didn't come forward",
        UiEvent::OpenSettings => "open settings (placeholder until M3)",
        UiEvent::PauseChanged(_) => "pause all changed",
        UiEvent::SecondLaunch => "a second launch handed over",
        UiEvent::VaultAdd => "--vault-add handed over",
        UiEvent::SessionLocked => "session locked",
        UiEvent::SessionUnlocked => "session unlocked",
        UiEvent::Suspending => "suspending",
        UiEvent::Resumed => "resumed",
        UiEvent::ClockChanged => "the clock or the time zone changed",
        UiEvent::Exit => "exit chosen",
        UiEvent::SessionEnding => "Windows is ending the session",
        UiEvent::LeaveSafeMode => "leave safe mode chosen",
        UiEvent::SupervisorGone => "the supervisor is gone",
        UiEvent::DigestDue => "the error digest is due",
        UiEvent::NoticeClicked => "a notice was clicked",
        UiEvent::NoticeSuppressed => "a notice was suppressed",
        UiEvent::Ready
        | UiEvent::RunJob(_)
        | UiEvent::UnlockVault
        | UiEvent::LockVault
        | UiEvent::Idle
        | UiEvent::Wake
        | UiEvent::VaultWindow(_) => "vault event",
    }
}

fn start(data_dir_arg: Option<PathBuf>) -> anyhow::Result<Started> {
    let exe = std::env::current_exe().context("Launch Deck can't find its own exe")?;
    let dd = data_dir::resolve(data_dir_arg.as_deref(), &exe)?;
    let config = config::load(dd.root())?;
    let jobs = jobs::load(dd.root())?;
    let log = start_logging(&exe, &dd, &config)?;
    Ok(Started {
        dd,
        log,
        config,
        exe,
        jobs,
    })
}

/// `--self-test` (DESIGN §3, M0 scope): one line per check, its name before
/// its verdict, exit non-zero on the first failure. No window.
fn self_test(data_dir_arg: Option<PathBuf>) -> ExitCode {
    fn begin(name: &str) {
        println!("self-test: {name} ...");
    }
    fn fail(name: &str, why: &dyn std::fmt::Display) -> ExitCode {
        println!("self-test: {name} FAILED: {why:#}");
        ExitCode::FAILURE
    }

    begin("data folder");
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return fail("data folder", &e),
    };
    let dd = match data_dir::resolve(data_dir_arg.as_deref(), &exe) {
        Ok(dd) => dd,
        Err(e) => return fail("data folder", &e),
    };
    println!("self-test: data folder ok ({})", dd.root().display());

    begin("config");
    let config = match config::load(dd.root()) {
        Ok(c) => c,
        Err(e) => return fail("config", &e),
    };
    println!("self-test: config ok (format {})", config.format);

    // Logging is up before any secret is handled, so the secret-leak test
    // (FEAT-0021) sees whatever the checks below would log.
    begin("logging");
    let handle = match start_logging(&exe, &dd, &config) {
        Ok(h) => h,
        Err(e) => return fail("logging", &format!("{e:#}")),
    };
    let marker = format!("self-test {}", std::process::id());
    tracing::info!("{marker}");
    if !handle.flush(Duration::from_secs(10)) {
        return fail("logging", &"the log writer did not flush within 10 s");
    }
    match std::fs::read_to_string(dd.join("logs").join(Category::Activity.file_name())) {
        Ok(text) if text.contains(&marker) => println!("self-test: logging ok"),
        Ok(_) => return fail("logging", &"the test line is not in activity.log"),
        Err(e) => return fail("logging", &e),
    }

    begin("jobs");
    match jobs::load(dd.root()) {
        Ok(j) => println!("self-test: jobs ok ({} jobs)", j.jobs.len()),
        Err(e) => return fail("jobs", &e),
    }

    begin("state db");
    // Looked at, never changed: an agent may be running on this folder.
    match Db::check(&dd.join("state")) {
        Ok(Some(version)) => println!("self-test: state db ok (version {version})"),
        Ok(None) => println!("self-test: state db ok (none yet; the agent makes it)"),
        Err(e) => return fail("state db", &e),
    }

    begin("vault");
    match vault_round_trip() {
        Ok(()) => println!("self-test: vault ok (round trip in memory)"),
        Err(e) => return fail("vault", &e),
    }

    begin("macro");
    match echo_macro() {
        Ok(()) => println!("self-test: macro ok (cmd /c echo)"),
        Err(e) => return fail("macro", &e),
    }

    println!("self-test: passed");
    ExitCode::SUCCESS
}

/// Runs `cmd /c echo` through the child-process helper, hidden, and reads
/// the line back (DESIGN §3, §9.1).
fn echo_macro() -> anyhow::Result<()> {
    use launchdeck_platform_win::child::{self, ChildEnd, ChildSpec};

    let comspec = std::env::var_os("ComSpec").context("%ComSpec% isn't set")?;
    let mut spec = ChildSpec::new(comspec);
    spec.raw_args = Some("/c echo launchdeck-self-test".into());
    spec.timeout = Some(Duration::from_secs(30));
    let out = child::run(&spec)?;
    if out.end != ChildEnd::Exited(0) || out.stdout.text.trim() != "launchdeck-self-test" {
        bail!("cmd ended as {:?} without echoing the test line", out.end);
    }
    Ok(())
}

/// Creates a vault in memory with a test fixture password, seals it, opens
/// it again and reads the entry back. Writes nothing (DESIGN §3).
fn vault_round_trip() -> anyhow::Result<()> {
    use launchdeck_vault::{Credential, Entry, EntryKind, KdfParams, Vault};
    use secrecy::{ExposeSecret, SecretString};

    let password = SecretString::from("test-password-self-test");
    let mut vault = Vault::create(&password, KdfParams::MINIMUM)?;
    vault.put(Entry {
        id: "self-test".into(),
        created: String::new(),
        changed: String::new(),
        notes: None,
        kind: EntryKind::GenericSecret {
            value: SecretString::from("test-password-self-test-value"),
        },
    })?;
    let bytes = vault.to_bytes()?;
    let opened = Vault::from_bytes(
        &bytes,
        &Credential::Password(&password),
        "the self-test vault",
    )?;
    let read_back = match opened.entry("self-test").map(|e| &e.kind) {
        Some(EntryKind::GenericSecret { value }) => {
            value.expose_secret() == "test-password-self-test-value"
        }
        _ => false,
    };
    if !read_back {
        bail!("the entry didn't read back");
    }
    let wrong = SecretString::from("test-password-self-test-wrong");
    match Vault::from_bytes(&bytes, &Credential::Password(&wrong), "the self-test vault") {
        Ok(_) => bail!("a wrong password opened the vault"),
        // Logged, so the leak test covers a real error path.
        Err(e) => tracing::debug!(target: "vault", "self-test: a wrong password was refused: {e}"),
    }
    Ok(())
}

#[cfg(debug_assertions)]
fn debug_panic(data_dir_arg: Option<PathBuf>) -> ExitCode {
    let started = match start(data_dir_arg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e:#}");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(
        "about to panic on purpose (--debug-panic), data folder {}",
        started.dd.root().display()
    );
    started.log.flush(Duration::from_secs(10));
    panic!("--debug-panic: a deliberate panic to check the crash report");
}

/// Starts logging into `<data>\logs` with the config's settings, installs it
/// for the whole process, and installs the crash-report panic hook.
/// What hides the user's folders in a log line, and in the run history.
fn redactor(exe: &Path, dd: &DataDir, config: &Config) -> Redactor {
    let home = std::env::home_dir();
    Redactor::new(
        config.log.redact,
        Some(dd.root()),
        exe.parent(),
        home.as_deref(),
    )
}

fn start_logging(exe: &Path, dd: &DataDir, config: &Config) -> anyhow::Result<LogHandle> {
    let redactor = redactor(exe, dd, config);
    let mut log_config = LogConfig::new(dd.join("logs"), redactor.clone());
    log_config.keep_days = config.log.keep_days;
    for (name, level) in &config.log.levels {
        let Some(category) = Category::ALL.into_iter().find(|c| c.name() == name) else {
            let known: Vec<_> = Category::ALL.iter().map(|c| c.name()).collect();
            bail!(
                "{}: [log.levels] names an unknown category '{name}' (known: {})",
                dd.join(config::FILE_NAME).display(),
                known.join(", ")
            );
        };
        log_config.set_level(category, level_filter(*level));
    }
    let (dispatch, handle) = launchdeck_log::start(log_config).context("Couldn't start logging")?;
    tracing::dispatcher::set_global_default(dispatch).context("Couldn't start logging")?;
    crash::install_panic_hook(CrashContext {
        crash_dir: dd.join("crash"),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: launchdeck_platform_win::windows_build(),
        redactor,
        recent: handle.recent(),
    });
    Ok(handle)
}

fn level_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Off => LevelFilter::OFF,
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
        LogLevel::Trace => LevelFilter::TRACE,
    }
}
