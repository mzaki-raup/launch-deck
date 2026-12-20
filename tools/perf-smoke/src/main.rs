//! `perf-smoke --exe <LaunchDeck.exe> --data-dir <new folder>`: Launch Deck's
//! idle budget, measured (DESIGN §15, FEAT-0032). Exits non-zero when the
//! agent is over budget, or when it couldn't be measured.
//!
//! `--spin <seconds>` only keeps a core busy, for the tool's own test.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use launchdeck_platform_win::child::{self, Cancel, ChildSpec};
use launchdeck_platform_win::process;
use perf_smoke::{Measured, SUPERVISOR_MEMORY, mib, over_budget};

/// How long the supervisor may take to start the agent, and the agent to
/// unlock the vault; generous, for a cold CI machine.
const START_WITHIN: Duration = Duration::from_secs(30);
const UNLOCK_WITHIN: Duration = Duration::from_secs(60);
/// From the unlock to the first sample: the startup sequence and the start's
/// digest are done by then.
const SETTLE: Duration = Duration::from_secs(15);
/// The agent's log line for an unlock with this PC's saved key.
const UNLOCKED: &str = "vault unlocked on this PC without asking";
const WINDOW: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("perf-smoke: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<String>) -> Result<bool, String> {
    let mut exe = None;
    let mut data_dir = None;
    let mut seconds = WINDOW;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--exe" => exe = Some(PathBuf::from(value()?)),
            "--data-dir" => data_dir = Some(PathBuf::from(value()?)),
            "--seconds" => seconds = Duration::from_secs(number(&value()?)?),
            "--spin" => {
                spin(Duration::from_secs(number(&value()?)?));
                return Ok(true);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let exe = exe.ok_or("--exe <LaunchDeck.exe> is needed")?;
    let data_dir = data_dir.ok_or("--data-dir <new folder> is needed")?;
    let data_dir = std::path::absolute(&data_dir).map_err(|e| e.to_string())?;

    // Every schedule six hours away, so none falls due while measured.
    let later = jiff::ZonedDateTime::now()
        .checked_add(jiff::SignedDuration::from_hours(6))
        .map_err(|e| e.to_string())?;
    perf_smoke::set_up(&data_dir, (later.hour() as u8, later.minute() as u8))?;
    // The agent keeps the HKCU Run value in step with its config; a run on a
    // CI machine must leave the user's own value as it was.
    let run_value = || {
        launchdeck_platform_win::autostart::RunKey::real()
            .get(launchdeck_core::startup::RUN_VALUE)
            .map_err(|e| format!("the Run value couldn't be read: {e}"))
    };
    let run_value_before = run_value()?;
    println!("data folder: {}", data_dir.display());

    let cancel = Cancel::new().map_err(|e| format!("cancel event: {e}"))?;
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let mut spec = ChildSpec::new(&exe);
    spec.args = vec!["--data-dir".into(), data_dir.clone().into()];
    // The supervisor and its agent end with the job once the window is over.
    spec.timeout = Some(START_WITHIN + UNLOCK_WITHIN + SETTLE + seconds + Duration::from_secs(60));
    spec.cancel = Some(Arc::clone(&cancel));
    spec.on_start = Some(Box::new(move |pid| {
        let _ = started_tx.send(pid);
    }));
    let running = std::thread::spawn(move || child::run(&spec));
    let result = started_rx
        .recv_timeout(START_WITHIN)
        .map_err(|_| format!("{} didn't start", exe.display()))
        .and_then(|supervisor| watch(supervisor, &data_dir, seconds));
    cancel.cancel();
    let ended = running.join().map_err(|_| "the run thread panicked")?;
    let (supervisor, agent) = result.map_err(|e| match ended {
        Ok(out) => format!(
            "{e}\nLaunch Deck ended {:?}; its output:\n{}{}",
            out.end, out.stdout.text, out.stderr.text
        ),
        Err(start) => format!("{e} ({start})"),
    })?;
    if run_value()? != run_value_before {
        return Err("Launch Deck changed the HKCU Run value while it was measured".into());
    }

    println!(
        "agent: peak private working set {}, CPU {:.3} % of 4 cores ({} ms in {:.0} s)",
        mib(agent.peak_memory),
        agent.cpu_percent(),
        agent.cpu_time.as_millis(),
        agent.window.as_secs_f64()
    );
    println!(
        "supervisor (reported, not judged): {} (budget {}), CPU {:.3} %",
        mib(supervisor.peak_memory),
        mib(SUPERVISOR_MEMORY),
        supervisor.cpu_percent()
    );
    let over = over_budget(&agent);
    for line in &over {
        println!("OVER BUDGET: {line}");
    }
    if over.is_empty() {
        println!("within budget");
    }
    Ok(over.is_empty())
}

/// Finds the agent, waits for the vault and for things to settle, then
/// measures the supervisor and the agent.
fn watch(
    supervisor: u32,
    data_dir: &std::path::Path,
    window: Duration,
) -> Result<(Measured, Measured), String> {
    let started = Instant::now();
    let agent = loop {
        let children = process::children(supervisor).map_err(|e| e.to_string())?;
        if let Some(pid) = agent_of(&children) {
            break pid;
        }
        if started.elapsed() > START_WITHIN {
            return Err("the supervisor started no agent".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    println!("supervisor {supervisor}, agent {agent}");
    let log = data_dir.join("logs").join("activity.log");
    let waiting = Instant::now();
    loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains(UNLOCKED) {
            break;
        }
        if waiting.elapsed() > UNLOCK_WITHIN {
            let vault = std::fs::read_to_string(data_dir.join("logs").join("vault.log"))
                .unwrap_or_default();
            return Err(format!(
                "the vault wasn't unlocked on this PC within {} s; vault.log:\n{vault}",
                UNLOCK_WITHIN.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!(
        "vault unlocked after {:.1} s; settling for {} s",
        started.elapsed().as_secs_f64(),
        SETTLE.as_secs()
    );
    std::thread::sleep(SETTLE);
    println!("measuring for {} s", window.as_secs());
    let still_the_agent =
        || process::children(supervisor).is_ok_and(|c| agent_of(&c) == Some(agent));
    let measured = perf_smoke::measure(&[supervisor, agent], window, still_the_agent)?;
    Ok((measured[0], measured[1]))
}

/// The supervisor's one Launch Deck child; a console host may sit beside it.
fn agent_of(children: &[process::Child]) -> Option<u32> {
    let mut ours = children
        .iter()
        .filter(|c| c.exe.eq_ignore_ascii_case("LaunchDeck.exe"));
    match (ours.next(), ours.next()) {
        (Some(one), None) => Some(one.pid),
        _ => None,
    }
}

fn number(text: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|_| format!("{text} isn't a number of seconds"))
}

/// A deliberately busy process for the tool's test.
fn spin(time: Duration) {
    let start = Instant::now();
    let mut n = 0u64;
    while start.elapsed() < time {
        n = n.wrapping_add(std::hint::black_box(1));
    }
    std::hint::black_box(n);
}
