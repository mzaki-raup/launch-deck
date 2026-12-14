// A release build is a GUI-subsystem exe, so no console window opens behind
// the tray icon; a debug build keeps its console (FEAT-0001).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use launchdeck_core::data_dir::{self, DataDir};
use launchdeck_log::crash::{self, CrashContext};
use launchdeck_log::{LogConfig, LogHandle, Redactor};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir_arg = args
        .iter()
        .position(|a| a == "--data-dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("launchdeck {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        // M0 scaffolding: FEAT-0004 replaces this with the full command line
        // and the rest of the checks (DESIGN §3).
        Some("--self-test") => self_test(data_dir_arg),
        // Debug builds only: a panic after logging starts, to check the
        // crash report by hand (FEAT-0003).
        #[cfg(debug_assertions)]
        Some("--debug-panic") => debug_panic(data_dir_arg),
        _ => {
            eprintln!("launchdeck: only --version and --self-test exist yet (milestone M0)");
            ExitCode::from(2)
        }
    }
}

fn self_test(data_dir_arg: Option<PathBuf>) -> ExitCode {
    let check = |name: &str| println!("self-test: {name} ...");
    let fail = |name: &str, why: &dyn std::fmt::Display| {
        println!("self-test: {name} FAILED: {why}");
        ExitCode::FAILURE
    };

    check("data folder");
    let (exe, dd) = match resolve_data_dir(data_dir_arg) {
        Ok(found) => found,
        Err(e) => return fail("data folder", &e),
    };
    println!("self-test: data folder ok ({})", dd.root().display());

    check("logging");
    let handle = match start_logging(&exe, &dd) {
        Ok(h) => h,
        Err(e) => return fail("logging", &e),
    };
    let marker = format!("self-test {}", std::process::id());
    tracing::info!("{marker}");
    if !handle.flush(Duration::from_secs(10)) {
        return fail("logging", &"the log writer did not flush within 10 s");
    }
    let activity = dd.join("logs").join("activity.log");
    match std::fs::read_to_string(&activity) {
        Ok(text) if text.contains(&marker) => println!("self-test: logging ok"),
        Ok(_) => return fail("logging", &"the test line is not in activity.log"),
        Err(e) => return fail("logging", &e),
    }
    ExitCode::SUCCESS
}

#[cfg(debug_assertions)]
fn debug_panic(data_dir_arg: Option<PathBuf>) -> ExitCode {
    let (exe, dd) = match resolve_data_dir(data_dir_arg) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let handle = match start_logging(&exe, &dd) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(
        "about to panic on purpose (--debug-panic), exe {}",
        exe.display()
    );
    handle.flush(Duration::from_secs(10));
    panic!("--debug-panic: a deliberate panic to check the crash report");
}

fn resolve_data_dir(data_dir_arg: Option<PathBuf>) -> anyhow::Result<(PathBuf, DataDir)> {
    let exe = std::env::current_exe()?;
    let dd = data_dir::resolve(data_dir_arg.as_deref(), &exe)?;
    Ok((exe, dd))
}

/// Starts logging into `<data>\logs`, installs it for the whole process,
/// and installs the crash-report panic hook.
fn start_logging(exe: &Path, dd: &DataDir) -> anyhow::Result<LogHandle> {
    let home = std::env::home_dir();
    let redactor = Redactor::new(true, Some(dd.root()), exe.parent(), home.as_deref());
    let (dispatch, handle) =
        launchdeck_log::start(LogConfig::new(dd.join("logs"), redactor.clone()))?;
    tracing::dispatcher::set_global_default(dispatch)?;
    crash::install_panic_hook(CrashContext {
        crash_dir: dd.join("crash"),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: launchdeck_platform_win::windows_build(),
        redactor,
        recent: handle.recent(),
    });
    Ok(handle)
}
