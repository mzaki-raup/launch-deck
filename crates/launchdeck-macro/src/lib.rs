//! Script macros: which program runs a script job, and with which
//! arguments (DESIGN §9.1, docs/specs/scripts.md). Finds each runtime's
//! interpreter in the order question 9 set: the path on the job, the data
//! folder's `runtimes\`, then `PATH`. No Windows dependencies: it reads
//! folders and builds a command, and `launchdeck-platform-win` starts it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use launchdeck_core::jobs::{Runtime, ScriptJob};

/// Where interpreters are looked for.
#[derive(Debug, Clone, Default)]
pub struct Lookup {
    /// `LaunchDeckData\runtimes`: portable interpreters the user copied
    /// there. Only read.
    pub runtimes: PathBuf,
    /// The folders of `PATH`, in order.
    pub path: Vec<PathBuf>,
    /// `%ComSpec%`.
    pub comspec: Option<PathBuf>,
    /// `%SystemRoot%`, where Windows PowerShell lives.
    pub system_root: Option<PathBuf>,
}

impl Lookup {
    /// From the process environment, which the agent never changes.
    pub fn from_env(data_root: &Path) -> Self {
        Self {
            runtimes: data_root.join("runtimes"),
            path: std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
            comspec: std::env::var_os("ComSpec").map(PathBuf::from),
            system_root: std::env::var_os("SystemRoot").map(PathBuf::from),
        }
    }

    fn on_path(&self, exe: &str) -> Option<PathBuf> {
        self.path
            .iter()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.join(exe))
            .find(|p| p.is_file())
    }

    /// `runtimes\<folder>\<exe>`, or `runtimes\<folder>\bin\<exe>`.
    fn portable(&self, folder: &str, exe: &str) -> Option<PathBuf> {
        let dir = self.runtimes.join(folder);
        [dir.join(exe), dir.join("bin").join(exe)]
            .into_iter()
            .find(|p| p.is_file())
    }
}

/// What to start for a script job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Appended to the command line as written: `cmd /c`'s own syntax.
    pub raw_args: Option<String>,
    pub working_dir: Option<PathBuf>,
}

/// Why a script job can't be started. Each is a sentence for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Not retried: nothing changes until something is installed or the job
    /// is edited.
    #[error(
        "{name} wasn't found. Looked for {looked}. Install it, copy a portable one into the data folder's runtimes\\{folder} folder, or set interpreter in the job."
    )]
    NoInterpreter {
        name: &'static str,
        folder: &'static str,
        looked: String,
    },
    #[error("The interpreter set in the job, {0}, doesn't exist. Check interpreter in the job.")]
    InterpreterGone(String),
    /// Retried: the script may be on a drive that isn't there yet.
    #[error("The script {0} doesn't exist. Is its drive connected?")]
    ScriptGone(String),
    #[error("{0}")]
    Config(String),
}

impl Error {
    /// Whether a later attempt could go differently with nothing edited.
    pub fn retryable(&self) -> bool {
        matches!(self, Self::ScriptGone(_))
    }
}

/// An interpreter's names: for messages, under `runtimes\`, and on `PATH`.
struct Names {
    name: &'static str,
    folder: &'static str,
    exes: &'static [&'static str],
}

fn names(runtime: Runtime) -> Option<Names> {
    let (name, folder, exes): (_, _, &[&str]) = match runtime {
        Runtime::Powershell => ("Windows PowerShell", "powershell", &["powershell.exe"]),
        Runtime::Pwsh => ("PowerShell 7", "pwsh", &["pwsh.exe"]),
        // The launcher first: it picks the Python a script asks for.
        Runtime::Python => ("Python", "python", &["py.exe", "python.exe"]),
        Runtime::Node => ("Node.js", "node", &["node.exe"]),
        Runtime::Java => ("Java", "java", &["java.exe"]),
        Runtime::Cargo => ("cargo", "cargo", &["cargo.exe"]),
        Runtime::Cmd | Runtime::Batch | Runtime::Exe | Runtime::Custom => return None,
    };
    Some(Names { name, folder, exes })
}

/// The interpreter for `script`'s runtime: the job's own, then the
/// runtimes folder, then `PATH` (question 9). `None` for the runtimes that
/// have none to find (cmd, batch, exe).
pub fn interpreter(script: &ScriptJob, lookup: &Lookup) -> Result<Option<PathBuf>, Error> {
    if let Some(set) = &script.interpreter {
        let set = PathBuf::from(set);
        return match set.is_file() {
            true => Ok(Some(set)),
            false => Err(Error::InterpreterGone(set.display().to_string())),
        };
    }
    let Some(names) = names(script.runtime) else {
        return Ok(None);
    };
    // The launcher is no portable Python; there it is python.exe.
    let portable = names.exes.last().copied().unwrap_or_default();
    if let Some(found) = lookup.portable(names.folder, portable) {
        return Ok(Some(found));
    }
    if script.runtime == Runtime::Powershell
        && let Some(root) = &lookup.system_root
    {
        let own = root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if own.is_file() {
            return Ok(Some(own));
        }
    }
    if let Some(found) = names.exes.iter().find_map(|exe| lookup.on_path(exe)) {
        return Ok(Some(found));
    }
    Err(Error::NoInterpreter {
        name: names.name,
        folder: names.folder,
        looked: format!(
            "runtimes\\{}\\{portable} in the data folder, then {} on PATH",
            names.folder,
            names.exes.join(" and ")
        ),
    })
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// The program and arguments for one run of `script`, whose paths are
/// already expanded. Looks at the disk: the interpreter and the script
/// have to be there now.
pub fn command(script: &ScriptJob, lookup: &Lookup) -> Result<Command, Error> {
    let found = interpreter(script, lookup)?;
    let working_dir = script.working_dir.as_ref().map(PathBuf::from);
    if script.runtime == Runtime::Cmd {
        let Some(command) = &script.command else {
            return Err(Error::Config("the cmd runtime needs a command".into()));
        };
        let Some(program) = found.or_else(|| lookup.comspec.clone()) else {
            return Err(Error::Config(
                "%ComSpec% isn't set, so cmd.exe can't be found".into(),
            ));
        };
        return Ok(Command {
            program,
            args: Vec::new(),
            // `/s` with the whole command in quotes: cmd strips exactly
            // that pair and leaves the command's own quotes alone. `/d`:
            // no AutoRun.
            raw_args: Some(format!("/d /s /c \"{command}\"")),
            working_dir,
        });
    }
    let Some(file) = script.script.as_ref().map(PathBuf::from) else {
        return Err(Error::Config("this runtime needs a script".into()));
    };
    let project = script.runtime == Runtime::Cargo && file.is_dir();
    if !project && !file.is_file() {
        return Err(Error::ScriptGone(file.display().to_string()));
    }
    let user_args = script.args.iter().map(OsString::from);
    let os = |s: &str| OsString::from(s);
    let (program, args): (PathBuf, Vec<OsString>) = match (script.runtime, found) {
        (Runtime::Batch, Some(_)) => {
            return Err(Error::Config(
                "a batch file runs with Windows' own cmd.exe; remove interpreter from the job"
                    .into(),
            ));
        }
        // Started as itself: the standard library runs it through cmd.exe
        // and refuses arguments cmd would read as commands.
        (Runtime::Batch | Runtime::Exe, _) => (file.clone(), user_args.collect()),
        (Runtime::Powershell | Runtime::Pwsh, Some(exe)) => (
            exe,
            [
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ]
            .into_iter()
            .map(os)
            .chain([file.clone().into()])
            .chain(user_args)
            .collect(),
        ),
        (Runtime::Python | Runtime::Node, Some(exe)) => (
            exe,
            std::iter::once(file.clone().into())
                .chain(user_args)
                .collect(),
        ),
        (Runtime::Java, Some(exe)) => (
            exe,
            has_extension(&file, "jar")
                .then(|| os("-jar"))
                .into_iter()
                .chain([file.clone().into()])
                .chain(user_args)
                .collect(),
        ),
        (Runtime::Cargo, Some(exe)) if project => {
            let manifest = file.join("Cargo.toml");
            if !manifest.is_file() {
                return Err(Error::ScriptGone(manifest.display().to_string()));
            }
            (
                exe,
                ["run", "--release", "--manifest-path"]
                    .into_iter()
                    .map(os)
                    .chain([manifest.into(), os("--")])
                    .chain(user_args)
                    .collect(),
            )
        }
        (Runtime::Cargo, Some(exe)) => (
            exe,
            ["+nightly", "-Zscript"]
                .into_iter()
                .map(os)
                .chain([file.clone().into()])
                .chain(user_args)
                .collect(),
        ),
        (Runtime::Custom, Some(exe)) => {
            let template = script.template.as_deref().unwrap_or_default();
            (exe.clone(), custom(template, &exe, &file, &script.args)?)
        }
        (_, None) => {
            return Err(Error::Config(
                "the custom runtime needs interpreter and template".into(),
            ));
        }
        (Runtime::Cmd, _) => {
            return Err(Error::Config(
                "the cmd runtime runs a command, not a script".into(),
            ));
        }
    };
    Ok(Command {
        program,
        args,
        raw_args: None,
        // A project runs in its folder, a script in the folder it is in.
        working_dir: working_dir.or_else(|| match project {
            true => Some(file.clone()),
            false => file.parent().map(Path::to_path_buf),
        }),
    })
}

/// A custom runtime's arguments from its template (`{interpreter} {args}
/// {file}`): words separated by spaces, where `{args}` becomes the job's
/// arguments, `{file}` the script, and anything else is passed as written.
/// `{interpreter}` comes first and is the program.
fn custom(
    template: &str,
    interpreter: &Path,
    file: &Path,
    args: &[String],
) -> Result<Vec<OsString>, Error> {
    let mut words = template.split_whitespace();
    if words.next() != Some("{interpreter}") {
        return Err(Error::Config(
            "the template has to start with {interpreter}, like '{interpreter} {args} {file}'"
                .into(),
        ));
    }
    let mut out = Vec::new();
    for word in words {
        match word {
            "{args}" => out.extend(args.iter().map(OsString::from)),
            "{file}" => out.push(file.into()),
            "{interpreter}" => out.push(interpreter.into()),
            literal => out.push(literal.into()),
        }
    }
    Ok(out)
}

/// One command-line string from arguments, quoted by the rules Windows
/// programs read them back with (`CommandLineToArgvW`). For a run as
/// admin, which Windows starts from a single string.
pub fn command_line(args: &[OsString]) -> String {
    let mut line = String::new();
    for arg in args {
        let arg = arg.to_string_lossy();
        if !line.is_empty() {
            line.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            line.push_str(&arg);
            continue;
        }
        line.push('"');
        let mut backslashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    // Each backslash before a quote is doubled, and the
                    // quote itself escaped.
                    line.extend(std::iter::repeat_n('\\', backslashes + 1));
                    backslashes = 0;
                }
                _ => backslashes = 0,
            }
            line.push(c);
        }
        // Those before the closing quote are doubled too.
        line.extend(std::iter::repeat_n('\\', backslashes));
        line.push('"');
    }
    line
}

/// Characters `cmd.exe` reads as syntax. A batch file run as admin can't
/// take an argument holding one: Windows hands the line to cmd unescaped.
pub fn unsafe_for_cmd(arg: &str) -> bool {
    arg.contains(['"', '&', '|', '<', '>', '^', '%', '!', '\r', '\n'])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use launchdeck_core::jobs::Window;

    use super::*;

    fn job(runtime: Runtime, script: Option<&Path>) -> ScriptJob {
        ScriptJob {
            runtime,
            command: None,
            script: script.map(|p| p.display().to_string()),
            args: vec!["one".into(), "two words".into()],
            working_dir: None,
            env: BTreeMap::new(),
            secret_env: BTreeMap::new(),
            window: Window::Hidden,
            timeout: None,
            success_codes: vec![0],
            final_codes: Vec::new(),
            interpreter: None,
            template: None,
            run_as_admin: false,
            detach: false,
        }
    }

    /// A data folder, a folder on `PATH` and a scripts folder, all empty.
    struct World {
        dir: tempfile::TempDir,
        lookup: Lookup,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().expect("temp dir");
        for folder in ["data/runtimes", "path", "windows", "scripts"] {
            std::fs::create_dir_all(dir.path().join(folder)).expect("a folder");
        }
        let lookup = Lookup {
            runtimes: dir.path().join("data/runtimes"),
            // An empty entry, as a PATH ending in `;` has.
            path: vec![PathBuf::new(), dir.path().join("path")],
            comspec: Some(dir.path().join("windows/cmd.exe")),
            system_root: Some(dir.path().join("windows")),
        };
        World { dir, lookup }
    }

    impl World {
        fn file(&self, relative: &str) -> PathBuf {
            let path = self.dir.path().join(relative);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("folders");
            std::fs::write(&path, b"").expect("a file");
            path
        }
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn each_runtime_is_found_on_path_and_gets_its_arguments() {
        let w = world();
        for (runtime, exe, script, before) in [
            (
                Runtime::Powershell,
                "powershell.exe",
                "scripts/a.ps1",
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ][..],
            ),
            (
                Runtime::Pwsh,
                "pwsh.exe",
                "scripts/a.ps1",
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ],
            ),
            (Runtime::Python, "python.exe", "scripts/a.py", &[]),
            (Runtime::Node, "node.exe", "scripts/a.mjs", &[]),
            (Runtime::Java, "java.exe", "scripts/A.java", &[]),
            (Runtime::Java, "java.exe", "scripts/a.JAR", &["-jar"]),
            (
                Runtime::Cargo,
                "cargo.exe",
                "scripts/a.rs",
                &["+nightly", "-Zscript"],
            ),
        ] {
            let exe = w.file(&format!("path/{exe}"));
            let script = w.file(script);
            let command = command(&job(runtime, Some(&script)), &w.lookup).expect("found");
            assert_eq!(command.program, exe, "{runtime:?}");
            let mut expected: Vec<String> = before.iter().map(|s| s.to_string()).collect();
            expected.extend([
                script.display().to_string(),
                "one".into(),
                "two words".into(),
            ]);
            assert_eq!(strings(&command.args), expected, "{runtime:?}");
            assert_eq!(command.raw_args, None);
            // A script runs in the folder it is in.
            assert_eq!(command.working_dir.as_deref(), script.parent());
        }
    }

    #[test]
    fn the_job_then_the_runtimes_folder_then_path() {
        let w = world();
        let script = w.file("scripts/a.py");
        let mut python = job(Runtime::Python, Some(&script));

        let error = command(&python, &w.lookup).expect_err("nowhere");
        assert!(!error.retryable());
        assert_eq!(
            error.to_string(),
            r"Python wasn't found. Looked for runtimes\python\python.exe in the data folder, then py.exe and python.exe on PATH. Install it, copy a portable one into the data folder's runtimes\python folder, or set interpreter in the job."
        );

        let on_path = w.file("path/python.exe");
        assert_eq!(
            command(&python, &w.lookup).expect("on PATH").program,
            on_path
        );
        // The launcher wins over python.exe on PATH.
        let launcher = w.file("path/py.exe");
        assert_eq!(
            command(&python, &w.lookup).expect("launcher").program,
            launcher
        );
        // A portable one wins over PATH.
        let portable = w.file("data/runtimes/python/python.exe");
        assert_eq!(
            command(&python, &w.lookup).expect("portable").program,
            portable
        );
        // The job's own wins over everything.
        let own = w.file("elsewhere/python313.exe");
        python.interpreter = Some(own.display().to_string());
        assert_eq!(command(&python, &w.lookup).expect("the job's").program, own);

        // One that is set and gone is said, not looked for elsewhere.
        std::fs::remove_file(&own).expect("removes");
        let error = command(&python, &w.lookup).expect_err("gone");
        assert!(!error.retryable());
        assert!(
            error.to_string().contains("python313.exe, doesn't exist"),
            "{error}"
        );
    }

    #[test]
    fn a_portable_runtime_may_keep_its_exe_in_bin() {
        let w = world();
        let script = w.file("scripts/A.java");
        let java = w.file("data/runtimes/java/bin/java.exe");
        let found = command(&job(Runtime::Java, Some(&script)), &w.lookup).expect("found");
        assert_eq!(found.program, java);
    }

    #[test]
    fn windows_powershell_is_found_in_windows_before_path() {
        let w = world();
        let script = w.file("scripts/a.ps1");
        w.file("path/powershell.exe");
        let own = w.file(r"windows/System32/WindowsPowerShell/v1.0/powershell.exe");
        let found = command(&job(Runtime::Powershell, Some(&script)), &w.lookup).expect("found");
        assert_eq!(found.program, own);
    }

    #[test]
    fn cmd_runs_its_command_through_comspec() {
        let w = world();
        let mut cmd = job(Runtime::Cmd, None);
        cmd.command = Some(r#"echo "a b" & dir"#.into());
        let command = command(&cmd, &w.lookup).expect("builds");
        assert_eq!(command.program, w.dir.path().join("windows/cmd.exe"));
        assert_eq!(
            command.raw_args.as_deref(),
            Some(r#"/d /s /c "echo "a b" & dir""#)
        );
        assert!(command.args.is_empty());
        assert_eq!(command.working_dir, None);
    }

    #[test]
    fn a_batch_file_and_an_exe_are_started_as_themselves() {
        let w = world();
        for (runtime, name) in [
            (Runtime::Batch, "scripts/go.bat"),
            (Runtime::Exe, "scripts/tool.exe"),
        ] {
            let script = w.file(name);
            let command = command(&job(runtime, Some(&script)), &w.lookup).expect("builds");
            assert_eq!(command.program, script);
            assert_eq!(strings(&command.args), ["one", "two words"]);
        }
        let script = w.file("scripts/go.bat");
        let mut batch = job(Runtime::Batch, Some(&script));
        batch.interpreter = Some(w.file("windows/cmd.exe").display().to_string());
        let error = command(&batch, &w.lookup).expect_err("refused");
        assert!(error.to_string().contains("remove interpreter"), "{error}");
    }

    #[test]
    fn a_cargo_project_runs_from_its_manifest_in_its_folder() {
        let w = world();
        let cargo = w.file("path/cargo.exe");
        let created = w.file("scripts/tool/Cargo.toml");
        let project = created.parent().expect("a folder");
        let manifest = project.join("Cargo.toml");
        let command = command(&job(Runtime::Cargo, Some(project)), &w.lookup).expect("builds");
        assert_eq!(command.program, cargo);
        assert_eq!(
            strings(&command.args),
            [
                "run",
                "--release",
                "--manifest-path",
                &manifest.display().to_string(),
                "--",
                "one",
                "two words"
            ]
        );
        assert_eq!(command.working_dir.as_deref(), Some(project));
        // A folder that is no project.
        let empty = w.dir.path().join("scripts");
        let error = super::command(&job(Runtime::Cargo, Some(&empty)), &w.lookup).expect_err("no");
        assert!(
            error.to_string().contains("Cargo.toml doesn't exist"),
            "{error}"
        );
    }

    #[test]
    fn a_custom_runtime_follows_its_template() {
        let w = world();
        let script = w.file("scripts/a.lua");
        let lua = w.file("tools/lua.exe");
        let mut custom = job(Runtime::Custom, Some(&script));
        custom.interpreter = Some(lua.display().to_string());
        custom.template = Some("{interpreter} -q {args} -- {file}".into());
        let command = command(&custom, &w.lookup).expect("builds");
        assert_eq!(command.program, lua);
        assert_eq!(
            strings(&command.args),
            [
                "-q",
                "one",
                "two words",
                "--",
                &script.display().to_string()
            ]
        );
        custom.template = Some("{file} {interpreter}".into());
        let error = super::command(&custom, &w.lookup).expect_err("refused");
        assert!(
            error
                .to_string()
                .contains("has to start with {interpreter}"),
            "{error}"
        );
    }

    #[test]
    fn a_missing_script_is_retried_and_a_set_working_folder_is_kept() {
        let w = world();
        w.file("path/node.exe");
        let gone = w.dir.path().join("scripts/gone.js");
        let error = command(&job(Runtime::Node, Some(&gone)), &w.lookup).expect_err("gone");
        assert!(error.retryable());
        assert!(
            error.to_string().contains("gone.js doesn't exist"),
            "{error}"
        );

        let script = w.file("scripts/a.js");
        let mut node = job(Runtime::Node, Some(&script));
        node.working_dir = Some(w.dir.path().display().to_string());
        let command = command(&node, &w.lookup).expect("builds");
        assert_eq!(command.working_dir.as_deref(), Some(w.dir.path()));
    }

    #[test]
    fn a_command_line_reads_back_as_the_same_arguments() {
        let line =
            |args: &[&str]| command_line(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(line(&["a", "b c", ""]), r#"a "b c" """#);
        assert_eq!(
            line(&[r"C:\dir\", r"C:\my dir\"]),
            r#"C:\dir\ "C:\my dir\\""#
        );
        assert_eq!(line(&[r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(line(&[r#"a\"b"#]), r#""a\\\"b""#);
    }

    #[test]
    fn cmd_syntax_in_an_argument_is_noticed() {
        assert!(!unsafe_for_cmd(r"C:\my files\a-b_c.txt"));
        for bad in ["a&b", "50%", "a|b", "x>y", "say \"hi\"", "a^b", "!x!"] {
            assert!(unsafe_for_cmd(bad), "{bad}");
        }
    }
}
