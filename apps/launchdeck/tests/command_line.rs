//! Each M0 flag through the real exe (FEAT-0004). Output is always piped, so
//! the exe prints instead of opening a message box; no test runs the agent,
//! which owns a tray icon.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_LaunchDeck"))
        .args(args)
        .output()
        .expect("the exe runs")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn version_prints_the_package_version() {
    let o = run(&["--version"]);
    assert!(o.status.success());
    assert_eq!(
        stdout(&o).trim(),
        format!("launchdeck {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_lists_every_m0_option() {
    let o = run(&["--help"]);
    assert!(o.status.success());
    let text = stdout(&o);
    for flag in [
        "--agent",
        "--self-test",
        "--version",
        "--help",
        "--data-dir",
    ] {
        assert!(text.contains(flag), "{flag} missing from:\n{text}");
    }
}

#[test]
fn an_unknown_option_is_named_and_fails() {
    let o = run(&["--verison"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("unknown option --verison"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn data_dir_without_a_folder_fails() {
    let o = run(&["--self-test", "--data-dir"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("--data-dir needs a folder"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn self_test_passes_on_a_fresh_folder_and_names_each_check_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    let o = run(&["--self-test", "--data-dir", &data.to_string_lossy()]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}");
    for check in ["data folder", "config", "jobs", "vault", "logging", "macro"] {
        let started = out.find(&format!("self-test: {check} ...")).expect("named");
        let verdict = out
            .find(&format!("self-test: {check} ok"))
            .expect("verdict");
        assert!(started < verdict, "{check} verdict before its name:\n{out}");
    }
    assert!(data.join("logs").join("activity.log").is_file());
}

#[test]
fn self_test_fails_on_a_broken_config_and_names_the_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir");
    std::fs::write(data.join("config.toml"), "[log]\nredact = \"yes\"\n").expect("write");
    let o = run(&["--self-test", "--data-dir", &data.to_string_lossy()]);
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("self-test: config FAILED"), "{out}");
    assert!(out.contains("config.toml"), "{out}");
    assert!(out.contains("line 2"), "{out}");
}

#[test]
fn self_test_fails_on_a_broken_jobs_file_with_line_and_column() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).expect("mkdir");
    std::fs::write(
        data.join("jobs.toml"),
        "[[job]]\nid = \"a\"\nname = \"A\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\ndepends_on = [\"missing\"]\n",
    )
    .expect("write");
    let o = run(&["--self-test", "--data-dir", &data.to_string_lossy()]);
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("self-test: jobs FAILED"), "{out}");
    assert!(out.contains("jobs.toml, line 7, column 15"), "{out}");
    assert!(out.contains("'missing'"), "{out}");
}
