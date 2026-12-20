//! The command line (DESIGN §3). M0 has `--data-dir`, `--agent`,
//! `--version`, `--help` and `--self-test`, and M1 adds `--autostart`,
//! `--safe-mode`, and the two options only the supervisor gives the agent,
//! `--heartbeat` and `--restarted`, and `--vault-add`; the other roles arrive with the
//! milestone that builds them. An unknown option is named, never ignored.

use std::path::PathBuf;

/// What this run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No mode flag: the supervisor, which starts the agent and watches it
    /// (DESIGN §12.2).
    Default,
    /// The agent on its own, or as started by the supervisor.
    Agent,
    /// Started by Windows at logon: the supervisor, after the start delay.
    Autostart,
    Version,
    Help,
    SelfTest,
    /// Asks the running agent to open its add-entry window (FEAT-0033).
    VaultAdd,
    /// Debug builds only: a deliberate panic after logging starts, to check
    /// the crash report by hand (FEAT-0003).
    #[cfg(debug_assertions)]
    DebugPanic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub mode: Mode,
    pub data_dir: Option<PathBuf>,
    /// Only manual runs (DESIGN §12.3).
    pub safe_mode: bool,
    /// The supervisor's pipe: given by the supervisor to the agent it starts.
    pub heartbeat: Option<String>,
    /// The supervisor started this agent again after a problem, and the user
    /// is to be told.
    pub restarted: bool,
}

pub const USAGE: &str = "\
Usage: LaunchDeck.exe [option] [--data-dir <folder>]

  (none)               Start Launch Deck in the tray, restarted if it crashes
  --agent              The tray on its own, with nothing to restart it (for debugging)
  --autostart          As (none), after the start delay; what Start with Windows runs
  --safe-mode          With (none) or --agent: nothing runs unless you start it
  --self-test          Check the data folder, the config and logging; no window
  --vault-add          Open the running Launch Deck's window for adding a vault entry
  --version            Print the version
  --help               Print this help
  --data-dir <folder>  Use this data folder instead of LaunchDeckData beside the exe
";

/// Parses the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Cli, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut mode = None;
    let mut data_dir = None;
    let mut safe_mode = false;
    let mut heartbeat = None;
    let mut restarted = false;
    let mut args = args.into_iter().map(Into::into);
    while let Some(arg) = args.next() {
        let next_mode = match arg.as_str() {
            "--agent" => Mode::Agent,
            "--autostart" => Mode::Autostart,
            "--version" => Mode::Version,
            "--help" | "-h" | "/?" => Mode::Help,
            "--self-test" => Mode::SelfTest,
            "--vault-add" => Mode::VaultAdd,
            #[cfg(debug_assertions)]
            "--debug-panic" => Mode::DebugPanic,
            "--safe-mode" => {
                safe_mode = true;
                continue;
            }
            "--restarted" => {
                restarted = true;
                continue;
            }
            "--heartbeat" => {
                let value = args
                    .next()
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("--heartbeat needs a pipe after it")?;
                heartbeat = Some(value);
                continue;
            }
            "--data-dir" => {
                let value = args
                    .next()
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or("--data-dir needs a folder after it")?;
                if data_dir.replace(PathBuf::from(value)).is_some() {
                    return Err("--data-dir is given more than once".into());
                }
                continue;
            }
            other => return Err(format!("unknown option {other}")),
        };
        if let Some(previous) = mode.replace(next_mode) {
            return Err(format!(
                "{} and {arg} can't be used together",
                flag(previous)
            ));
        }
    }
    let mode = mode.unwrap_or(Mode::Default);
    if safe_mode && !matches!(mode, Mode::Default | Mode::Agent | Mode::Autostart) {
        return Err(format!("--safe-mode can't be used with {}", flag(mode)));
    }
    if mode == Mode::VaultAdd && data_dir.is_some() {
        return Err(
            "--data-dir can't be used with --vault-add: the running Launch Deck uses its own data folder"
                .into(),
        );
    }
    if (heartbeat.is_some() || restarted) && mode != Mode::Agent {
        return Err(
            "--heartbeat and --restarted are given by the supervisor to --agent only".into(),
        );
    }
    Ok(Cli {
        mode,
        data_dir,
        safe_mode,
        heartbeat,
        restarted,
    })
}

fn flag(mode: Mode) -> &'static str {
    match mode {
        Mode::Default => "",
        Mode::Agent => "--agent",
        Mode::Autostart => "--autostart",
        Mode::Version => "--version",
        Mode::Help => "--help",
        Mode::SelfTest => "--self-test",
        Mode::VaultAdd => "--vault-add",
        #[cfg(debug_assertions)]
        Mode::DebugPanic => "--debug-panic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(args: &[&str]) -> Cli {
        parse(args.iter().copied()).expect("parses")
    }

    fn err(args: &[&str]) -> String {
        parse(args.iter().copied()).expect_err("refused")
    }

    #[test]
    fn modes_and_the_data_dir() {
        assert_eq!(ok(&[]).mode, Mode::Default);
        assert_eq!(ok(&["--agent"]).mode, Mode::Agent);
        assert_eq!(ok(&["--autostart"]).mode, Mode::Autostart);
        // As the Run value has it.
        let at_logon = ok(&["--autostart", "--data-dir", r"E:\d d"]);
        assert_eq!(at_logon.mode, Mode::Autostart);
        assert_eq!(at_logon.data_dir, Some(PathBuf::from(r"E:\d d")));
        assert_eq!(ok(&["--version"]).mode, Mode::Version);
        assert_eq!(ok(&["/?"]).mode, Mode::Help);
        let cli = ok(&["--data-dir", r"D:\x", "--self-test"]);
        assert_eq!(cli.mode, Mode::SelfTest);
        assert_eq!(cli.data_dir, Some(PathBuf::from(r"D:\x")));
    }

    #[test]
    fn safe_mode_and_what_the_supervisor_gives_the_agent() {
        assert!(ok(&["--safe-mode"]).safe_mode);
        assert_eq!(ok(&["--safe-mode"]).mode, Mode::Default);
        assert!(ok(&["--agent", "--safe-mode"]).safe_mode);
        assert!(!ok(&["--agent"]).safe_mode);
        // As the supervisor starts it.
        let agent = ok(&[
            "--agent",
            "--data-dir",
            r"E:\d",
            "--safe-mode",
            "--restarted",
            "--heartbeat",
            r"\\.\pipe\LaunchDeck-heartbeat-00",
        ]);
        assert_eq!(agent.mode, Mode::Agent);
        assert!(agent.safe_mode && agent.restarted);
        assert_eq!(
            agent.heartbeat.as_deref(),
            Some(r"\\.\pipe\LaunchDeck-heartbeat-00")
        );
        assert_eq!(
            err(&["--self-test", "--safe-mode"]),
            "--safe-mode can't be used with --self-test"
        );
        assert_eq!(
            err(&["--heartbeat", "p"]),
            "--heartbeat and --restarted are given by the supervisor to --agent only"
        );
        assert_eq!(
            err(&["--agent", "--heartbeat"]),
            "--heartbeat needs a pipe after it"
        );
    }

    #[test]
    fn vault_add_hands_over_and_takes_no_data_folder() {
        assert_eq!(ok(&["--vault-add"]).mode, Mode::VaultAdd);
        assert_eq!(
            err(&["--vault-add", "--data-dir", r"D:\x"]),
            "--data-dir can't be used with --vault-add: the running Launch Deck uses its own data folder"
        );
        assert_eq!(
            err(&["--vault-add", "--safe-mode"]),
            "--safe-mode can't be used with --vault-add"
        );
        assert_eq!(
            err(&["--agent", "--vault-add"]),
            "--agent and --vault-add can't be used together"
        );
    }

    #[test]
    fn mistakes_are_named() {
        assert_eq!(err(&["--verison"]), "unknown option --verison");
        assert_eq!(err(&["--data-dir"]), "--data-dir needs a folder after it");
        assert_eq!(
            err(&["--data-dir", "--agent"]),
            "--data-dir needs a folder after it"
        );
        assert_eq!(
            err(&["--data-dir", "a", "--data-dir", "b"]),
            "--data-dir is given more than once"
        );
        assert_eq!(
            err(&["--agent", "--self-test"]),
            "--agent and --self-test can't be used together"
        );
    }
}
