//! The agent's side of the startup sequence (docs/specs/startup.md): the
//! `Run` value is put right, and the journal says which startup jobs this
//! start runs. The decisions are `launchdeck_core::startup`'s.

use std::path::Path;

use launchdeck_core::jobs::{Jobs, Trigger};
use launchdeck_core::scheduler::Startup;
use launchdeck_core::startup::{self, Autostart, JournalFile, RUN_VALUE};
use launchdeck_platform_win::autostart::{RunKey, disabled_in_task_manager};
use launchdeck_platform_win::system;

/// Writes, fixes or deletes the `Run` value so that it matches
/// `[general] start_with_windows` (§4.1). `data_dir`: the folder named on
/// the command line, if one was.
pub fn keep_run_value(on: bool, exe: &Path, data_dir: Option<&Path>, key: &RunKey) {
    let current = match key.get(RUN_VALUE) {
        Ok(current) => current,
        Err(e) => {
            tracing::error!("Start with Windows: the Run value couldn't be read. {e}");
            return;
        }
    };
    match startup::autostart(on, current.as_deref(), exe, data_dir, Path::is_file) {
        Autostart::Leave => {}
        Autostart::Write(command) => match key.set(RUN_VALUE, &command) {
            Ok(()) if current.is_some() => tracing::info!(
                "Start with Windows: the Run value pointed somewhere else and now starts this copy"
            ),
            Ok(()) => tracing::info!("Start with Windows is on: the Run value was written"),
            Err(e) => tracing::error!(
                "Start with Windows is on, but the Run value couldn't be written, so Windows won't start Launch Deck. {e}"
            ),
        },
        Autostart::Delete => match key.delete(RUN_VALUE) {
            Ok(()) => tracing::info!("Start with Windows is off: the Run value was removed"),
            Err(e) => tracing::error!(
                "Start with Windows is off, but the Run value couldn't be removed, so Windows still starts Launch Deck. {e}"
            ),
        },
        Autostart::LeaveOthers(other) => tracing::info!(
            "Start with Windows is off for this copy. The Run value starts something else, {other}, and was left alone"
        ),
    }
    if on && disabled_in_task_manager(RUN_VALUE) {
        tracing::warn!(
            "Start with Windows is on, but Launch Deck is disabled on Task Manager's Startup page, so Windows won't start it. Enable it there."
        );
    }
}

/// Reads the journal, decides what this start runs, and writes the new
/// journal (§4.3). Without a journal file the sequence still runs; it just
/// couldn't be gone on with after a crash.
pub fn begin(state_dir: &Path, jobs: &Jobs) -> (Option<JournalFile>, Startup) {
    let ids: Vec<&str> = jobs
        .jobs
        .iter()
        .filter(|j| j.enabled && j.triggers.iter().any(|t| matches!(t, Trigger::AtStartup)))
        .map(|j| j.id.as_str())
        .collect();
    let path = state_dir.join(startup::FILE);
    let previous = match startup::read(&path) {
        Ok(previous) => previous,
        Err(e) => {
            tracing::warn!("{e}. The startup sequence starts from the beginning.");
            None
        }
    };
    let session = system::logon_session();
    if session.is_none() {
        tracing::warn!(
            "Windows didn't name this logon, so the startup sequence starts from the beginning"
        );
    }
    let plan = startup::plan(
        previous.as_ref().filter(|_| session.is_some()),
        session.as_deref().unwrap_or_default(),
        &ids,
    );
    if plan.resumed {
        tracing::warn!(
            target: "scheduler",
            "Launch Deck didn't exit cleanly last time, so the startup sequence goes on where it stopped: {} of {} startup jobs still to run",
            plan.run.len(),
            ids.len()
        );
    } else if !ids.is_empty() {
        tracing::info!(
            target: "scheduler",
            "the startup sequence: {} startup {}",
            ids.len(),
            if ids.len() == 1 { "job" } else { "jobs" }
        );
    }
    let file = match JournalFile::begin(path, plan.journal) {
        Ok(file) => Some(file),
        Err(e) => {
            tracing::error!(
                "{e}. The startup jobs run, but after a crash they would all run again."
            );
            None
        }
    };
    (
        file,
        Startup {
            run: plan.run,
            done: plan.done,
        },
    )
}

/// A clean end: the next start is a new sequence (§4.4).
pub fn close(state_dir: &Path) {
    if let Err(e) = startup::close(&state_dir.join(startup::FILE)) {
        tracing::error!("{e}");
    }
}
