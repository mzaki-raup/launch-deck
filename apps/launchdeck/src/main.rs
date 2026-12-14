// A release build is a GUI-subsystem exe, so no console window opens behind
// the tray icon; a debug build keeps its console (FEAT-0001).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use launchdeck_core::data_dir;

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
        _ => {
            eprintln!("launchdeck: only --version and --self-test exist yet (milestone M0)");
            ExitCode::from(2)
        }
    }
}

fn self_test(data_dir_arg: Option<PathBuf>) -> ExitCode {
    println!("self-test: data folder ...");
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            println!("self-test: data folder FAILED: can't find the exe: {e}");
            return ExitCode::FAILURE;
        }
    };
    match data_dir::resolve(data_dir_arg.as_deref(), &exe) {
        Ok(dd) => {
            println!("self-test: data folder ok ({})", dd.root().display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("self-test: data folder FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}
