//! The secret-leak test (DESIGN §18, §13.4; FEAT-0021): run the real exe's
//! self-test, which handles `test-password-…` fixtures, with every log
//! category at `trace`, then search every file it left in its data folder
//! and everything it printed for the fixture prefix. A second test plants
//! leaks in files it writes itself and checks the search finds each one.
//!
//! The search is for the prefix every test fixture starts with, not for the
//! values the self-test uses today, so a new fixture is covered too. Bytes are
//! searched as UTF-8 and as UTF-16LE. A hit is reported by place, offset and
//! encoding, never by the text it matched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use launchdeck_log::Category;

/// Every test password in this repository starts with it (security.md).
const FIXTURE_PREFIX: &str = "test-password-";

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_LaunchDeck"))
        .args(args)
        .output()
        .expect("the exe runs")
}

/// Every file under `dir`, recursively.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).expect("readable folder") {
            let path = entry.expect("folder entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Where `needle` occurs in `haystack`, as UTF-8 and as UTF-16LE.
fn hits(haystack: &[u8], needle: &str) -> Vec<(usize, &'static str)> {
    let utf8 = needle.as_bytes().to_vec();
    let utf16: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut found = Vec::new();
    for (pattern, encoding) in [(utf8, "UTF-8"), (utf16, "UTF-16LE")] {
        found.extend(
            haystack
                .windows(pattern.len())
                .enumerate()
                .filter(|(_, w)| *w == pattern.as_slice())
                .map(|(at, _)| (at, encoding)),
        );
    }
    found
}

/// The leaks in a data folder and in captured output, one line each, naming
/// the place, the byte offset and the encoding, never the matched text.
fn leaks(data: &Path, output: &[(&str, &[u8])]) -> Vec<String> {
    let mut report = Vec::new();
    for file in files_under(data) {
        let bytes = std::fs::read(&file).expect("readable file");
        for (at, encoding) in hits(&bytes, FIXTURE_PREFIX) {
            report.push(format!("{} at byte {at} ({encoding})", file.display()));
        }
    }
    for (name, bytes) in output {
        for (at, encoding) in hits(bytes, FIXTURE_PREFIX) {
            report.push(format!("{name} at byte {at} ({encoding})"));
        }
    }
    report
}

/// A `config.toml` with every log category at `trace`, so no level hides a
/// leak (security.md: "any category, any level").
fn trace_everything(data: &Path) {
    let mut config = String::from("format = 1\n[log.levels]\n");
    for category in Category::ALL {
        config.push_str(&format!("{} = \"trace\"\n", category.name()));
    }
    std::fs::create_dir_all(data).expect("mkdir");
    std::fs::write(data.join("config.toml"), config).expect("write config");
}

#[test]
fn the_self_test_leaks_no_test_password() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data = tmp.path().join("data");
    trace_everything(&data);

    let test = run(&["--self-test", "--data-dir", &data.to_string_lossy()]);
    // The output is shown with any fixture masked: an assertion message never
    // holds a secret (testing.md).
    assert!(
        test.status.success(),
        "{}",
        String::from_utf8_lossy(&test.stdout).replace(FIXTURE_PREFIX, "<fixture>")
    );
    let mut output = vec![
        ("--self-test stdout", test.stdout.clone()),
        ("--self-test stderr", test.stderr.clone()),
    ];

    // A crash report in the same folder, so the search covers one.
    if cfg!(debug_assertions) {
        let crash = run(&["--debug-panic", "--data-dir", &data.to_string_lossy()]);
        assert!(!crash.status.success(), "--debug-panic exited cleanly");
        assert!(
            !files_under(&data.join("crash")).is_empty(),
            "--debug-panic wrote no crash report"
        );
        output.push(("--debug-panic stdout", crash.stdout));
        output.push(("--debug-panic stderr", crash.stderr));
    }

    // The search must have looked at what the run wrote, not an empty folder.
    let files = files_under(&data);
    assert!(
        files.contains(&data.join("logs").join("activity.log")),
        "no activity.log under {}",
        data.display()
    );
    let output: Vec<(&str, &[u8])> = output.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let found = leaks(&data, &output);
    assert!(
        found.is_empty(),
        "a test password reached:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_search_finds_a_planted_leak_in_every_form() {
    let secret = format!("{FIXTURE_PREFIX}planted");
    let tmp = tempfile::tempdir().expect("tempdir");
    let clean = tmp.path().join("clean");
    std::fs::create_dir_all(clean.join("logs")).expect("mkdir");
    std::fs::write(clean.join("logs").join("activity.log"), "nothing here\n").expect("write");
    assert!(leaks(&clean, &[("stdout", b"self-test: passed\n")]).is_empty());

    let dirty = tmp.path().join("dirty");
    std::fs::create_dir_all(dirty.join("logs").join("old")).expect("mkdir");
    std::fs::create_dir_all(dirty.join("crash")).expect("mkdir");
    // UTF-8 in a nested folder.
    std::fs::write(
        dirty.join("logs").join("old").join("vault.log"),
        format!("unlock failed for {secret}\n"),
    )
    .expect("write");
    // UTF-16LE, as a Windows API might write it.
    let wide: Vec<u8> = format!("report: {secret}")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(dirty.join("crash").join("report.txt"), wide).expect("write");
    // Inside binary bytes.
    let mut blob = vec![0u8, 1, 2, 0xFF];
    blob.extend_from_slice(secret.as_bytes());
    blob.extend_from_slice(&[0, 0xFE]);
    std::fs::write(dirty.join("state.bin"), blob).expect("write");
    // A real activity.log, as the exe writes it, with the secret appended.
    let real = tmp.path().join("real");
    let test = run(&["--self-test", "--data-dir", &real.to_string_lossy()]);
    assert!(test.status.success());
    let mut log = std::fs::read(real.join("logs").join("activity.log")).expect("activity.log");
    log.extend_from_slice(format!("leaked {secret}\n").as_bytes());
    std::fs::write(dirty.join("logs").join("activity.log"), log).expect("write");

    let stdout = format!("self-test: vault {secret}\n");
    let stderr = format!("error: {secret}\n");
    let found = leaks(
        &dirty,
        &[("stdout", stdout.as_bytes()), ("stderr", stderr.as_bytes())],
    );
    let expect = [
        "crash",
        "activity.log",
        "vault.log",
        "state.bin",
        "stdout",
        "stderr",
    ];
    for place in expect {
        assert!(
            found.iter().any(|line| line.contains(place)),
            "the planted leak in {place} wasn't found; found:\n{}",
            found.join("\n")
        );
    }
    assert!(found.iter().any(|line| line.ends_with("(UTF-16LE)")));
    // The report names places, never the secret.
    assert!(found.iter().all(|line| !line.contains(FIXTURE_PREFIX)));
}
