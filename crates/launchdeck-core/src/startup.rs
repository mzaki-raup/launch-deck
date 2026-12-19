//! The startup journal and the Start-with-Windows decision (DESIGN §5.1,
//! §7, §12; docs/specs/startup.md). What Windows is asked to do lives in
//! `launchdeck-platform-win`; this is what is decided and what is written.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The journal's file, in the data folder's `state` folder.
pub const FILE: &str = "startup-journal.toml";

const FORMAT: u32 = 1;

/// How far a startup job got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Pending,
    Running,
    /// It succeeded.
    Done,
    /// A condition didn't hold. It had its turn, but nothing depends on it
    /// as on a job that succeeded (question 38).
    Skipped,
    /// It failed for good, or was blocked.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub state: Step,
}

/// `state\startup-journal.toml`: one startup sequence, step by step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    format: u32,
    /// The Windows logon the sequence ran in. After another logon nothing
    /// it did still holds: volumes are dismounted and programs are gone.
    pub session: String,
    /// Launch Deck was exited, or Windows ended the session: the next start
    /// is a new sequence, not a resumed one.
    pub closed: bool,
    #[serde(default, rename = "job")]
    pub jobs: Vec<Entry>,
}

/// What a start does with its startup jobs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub journal: Journal,
    /// The jobs to trigger, in `jobs.toml` order.
    pub run: Vec<String>,
    /// The jobs the interrupted sequence finished: not run again, and a
    /// satisfied dependency.
    pub done: Vec<String>,
    /// The earlier sequence was interrupted and this one goes on from it.
    pub resumed: bool,
}

/// Decides the sequence for `startup_jobs` (the enabled jobs with an
/// `at_startup` trigger). It goes on from `previous` only when that one was
/// not closed and belongs to this logon; then a job that is `done`,
/// `skipped` or `failed` keeps its state and is not run again (DESIGN §12.3).
pub fn plan(previous: Option<&Journal>, session: &str, startup_jobs: &[&str]) -> Plan {
    let earlier = previous.filter(|p| !p.closed && p.session == session);
    let mut plan = Plan {
        journal: Journal {
            format: FORMAT,
            session: session.to_string(),
            closed: false,
            jobs: Vec::with_capacity(startup_jobs.len()),
        },
        run: Vec::new(),
        done: Vec::new(),
        resumed: earlier.is_some(),
    };
    for id in startup_jobs {
        let before = earlier
            .and_then(|e| e.jobs.iter().find(|j| j.id == *id))
            .map(|j| j.state);
        let state = match before {
            Some(Step::Done) => {
                plan.done.push((*id).to_string());
                Step::Done
            }
            Some(kept @ (Step::Failed | Step::Skipped)) => kept,
            Some(Step::Pending | Step::Running) | None => {
                plan.run.push((*id).to_string());
                Step::Pending
            }
        };
        plan.journal.jobs.push(Entry {
            id: (*id).to_string(),
            state,
        });
    }
    plan
}

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("Couldn't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path} isn't a startup journal Launch Deck can read: {reason}")]
    Damaged { path: String, reason: String },
    #[error("Couldn't write {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
}

/// The journal at `path`; `None` when there is none.
pub fn read(path: &Path) -> Result<Option<Journal>, JournalError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(JournalError::Read {
                path: path.display().to_string(),
                source,
            });
        }
    };
    let damaged = |reason: String| JournalError::Damaged {
        path: path.display().to_string(),
        reason,
    };
    let journal: Journal = toml::from_str(&text).map_err(|e| damaged(e.message().to_string()))?;
    if journal.format != FORMAT {
        return Err(damaged(format!("its format is {}", journal.format)));
    }
    Ok(Some(journal))
}

/// Writes the whole journal: to a temporary file, flushed, then renamed
/// over the old one, so a crash leaves the old journal or the new one.
pub fn write(path: &Path, journal: &Journal) -> Result<(), JournalError> {
    let failed = |source: std::io::Error| JournalError::Write {
        path: path.display().to_string(),
        source,
    };
    let text = toml::to_string(journal).map_err(|e| failed(std::io::Error::other(e)))?;
    let tmp = path.with_extension("toml.tmp");
    let mut file = std::fs::File::create(&tmp).map_err(failed)?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(failed)?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(failed)
}

/// Marks the journal at `path` closed: a clean exit. No journal: nothing.
pub fn close(path: &Path) -> Result<(), JournalError> {
    let Some(mut journal) = read(path)? else {
        return Ok(());
    };
    journal.closed = true;
    write(path, &journal)
}

/// The open journal, for the one thread that writes it.
#[derive(Debug)]
pub struct JournalFile {
    path: PathBuf,
    journal: Journal,
}

impl JournalFile {
    /// Writes `journal` to `path` and keeps it for [`JournalFile::set`].
    pub fn begin(path: PathBuf, journal: Journal) -> Result<Self, JournalError> {
        write(&path, &journal)?;
        Ok(Self { path, journal })
    }

    /// Records how far `job` got. A job that isn't in the journal, or is
    /// there already: nothing is written.
    pub fn set(&mut self, job: &str, state: Step) -> Result<(), JournalError> {
        let Some(entry) = self.journal.jobs.iter_mut().find(|j| j.id == job) else {
            return Ok(());
        };
        if entry.state == state {
            return Ok(());
        }
        entry.state = state;
        write(&self.path, &self.journal)
    }
}

/// The value's name under the `Run` key.
pub const RUN_VALUE: &str = "LaunchDeck";

/// What the `Run` value should hold for this copy: its exe with
/// `--autostart`, and the data folder when one was named on the command
/// line, so that what Windows starts is what the user ran.
pub fn run_command(exe: &Path, data_dir: Option<&Path>) -> String {
    let mut command = format!("\"{}\" --autostart", exe.display());
    if let Some(dir) = data_dir {
        let dir = dir.display().to_string();
        // A backslash before the closing quote would make the quote part of
        // the argument (`"F:\"`), so the ones at the end are doubled.
        let slashes = dir.len() - dir.trim_end_matches('\\').len();
        command.push_str(&format!(" --data-dir \"{dir}{}\"", "\\".repeat(slashes)));
    }
    command
}

/// The exe a `Run` value starts: its first word, quoted or not.
pub fn run_value_exe(value: &str) -> &str {
    let value = value.trim_start();
    if let Some(rest) = value.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest);
    }
    // Unquoted, the path may hold spaces: it ends with its `.exe`.
    match value.to_ascii_lowercase().find(".exe") {
        Some(at) => &value[..at + 4],
        None => value.split([' ', '\t']).next().unwrap_or(value),
    }
}

/// What to do about the `Run` value at a start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Autostart {
    /// It is as it should be.
    Leave,
    /// Write this: the option is on and the value is missing, or points
    /// somewhere else (the folder was moved).
    Write(String),
    /// The option is off and the value is the one this copy would write,
    /// or starts an exe that is gone.
    Delete,
    /// The option is off and the value starts something else that exists:
    /// another copy of Launch Deck, or this exe with another data folder.
    /// It is left alone (question 58).
    LeaveOthers(String),
}

/// `current`: the `Run` value now. `exists`: whether a path is a file.
pub fn autostart(
    on: bool,
    current: Option<&str>,
    exe: &Path,
    data_dir: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Autostart {
    let wanted = run_command(exe, data_dir);
    match (on, current) {
        (true, Some(now)) if now == wanted => Autostart::Leave,
        (true, _) => Autostart::Write(wanted),
        (false, None) => Autostart::Leave,
        (false, Some(now)) => {
            let theirs = Path::new(run_value_exe(now));
            // Windows compares paths without regard to case.
            if now.eq_ignore_ascii_case(&wanted) || !exists(theirs) {
                Autostart::Delete
            } else {
                Autostart::LeaveOthers(theirs.display().to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal(session: &str, closed: bool, jobs: &[(&str, Step)]) -> Journal {
        Journal {
            format: FORMAT,
            session: session.into(),
            closed,
            jobs: jobs
                .iter()
                .map(|(id, state)| Entry {
                    id: (*id).into(),
                    state: *state,
                })
                .collect(),
        }
    }

    #[test]
    fn a_skipped_job_is_not_run_again_and_satisfies_nothing() {
        let before = journal(
            "s1",
            false,
            &[("mount", Step::Skipped), ("script", Step::Pending)],
        );
        let plan = plan(Some(&before), "s1", &["mount", "script"]);
        assert_eq!(plan.run, ["script"]);
        // Not in `done`: the script that depends on it is blocked, as it
        // was before the crash.
        assert!(plan.done.is_empty());
        assert_eq!(plan.journal.jobs[0].state, Step::Skipped);
    }

    const MIXED: &[(&str, Step)] = &[
        ("mount", Step::Done),
        ("share", Step::Failed),
        ("script", Step::Running),
        ("later", Step::Pending),
    ];
    const ALL: &[&str] = &["mount", "share", "script", "later", "new"];

    #[test]
    fn a_first_start_runs_every_startup_job() {
        let plan = plan(None, "s1", ALL);
        assert!(!plan.resumed);
        assert_eq!(plan.run, ALL);
        assert!(plan.done.is_empty());
        assert!(plan.journal.jobs.iter().all(|j| j.state == Step::Pending));
        assert!(!plan.journal.closed);
    }

    #[test]
    fn an_interrupted_sequence_goes_on_from_the_first_job_not_done() {
        let before = journal("s1", false, MIXED);
        let plan = plan(Some(&before), "s1", ALL);
        assert!(plan.resumed);
        // Done and failed keep their state; running, pending and a job that
        // is new in jobs.toml run.
        assert_eq!(plan.run, ["script", "later", "new"]);
        assert_eq!(plan.done, ["mount"]);
        assert_eq!(
            plan.journal,
            journal(
                "s1",
                false,
                &[
                    ("mount", Step::Done),
                    ("share", Step::Failed),
                    ("script", Step::Pending),
                    ("later", Step::Pending),
                    ("new", Step::Pending),
                ]
            )
        );
    }

    #[test]
    fn a_clean_exit_or_another_logon_starts_over() {
        for before in [journal("s1", true, MIXED), journal("s0", false, MIXED)] {
            let plan = plan(Some(&before), "s1", ALL);
            assert!(!plan.resumed);
            assert_eq!(plan.run, ALL);
            assert!(plan.done.is_empty());
        }
    }

    #[test]
    fn a_job_no_longer_a_startup_job_leaves_the_journal() {
        let before = journal("s1", false, MIXED);
        let plan = plan(Some(&before), "s1", &["later"]);
        assert_eq!(
            plan.journal,
            journal("s1", false, &[("later", Step::Pending)])
        );
    }

    #[test]
    fn the_journal_is_written_whole_and_read_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(FILE);
        assert_eq!(read(&path).expect("no file is no journal"), None);
        let mut file =
            JournalFile::begin(path.clone(), journal("s1", false, MIXED)).expect("writes");
        file.set("script", Step::Done).expect("writes");
        // Not in the journal: nothing happens.
        file.set("unknown", Step::Done).expect("ignored");
        let mut expected = journal("s1", false, MIXED);
        expected.jobs[2].state = Step::Done;
        assert_eq!(read(&path).expect("reads"), Some(expected.clone()));
        // Where it landed, and nothing left beside it.
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("lists")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, [FILE]);
        let text = std::fs::read_to_string(&path).expect("text");
        assert!(
            text.contains("[[job]]\nid = \"script\"\nstate = \"done\""),
            "{text}"
        );

        close(&path).expect("closes");
        expected.closed = true;
        assert_eq!(read(&path).expect("reads"), Some(expected));
        // Closing where there is no journal is nothing.
        close(&dir.path().join("none.toml")).expect("nothing to close");
    }

    #[test]
    fn a_damaged_journal_is_said_to_be_damaged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(FILE);
        for text in [
            "not toml [",
            "format = 2\nsession = \"s\"\nclosed = false\n",
            "format = 1\nsession = \"s\"\nclosed = false\n[[job]]\nid = \"a\"\nstate = \"sideways\"\n",
        ] {
            std::fs::write(&path, text).expect("writes");
            let err = read(&path).expect_err(text);
            assert!(matches!(err, JournalError::Damaged { .. }), "{err}");
            assert!(err.to_string().contains(FILE), "{err}");
        }
    }

    #[test]
    fn the_run_value_starts_this_copy_with_its_data_folder() {
        let exe = Path::new(r"E:\Tools\Launch Deck\LaunchDeck.exe");
        assert_eq!(
            run_command(exe, None),
            r#""E:\Tools\Launch Deck\LaunchDeck.exe" --autostart"#
        );
        let with_dir = run_command(exe, Some(Path::new(r"E:\scratch data")));
        assert_eq!(
            with_dir,
            r#""E:\Tools\Launch Deck\LaunchDeck.exe" --autostart --data-dir "E:\scratch data""#
        );
        assert_eq!(
            run_value_exe(&with_dir),
            r"E:\Tools\Launch Deck\LaunchDeck.exe"
        );
        assert_eq!(run_value_exe(r"C:\x\app.exe /background"), r"C:\x\app.exe");
        assert_eq!(
            run_value_exe(r"C:\Program Files\x\App.EXE /background"),
            r"C:\Program Files\x\App.EXE"
        );
        assert_eq!(run_value_exe("tool /x"), "tool");
        // A folder that ends in a backslash can't end the quotes early.
        assert!(run_command(exe, Some(Path::new("F:\\"))).ends_with(r#"--data-dir "F:\\""#));
        assert!(run_command(exe, Some(Path::new(r"E:\d\"))).ends_with(r#"--data-dir "E:\d\\""#));
        assert_eq!(run_value_exe(""), "");
    }

    #[test]
    fn the_run_value_is_written_fixed_left_or_deleted() {
        let exe = Path::new(r"E:\LD\LaunchDeck.exe");
        let ours = run_command(exe, None);
        let moved = run_command(Path::new(r"D:\Old\LaunchDeck.exe"), None);
        let all_exist = |_: &Path| true;
        let none_exist = |_: &Path| false;

        // On: missing or pointing elsewhere is written; right is left.
        assert_eq!(
            autostart(true, None, exe, None, all_exist),
            Autostart::Write(ours.clone())
        );
        assert_eq!(
            autostart(true, Some(&moved), exe, None, all_exist),
            Autostart::Write(ours.clone())
        );
        assert_eq!(
            autostart(true, Some(&ours), exe, None, all_exist),
            Autostart::Leave
        );
        // A data folder named now, and not when the value was written.
        assert!(matches!(
            autostart(true, Some(&ours), exe, Some(Path::new(r"E:\d")), all_exist),
            Autostart::Write(_)
        ));

        // Off: ours goes, whatever the case of the path.
        assert_eq!(
            autostart(false, None, exe, None, all_exist),
            Autostart::Leave
        );
        assert_eq!(
            autostart(false, Some(&ours), exe, None, all_exist),
            Autostart::Delete
        );
        assert_eq!(
            autostart(false, Some(&ours.to_uppercase()), exe, None, all_exist),
            Autostart::Delete
        );
        // This exe with another data folder is not this copy's value.
        let scratch = run_command(exe, Some(Path::new(r"E:\scratch")));
        assert_eq!(
            autostart(false, Some(&scratch), exe, None, all_exist),
            Autostart::LeaveOthers(r"E:\LD\LaunchDeck.exe".into())
        );
        // Another copy's stays while its exe exists.
        assert_eq!(
            autostart(false, Some(&moved), exe, None, all_exist),
            Autostart::LeaveOthers(r"D:\Old\LaunchDeck.exe".into())
        );
        assert_eq!(
            autostart(false, Some(&moved), exe, None, none_exist),
            Autostart::Delete
        );
    }
}
