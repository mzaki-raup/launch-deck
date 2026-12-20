//! The perf-smoke tool's own checks (FEAT-0032): its jobs load as Launch Deck
//! loads them, and its sampling catches a busy process.

use std::time::Duration;

use launchdeck_platform_win::child::{self, ChildSpec};

#[test]
fn the_ten_jobs_load_as_launch_deck_loads_them() {
    let jobs = launchdeck_core::jobs::parse(&perf_smoke::jobs_toml((3, 7)), "jobs.toml")
        .expect("Launch Deck loads them");
    assert_eq!(jobs.jobs.len(), 10);
    assert_eq!(
        jobs.jobs.iter().filter(|j| !j.triggers.is_empty()).count(),
        8
    );
    assert!(jobs.jobs.iter().all(|j| j.enabled));
}

#[test]
fn the_set_up_folder_has_the_jobs_and_a_vault_this_pc_unlocks() {
    let dir = tempfile::tempdir().expect("temp dir");
    perf_smoke::set_up(dir.path(), (3, 7)).expect("sets up");
    assert!(dir.path().join("jobs.toml").is_file());
    let vault = dir.path().join("vault");
    assert!(vault.join(launchdeck_vault::FILE_NAME).is_file());
    let pc = launchdeck_platform_win::dpapi::ThisPc::detect().expect("this PC");
    assert!(vault.join(pc.file_name()).is_file());
    // A folder with something in it is refused, so nothing real is touched.
    assert!(perf_smoke::set_up(dir.path(), (3, 7)).is_err());
}

#[test]
fn a_busy_process_is_measured_and_fails_the_budget() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = ChildSpec::new(env!("CARGO_BIN_EXE_perf-smoke"));
    spec.args = vec!["--spin".into(), "4".into()];
    spec.timeout = Some(Duration::from_secs(30));
    spec.on_start = Some(Box::new(move |pid| {
        let _ = tx.send(pid);
    }));
    let running = std::thread::spawn(move || child::run(&spec));
    let pid = rx.recv_timeout(Duration::from_secs(10)).expect("started");
    let measured = perf_smoke::measure(&[pid], Duration::from_secs(2), || true).expect("measures");
    running.join().expect("joins").expect("runs");

    let busy = measured[0];
    // One core flat out is about 25 % of four; leave room for a slow start.
    assert!(busy.cpu_time >= Duration::from_millis(1000), "{busy:?}");
    assert!(busy.cpu_percent() > 10.0, "{busy:?}");
    assert!(busy.peak_memory > 0, "{busy:?}");
    let over = perf_smoke::over_budget(&busy);
    assert!(over.iter().any(|l| l.starts_with("CPU")), "{over:?}");
}
