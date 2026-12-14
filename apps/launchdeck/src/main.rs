// A release build is a GUI-subsystem exe, so no console window opens behind
// the tray icon; a debug build keeps its console (FEAT-0001).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("launchdeck {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        // M0 scaffolding: FEAT-0004 replaces this with the real checks
        // (DESIGN §3). Nothing exists yet that could fail.
        Some("--self-test") => {
            println!("self-test: no checks yet (FEAT-0004)");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("launchdeck: only --version and --self-test exist yet (milestone M0)");
            ExitCode::from(2)
        }
    }
}
