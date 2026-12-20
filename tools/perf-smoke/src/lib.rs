//! The perf-smoke tool (DESIGN §15, FEAT-0032): Launch Deck's idle budget,
//! measured. The tool sets up a scratch data folder with ten jobs and a vault
//! that unlocks on this PC, starts `LaunchDeck.exe` through its supervisor,
//! waits for the agent to settle, then samples the agent's private working
//! set and CPU time for a minute. It fails when either is over its budget by
//! more than 20 %.

use std::path::Path;
use std::time::{Duration, Instant};

use launchdeck_platform_win::process;

/// DESIGN §15, for the agent with ten jobs and the vault unlocked.
pub const AGENT_MEMORY: u64 = 20 * MIB;
/// 0.2 % "on 4 cores": the share of four cores' time over the window,
/// whatever the machine running the tool has.
pub const AGENT_CPU_PERCENT: f64 = 0.2;
/// The supervisor's budget, reported but not judged (FEAT-0032).
pub const SUPERVISOR_MEMORY: u64 = 3 * MIB;
/// How far over a budget still passes.
pub const MARGIN: f64 = 1.2;
const CORES: f64 = 4.0;
const MIB: u64 = 1024 * 1024;

/// The test password every fixture starts with, so the secret-leak search
/// would find it (DESIGN §18).
pub const TEST_PASSWORD: &str = "test-password-perf-smoke";

/// What one process did over the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// The highest private working set sampled, in bytes.
    pub peak_memory: u64,
    /// CPU time used during the window.
    pub cpu_time: Duration,
    pub window: Duration,
}

impl Measured {
    /// The share of four cores' time used over the window, in percent.
    pub fn cpu_percent(&self) -> f64 {
        self.cpu_time.as_secs_f64() / (self.window.as_secs_f64() * CORES) * 100.0
    }
}

/// Samples processes once a second for `window`: the peak private working
/// set and the CPU time used. `alive` is asked after every sample, so a
/// process that was replaced (a restart) ends the measurement with an error.
pub fn measure(
    pids: &[u32],
    window: Duration,
    alive: impl Fn() -> bool,
) -> Result<Vec<Measured>, String> {
    let read =
        |pid: u32| process::usage(pid).map_err(|e| format!("process {pid} couldn't be read: {e}"));
    let first = pids
        .iter()
        .map(|&p| read(p))
        .collect::<Result<Vec<_>, _>>()?;
    let mut peak: Vec<u64> = first.iter().map(|u| u.private_working_set).collect();
    let start = Instant::now();
    let mut last = first.clone();
    loop {
        let left = window.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(Duration::from_secs(1)));
        for (i, &pid) in pids.iter().enumerate() {
            last[i] = read(pid)?;
            peak[i] = peak[i].max(last[i].private_working_set);
        }
        if !alive() {
            return Err("a measured process was replaced while it was measured".into());
        }
    }
    let elapsed = start.elapsed();
    Ok(first
        .iter()
        .zip(&last)
        .zip(&peak)
        .map(|((a, b), &peak_memory)| Measured {
            peak_memory,
            cpu_time: b.cpu_time.saturating_sub(a.cpu_time),
            window: elapsed,
        })
        .collect())
}

/// What is over the agent's budget plus the margin; empty when it passed.
pub fn over_budget(agent: &Measured) -> Vec<String> {
    let mut over = Vec::new();
    let memory_limit = (AGENT_MEMORY as f64 * MARGIN) as u64;
    if agent.peak_memory > memory_limit {
        over.push(format!(
            "memory: {} is over {} (the {} budget + 20 %)",
            mib(agent.peak_memory),
            mib(memory_limit),
            mib(AGENT_MEMORY)
        ));
    }
    let cpu_limit = AGENT_CPU_PERCENT * MARGIN;
    if agent.cpu_percent() > cpu_limit {
        over.push(format!(
            "CPU: {:.3} % is over {cpu_limit:.3} % (the {AGENT_CPU_PERCENT} % budget + 20 %)",
            agent.cpu_percent()
        ));
    }
    over
}

/// A byte count in MiB, as Task Manager counts its MB.
pub fn mib(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / MIB as f64)
}

/// The fixed ten jobs: eight scheduled scripts and two manual ones. Every
/// schedule is at `at` (hour, minute), which the caller puts hours away, so
/// nothing falls due while the agent is measured.
pub fn jobs_toml((hour, minute): (u8, u8)) -> String {
    let t = format!("{hour:02}:{minute:02}");
    let triggers = [
        format!("daily at {t}"),
        format!("daily at {t}"),
        format!("daily at {t}"),
        format!("daily at {t}"),
        format!("weekly mon-sun at {t}"),
        format!("weekly sat, sun at {t}"),
        format!("monthly 1, 15 at {t}"),
        format!("cron {minute} {hour} * * *"),
    ];
    let mut text = String::new();
    for (i, schedule) in triggers.iter().enumerate() {
        text.push_str(&format!(
            "[[job]]\nid = \"perf-{n:02}\"\nname = \"Scheduled {n}\"\nkind = \"macro.script\"\n\
             runtime = \"cmd\"\ncommand = 'exit 0'\ncatch_up = \"skip\"\n\
             triggers = [{{ schedule = \"{schedule}\" }}]\n\n",
            n = i + 1
        ));
    }
    for n in 9..=10 {
        text.push_str(&format!(
            "[[job]]\nid = \"perf-{n:02}\"\nname = \"Manual {n}\"\nkind = \"macro.script\"\n\
             runtime = \"cmd\"\ncommand = 'exit 0'\n\n"
        ));
    }
    text
}

/// Writes the jobs and a vault that this PC unlocks without asking, as a
/// user's "Remember on this PC" leaves it (ADR-016). `data_dir` must be new
/// or empty.
pub fn set_up(data_dir: &Path, at: (u8, u8)) -> Result<(), String> {
    use launchdeck_platform_win::dpapi::{self, ThisPc};
    use launchdeck_vault::{KdfParams, Vault};
    use secrecy::SecretString;

    if std::fs::read_dir(data_dir).is_ok_and(|mut d| d.next().is_some()) {
        return Err(format!(
            "{} isn't empty; give a new folder",
            data_dir.display()
        ));
    }
    let vault_dir = data_dir.join("vault");
    std::fs::create_dir_all(&vault_dir)
        .map_err(|e| format!("{} couldn't be made: {e}", vault_dir.display()))?;
    std::fs::write(data_dir.join("jobs.toml"), jobs_toml(at))
        .map_err(|e| format!("jobs.toml couldn't be written: {e}"))?;
    let pc = ThisPc::detect().map_err(|e| format!("unlock on this PC is unavailable: {e}"))?;
    let password = SecretString::from(TEST_PASSWORD);
    // The agent unlocks with this PC's key, never the password, so the
    // password's cost doesn't count; the cheapest one keeps the test quick.
    let mut vault =
        Vault::create(&password, KdfParams::MINIMUM).map_err(|e| format!("vault: {e}"))?;
    let wrapped = dpapi::wrap(vault.vault_key(), &pc).map_err(|e| format!("DPAPI: {e}"))?;
    std::fs::write(vault_dir.join(pc.file_name()), wrapped)
        .map_err(|e| format!("this PC's key couldn't be written: {e}"))?;
    vault.remember_pc(&pc.computer_name);
    vault
        .save(&vault_dir.join(launchdeck_vault::FILE_NAME))
        .map_err(|e| format!("vault: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measured(memory_mib: u64, cpu_ms: u64) -> Measured {
        Measured {
            peak_memory: memory_mib * MIB,
            cpu_time: Duration::from_millis(cpu_ms),
            window: Duration::from_secs(60),
        }
    }

    #[test]
    fn the_cpu_share_is_of_four_cores() {
        // 480 ms over a minute on four cores is 0.2 %.
        assert!((measured(1, 480).cpu_percent() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn within_budget_plus_twenty_percent_passes() {
        // 24 MB and 0.24 % are the limits; 576 ms is 0.24 %.
        assert!(over_budget(&measured(24, 576)).is_empty());
    }

    #[test]
    fn over_either_limit_fails_and_says_which() {
        let memory = over_budget(&measured(25, 0));
        assert_eq!(memory.len(), 1);
        assert!(memory[0].starts_with("memory"), "{memory:?}");
        let cpu = over_budget(&measured(1, 600));
        assert_eq!(cpu.len(), 1);
        assert!(cpu[0].starts_with("CPU"), "{cpu:?}");
    }
}
