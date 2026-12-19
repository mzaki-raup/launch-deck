//! The command line (DESIGN §3). M0 has `--data-dir`, `--agent`,
//! `--version`, `--help` and `--self-test`, and M1 adds `--autostart`; the
//! other roles arrive with the milestone that builds them. An unknown option is named, never ignored.

use std::path::PathBuf;

/// What this run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No mode flag. The supervisor arrives in M1; until then a plain run is
    /// the agent.
    Default,
    Agent,
    /// Started by Windows at logon: the agent, after the start delay.
    Autostart,
    Version,
    Help,
    SelfTest,
    /// Debug builds only: a deliberate panic after logging starts, to check
    /// the crash report by hand (FEAT-0003).
    #[cfg(debug_assertions)]
    DebugPanic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub mode: Mode,
    pub data_dir: Option<PathBuf>,
}

pub const USAGE: &str = "\
Usage: LaunchDeck.exe [option] [--data-dir <folder>]

  (none)               Start Launch Deck in the tray
  --agent              The same, without a supervisor (the supervisor arrives in M1)
  --autostart          The same, after the start delay; what Start with Windows runs
  --self-test          Check the data folder, the config and logging; no window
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
    let mut args = args.into_iter().map(Into::into);
    while let Some(arg) = args.next() {
        let next_mode = match arg.as_str() {
            "--agent" => Mode::Agent,
            "--autostart" => Mode::Autostart,
            "--version" => Mode::Version,
            "--help" | "-h" | "/?" => Mode::Help,
            "--self-test" => Mode::SelfTest,
            #[cfg(debug_assertions)]
            "--debug-panic" => Mode::DebugPanic,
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
    Ok(Cli {
        mode: mode.unwrap_or(Mode::Default),
        data_dir,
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
