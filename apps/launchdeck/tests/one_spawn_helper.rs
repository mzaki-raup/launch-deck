//! Every child process goes through `launchdeck_platform_win::child`: `run`
//! puts it in a Job Object (DESIGN §9.1), and `start_detached` is the one
//! start outside a job (ADR-034). A bare `Command::new` anywhere else in the
//! app's or a crate's `src` would start a process that outlives a timeout, a
//! cancel or the agent. (A run as admin is started by Windows, not by a
//! `Command`: `launchdeck_platform_win::elevated`.)

use std::path::{Path, PathBuf};

const HELPER: &str = "crates/launchdeck-platform-win/src/child.rs";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("apps/launchdeck sits two levels below the workspace root")
        .to_path_buf()
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

fn spawns_a_process(source: &str) -> bool {
    source.contains("Command::new")
}

#[test]
fn only_the_helper_starts_a_process() {
    let root = workspace_root();
    let mut files = Vec::new();
    for group in ["apps", "crates"] {
        let Ok(members) = std::fs::read_dir(root.join(group)) else {
            continue;
        };
        for member in members.flatten() {
            rust_files(&member.path().join("src"), &mut files);
        }
    }
    assert!(
        files.iter().any(|f| f.ends_with(HELPER)),
        "the helper itself wasn't found, so the search looked in the wrong place"
    );
    let offenders: Vec<_> = files
        .iter()
        .filter(|f| !f.ends_with(HELPER))
        .filter(|f| spawns_a_process(&std::fs::read_to_string(f).expect("source is readable")))
        .collect();
    assert!(
        offenders.is_empty(),
        "start child processes through launchdeck_platform_win::child::run: {offenders:?}"
    );
}

#[test]
fn the_check_catches_a_bare_spawn() {
    assert!(spawns_a_process(
        "let c = std::process::Command::new(\"cmd\");"
    ));
    assert!(!spawns_a_process("child::run(&spec)?"));
}
