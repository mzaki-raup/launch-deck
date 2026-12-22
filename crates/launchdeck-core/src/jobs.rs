//! `jobs.toml`: the job model, loading and validation (DESIGN §4, §10;
//! docs/specs/jobs.md). Every error names the file, the line and the column.
//!
//! The file is read into one flat table per job (`RawJob`) with
//! `deny_unknown_fields` and `Spanned` positions, then checked per kind. No
//! serde `tag`, `untagged` or `flatten`: those buffer the input, which loses
//! the positions and turns `deny_unknown_fields` off.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use toml::Spanned;

use crate::schedule::Schedule;
use crate::{duration, paths};

/// The newest `jobs.toml` format this build understands.
pub const FORMAT: u32 = 1;

pub const FILE_NAME: &str = "jobs.toml";

/// Why `jobs.toml` can't be used.
#[derive(Debug, thiserror::Error)]
pub enum JobsError {
    #[error("Couldn't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path}, line {line}, column {column}: {message}")]
    Invalid {
        path: String,
        line: usize,
        column: usize,
        message: String,
    },
    #[error(
        "{path} has format {found}, which is newer than this Launch Deck understands ({FORMAT}). Use a newer Launch Deck, or restore an older copy of the file."
    )]
    TooNew { path: String, found: u32 },
}

/// Every job, in the order the file lists them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Jobs {
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub triggers: Vec<Trigger>,
    pub conditions: Conditions,
    pub depends_on: Vec<String>,
    pub catch_up: CatchUp,
    /// The job's own delay between retries; the counts are fixed (DESIGN §4.4).
    pub retry_delay: Option<Duration>,
    pub notify_on_failure: bool,
    /// The line of the job's `[[job]]` table, for messages.
    pub line: usize,
    pub work: Work,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    AtStartup,
    Schedule(Schedule),
    After { job: String, outcome: AfterOutcome },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AfterOutcome {
    Success,
    Failure,
    Any,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conditions {
    pub on_ac_power: Option<bool>,
    pub path_exists: Option<String>,
    pub host_reachable: Option<String>,
    pub idle_for: Option<Duration>,
    /// A network's name as Windows shows it; matched whatever its case.
    pub network_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatchUp {
    #[default]
    Once,
    Skip,
}

/// What a run of the job does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    VeraCrypt(VeraCryptJob),
    Share(ShareJob),
    Script(ScriptJob),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MountAction {
    #[default]
    Mount,
    Dismount,
}

/// Paths are kept as written; [`paths::expand`] runs when the job runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeraCryptJob {
    pub action: MountAction,
    pub volume: Option<String>,
    pub letter: char,
    pub vault_entry: Option<String>,
    pub truecrypt: bool,
    pub read_only: bool,
    pub removable: bool,
    pub veracrypt_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareJob {
    pub action: MountAction,
    pub path: String,
    pub letter: Option<char>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Cmd,
    Batch,
    Powershell,
    Pwsh,
    Python,
    Node,
    Java,
    Cargo,
    Exe,
    Custom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Window {
    #[default]
    Hidden,
    Visible,
    Minimized,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptJob {
    pub runtime: Runtime,
    pub command: Option<String>,
    pub script: Option<String>,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub env: BTreeMap<String, String>,
    /// Environment variable → vault `generic_secret` name. Names only.
    pub secret_env: BTreeMap<String, String>,
    pub window: Window,
    /// `None` means no timeout (`"0"`).
    pub timeout: Option<Duration>,
    pub success_codes: Vec<i64>,
    pub final_codes: Vec<i64>,
    pub interpreter: Option<String>,
    pub template: Option<String>,
    pub run_as_admin: bool,
    /// Started outside the run and left running (question 26).
    pub detach: bool,
}

impl Job {
    /// The job with every path as this run uses it: tokens filled in, and a
    /// relative path made relative to the data folder (DESIGN §10.4). A
    /// share's UNC path is not a path of ours and stays as written.
    pub fn expanded(&self, values: &paths::TokenValues, data_root: &str) -> Self {
        let expand = |path: &mut Option<String>| {
            if let Some(p) = path {
                *p = paths::expand(p, values, data_root);
            }
        };
        let mut job = self.clone();
        expand(&mut job.conditions.path_exists);
        match &mut job.work {
            Work::VeraCrypt(v) => {
                expand(&mut v.volume);
                expand(&mut v.veracrypt_path);
            }
            Work::Script(s) => {
                expand(&mut s.script);
                expand(&mut s.working_dir);
                expand(&mut s.interpreter);
            }
            Work::Share(_) => {}
        }
        job
    }
}

const DEFAULT_SCRIPT_TIMEOUT: Duration = Duration::from_secs(600);

impl Jobs {
    /// Whether an enabled job names a vault entry, which decides whether the
    /// unlock window shows at start (Q22).
    pub fn use_the_vault(&self) -> bool {
        self.jobs
            .iter()
            .filter(|j| j.enabled)
            .any(|j| match &j.work {
                Work::VeraCrypt(v) => v.vault_entry.is_some(),
                Work::Script(s) => !s.secret_env.is_empty(),
                Work::Share(_) => false,
            })
    }
}

// ---- The file as written ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    format: Option<Spanned<u32>>,
    #[serde(default)]
    job: Vec<Spanned<RawJob>>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
enum RawKind {
    #[serde(rename = "mount")]
    Mount,
    #[serde(rename = "macro.script")]
    Script,
    #[serde(rename = "sync")]
    Sync,
    #[serde(rename = "macro.input")]
    Input,
    #[serde(rename = "macro.keepawake")]
    KeepAwake,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum RawTarget {
    Veracrypt,
    Share,
}

type S<T> = Option<Spanned<T>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawJob {
    id: Spanned<String>,
    name: Spanned<String>,
    kind: Spanned<RawKind>,
    enabled: Option<bool>,
    #[serde(default)]
    triggers: Vec<Spanned<RawTrigger>>,
    conditions: S<RawConditions>,
    #[serde(default)]
    depends_on: Vec<Spanned<String>>,
    catch_up: Option<CatchUp>,
    retry: S<RawRetry>,
    notify: S<RawNotify>,
    // mount
    target: S<RawTarget>,
    action: S<MountAction>,
    volume: S<String>,
    letter: S<String>,
    vault_entry: S<String>,
    truecrypt: S<bool>,
    read_only: S<bool>,
    removable: S<bool>,
    veracrypt_path: S<String>,
    path: S<String>,
    // macro.script
    runtime: S<Runtime>,
    command: S<String>,
    script: S<String>,
    args: S<Vec<String>>,
    working_dir: S<String>,
    env: S<BTreeMap<String, String>>,
    secret_env: S<BTreeMap<String, String>>,
    window: S<Window>,
    timeout: S<String>,
    success_codes: S<Vec<i64>>,
    final_codes: S<Vec<i64>>,
    interpreter: S<String>,
    template: S<String>,
    run_as_admin: S<bool>,
    detach: S<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTrigger {
    at_startup: S<bool>,
    schedule: S<String>,
    after: S<String>,
    outcome: S<AfterOutcome>,
    realtime: S<toml::Value>,
    hotkey: S<toml::Value>,
    on_event: S<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConditions {
    on_ac_power: Option<bool>,
    path_exists: S<String>,
    host_reachable: S<String>,
    idle_for: S<String>,
    network_name: S<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRetry {
    delay: S<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNotify {
    on_failure: bool,
}

// ---- Loading ----

/// Loads `<data>\jobs.toml`; a missing file means no jobs.
pub fn load(data_root: &Path) -> Result<Jobs, JobsError> {
    let path = data_root.join(FILE_NAME);
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Jobs::default()),
        Err(source) => {
            return Err(JobsError::Read {
                path: shown,
                source,
            });
        }
    };
    parse(&text, &shown)
}

/// Parses and checks the text of a `jobs.toml`; `shown` names it in errors.
pub fn parse(text: &str, shown: &str) -> Result<Jobs, JobsError> {
    let at = At { text, path: shown };
    let raw: RawFile = toml::from_str(text)
        .map_err(|e| at.error(e.span().unwrap_or(0..0), e.message().trim_end().to_string()))?;
    if let Some(format) = &raw.format
        && *format.get_ref() > FORMAT
    {
        return Err(JobsError::TooNew {
            path: shown.to_string(),
            found: *format.get_ref(),
        });
    }

    let mut jobs = Vec::with_capacity(raw.job.len());
    let mut ids: HashMap<&str, usize> = HashMap::with_capacity(raw.job.len());
    let mut names: HashMap<String, usize> = HashMap::with_capacity(raw.job.len());
    for (index, job) in raw.job.iter().enumerate() {
        let job = job.get_ref();
        let id = job.id.get_ref();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            return Err(at.error(
                job.id.span(),
                "a job's id must be non-empty, with no spaces".into(),
            ));
        }
        if let Some(&first) = ids.get(id.as_str()) {
            return Err(at.error(
                job.id.span(),
                format!(
                    "the id '{id}' is already used by the job at line {}",
                    jobs_line(&at, &raw.job[first])
                ),
            ));
        }
        ids.insert(id, index);
        let name = job.name.get_ref();
        if name.trim().is_empty() {
            return Err(at.error(job.name.span(), format!("job '{id}' needs a name")));
        }
        if let Some(&first) = names.get(&name.to_lowercase()) {
            return Err(at.error(
                job.name.span(),
                format!("the name '{name}' is already used by the job at line {} (names are compared ignoring case)", jobs_line(&at, &raw.job[first])),
            ));
        }
        names.insert(name.to_lowercase(), index);
    }

    for job in &raw.job {
        jobs.push(check_job(&at, job, &ids)?);
    }
    check_cycles(&at, &raw.job, &ids)?;
    Ok(Jobs { jobs })
}

/// Turns byte offsets into the file into errors with a line and column.
struct At<'a> {
    text: &'a str,
    path: &'a str,
}

impl At<'_> {
    fn line_column(&self, offset: usize) -> (usize, usize) {
        let before = &self.text[..offset.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[line_start..].chars().count() + 1)
    }

    fn error(&self, span: Range<usize>, message: String) -> JobsError {
        let (line, column) = self.line_column(span.start);
        JobsError::Invalid {
            path: self.path.to_string(),
            line,
            column,
            message,
        }
    }
}

fn jobs_line(at: &At, job: &Spanned<RawJob>) -> usize {
    at.line_column(job.span().start).0
}

fn span<T>(field: &S<T>) -> Option<Range<usize>> {
    field.as_ref().map(Spanned::span)
}

fn value<T: Clone>(field: &S<T>) -> Option<T> {
    field.as_ref().map(|f| f.get_ref().clone())
}

fn check_job(
    at: &At,
    spanned: &Spanned<RawJob>,
    ids: &HashMap<&str, usize>,
) -> Result<Job, JobsError> {
    let job = spanned.get_ref();
    let id = job.id.get_ref();
    let kind = *job.kind.get_ref();
    let later = match kind {
        RawKind::Sync => Some(("sync", "M2")),
        RawKind::Input => Some(("macro.input", "M4")),
        RawKind::KeepAwake => Some(("macro.keepawake", "M4")),
        RawKind::Mount | RawKind::Script => None,
    };
    if let Some((name, milestone)) = later {
        return Err(at.error(
            job.kind.span(),
            format!("job '{id}': {name} jobs arrive in milestone {milestone}; this version can't run them"),
        ));
    }

    let mut triggers = Vec::with_capacity(job.triggers.len());
    for t in &job.triggers {
        triggers.push(check_trigger(at, id, t, ids)?);
    }
    for dep in &job.depends_on {
        let d = dep.get_ref();
        if d == id {
            return Err(at.error(dep.span(), format!("job '{id}' depends on itself")));
        }
        if !ids.contains_key(d.as_str()) {
            return Err(at.error(
                dep.span(),
                format!("job '{id}' depends on '{d}', which no job has as its id"),
            ));
        }
    }

    let conditions = match &job.conditions {
        None => Conditions::default(),
        Some(c) => {
            let c = c.get_ref();
            if let Some(n) = &c.network_name
                && n.get_ref().trim().is_empty()
            {
                return Err(at.error(
                    n.span(),
                    format!(
                        "job '{id}': network_name is a network's name as Windows shows it, like \"Home WiFi\", not an empty text"
                    ),
                ));
            }
            check_path(at, id, "path_exists", &c.path_exists)?;
            if let Some(h) = &c.host_reachable
                && (h.get_ref().is_empty()
                    || h.get_ref()
                        .contains(|ch: char| ch.is_whitespace() || ch == '\\' || ch == '/'))
            {
                return Err(at.error(
                    h.span(),
                    format!(
                        "job '{id}': host_reachable is a host name or address, like \"nas\" or \"192.168.1.20\", not a path"
                    ),
                ));
            }
            Conditions {
                on_ac_power: c.on_ac_power,
                path_exists: value(&c.path_exists),
                host_reachable: value(&c.host_reachable),
                idle_for: check_duration(at, &c.idle_for)?,
                network_name: value(&c.network_name),
            }
        }
    };
    let retry_delay = match &job.retry {
        None => None,
        Some(r) => check_duration(at, &r.get_ref().delay)?,
    };

    let work = match kind {
        RawKind::Mount => check_mount(at, job)?,
        _ => check_script(at, job)?,
    };

    Ok(Job {
        id: id.clone(),
        name: job.name.get_ref().clone(),
        enabled: job.enabled.unwrap_or(true),
        triggers,
        conditions,
        depends_on: job.depends_on.iter().map(|d| d.get_ref().clone()).collect(),
        catch_up: job.catch_up.unwrap_or_default(),
        retry_delay,
        notify_on_failure: job.notify.as_ref().is_some_and(|n| n.get_ref().on_failure),
        line: at.line_column(spanned.span().start).0,
        work,
    })
}

fn check_trigger(
    at: &At,
    id: &str,
    t: &Spanned<RawTrigger>,
    ids: &HashMap<&str, usize>,
) -> Result<Trigger, JobsError> {
    let r = t.get_ref();
    for (name, field, milestone) in [
        ("realtime", span(&r.realtime), "milestone M2"),
        ("hotkey", span(&r.hotkey), "milestone M4"),
        ("on_event", span(&r.on_event), "a later milestone"),
    ] {
        if let Some(s) = field {
            return Err(at.error(
                s,
                format!(
                    "job '{id}': {name} triggers arrive in {name_m}; this version can't use them",
                    name_m = milestone
                ),
            ));
        }
    }
    let given = [
        r.at_startup.is_some(),
        r.schedule.is_some(),
        r.after.is_some(),
    ]
    .into_iter()
    .filter(|g| *g)
    .count();
    if given != 1 {
        return Err(at.error(
            t.span(),
            format!("job '{id}': each trigger needs exactly one of at_startup, schedule or after"),
        ));
    }
    if r.outcome.is_some() && r.after.is_none() {
        return Err(at.error(
            span(&r.outcome).unwrap_or(t.span()),
            format!("job '{id}': outcome only goes with an after trigger"),
        ));
    }
    if let Some(a) = &r.at_startup {
        if !a.get_ref() {
            return Err(at.error(
                a.span(),
                format!("job '{id}': write at_startup = true, or leave the trigger out"),
            ));
        }
        return Ok(Trigger::AtStartup);
    }
    if let Some(s) = &r.schedule {
        return match Schedule::parse(s.get_ref()) {
            Ok(schedule) => Ok(Trigger::Schedule(schedule)),
            Err(why) => Err(at.error(s.span(), format!("job '{id}': {why}"))),
        };
    }
    let Some(after) = &r.after else {
        unreachable!("exactly one of the three trigger keys is set");
    };
    let other = after.get_ref();
    if other == id {
        return Err(at.error(after.span(), format!("job '{id}' can't run after itself")));
    }
    if !ids.contains_key(other.as_str()) {
        return Err(at.error(
            after.span(),
            format!("job '{id}' runs after '{other}', which no job has as its id"),
        ));
    }
    Ok(Trigger::After {
        job: other.clone(),
        outcome: value(&r.outcome).unwrap_or(AfterOutcome::Success),
    })
}

fn check_duration(at: &At, field: &S<String>) -> Result<Option<Duration>, JobsError> {
    match field {
        None => Ok(None),
        Some(f) => duration::parse(f.get_ref())
            .map(Some)
            .map_err(|m| at.error(f.span(), m)),
    }
}

fn check_path(at: &At, id: &str, key: &str, field: &S<String>) -> Result<(), JobsError> {
    if let Some(f) = field {
        if f.get_ref().trim().is_empty() {
            return Err(at.error(f.span(), format!("job '{id}': {key} is empty")));
        }
        if let Some(token) = paths::unknown_token(f.get_ref()) {
            return Err(at.error(
                f.span(),
                format!(
                    "job '{id}': {key} uses {{{token}}}, which isn't a path token (known: {})",
                    paths::TOKENS.map(|t| format!("{{{t}}}")).join(", ")
                ),
            ));
        }
    }
    Ok(())
}

fn check_letter(at: &At, id: &str, field: &Spanned<String>) -> Result<char, JobsError> {
    let mut chars = field.get_ref().trim_end_matches(':').chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => Ok(c.to_ascii_uppercase()),
        _ => Err(at.error(
            field.span(),
            format!("job '{id}': letter must be one drive letter, A to Z"),
        )),
    }
}

/// Refuses any field that is set but not in `allowed`.
fn only(
    at: &At,
    id: &str,
    what: &str,
    fields: &[(&str, Option<Range<usize>>)],
    allowed: &[&str],
) -> Result<(), JobsError> {
    for (name, s) in fields {
        if let Some(s) = s
            && !allowed.contains(name)
        {
            return Err(at.error(
                s.clone(),
                format!("job '{id}': {name} isn't a field of a {what} job"),
            ));
        }
    }
    Ok(())
}

fn kind_fields(job: &RawJob) -> [(&'static str, Option<Range<usize>>); 25] {
    [
        ("target", span(&job.target)),
        ("action", span(&job.action)),
        ("volume", span(&job.volume)),
        ("letter", span(&job.letter)),
        ("vault_entry", span(&job.vault_entry)),
        ("truecrypt", span(&job.truecrypt)),
        ("read_only", span(&job.read_only)),
        ("removable", span(&job.removable)),
        ("veracrypt_path", span(&job.veracrypt_path)),
        ("path", span(&job.path)),
        ("runtime", span(&job.runtime)),
        ("command", span(&job.command)),
        ("script", span(&job.script)),
        ("args", span(&job.args)),
        ("working_dir", span(&job.working_dir)),
        ("env", span(&job.env)),
        ("secret_env", span(&job.secret_env)),
        ("window", span(&job.window)),
        ("timeout", span(&job.timeout)),
        ("success_codes", span(&job.success_codes)),
        ("final_codes", span(&job.final_codes)),
        ("interpreter", span(&job.interpreter)),
        ("template", span(&job.template)),
        ("run_as_admin", span(&job.run_as_admin)),
        ("detach", span(&job.detach)),
    ]
}

fn check_mount(at: &At, job: &RawJob) -> Result<Work, JobsError> {
    let id = job.id.get_ref();
    let fields = kind_fields(job);
    let Some(target) = &job.target else {
        return Err(at.error(
            job.kind.span(),
            format!("job '{id}': a mount job needs target = \"veracrypt\" or \"share\""),
        ));
    };
    let action = value(&job.action).unwrap_or_default();
    let missing =
        |key: &str| at.error(target.span(), format!("job '{id}': this mount needs {key}"));
    match target.get_ref() {
        RawTarget::Veracrypt => {
            only(
                at,
                id,
                "VeraCrypt mount",
                &fields,
                &[
                    "target",
                    "action",
                    "volume",
                    "letter",
                    "vault_entry",
                    "truecrypt",
                    "read_only",
                    "removable",
                    "veracrypt_path",
                ],
            )?;
            if action == MountAction::Mount {
                if job.volume.is_none() {
                    return Err(missing("volume"));
                }
                if job.vault_entry.is_none() {
                    return Err(missing("vault_entry"));
                }
            }
            let Some(letter) = &job.letter else {
                return Err(missing("letter"));
            };
            check_path(at, id, "volume", &job.volume)?;
            check_path(at, id, "veracrypt_path", &job.veracrypt_path)?;
            let letter = check_letter(at, id, letter)?;
            Ok(Work::VeraCrypt(VeraCryptJob {
                action,
                volume: value(&job.volume),
                letter,
                vault_entry: value(&job.vault_entry),
                truecrypt: value(&job.truecrypt).unwrap_or(false),
                read_only: value(&job.read_only).unwrap_or(false),
                removable: value(&job.removable).unwrap_or(false),
                veracrypt_path: value(&job.veracrypt_path),
            }))
        }
        RawTarget::Share => {
            only(
                at,
                id,
                "share",
                &fields,
                &["target", "action", "path", "letter"],
            )?;
            let Some(path) = &job.path else {
                return Err(missing("path"));
            };
            if !path.get_ref().starts_with(r"\\") {
                return Err(at.error(
                    path.span(),
                    format!(r"job '{id}': a share path starts with \\, like '\\server\share'"),
                ));
            }
            let letter = match &job.letter {
                Some(l) => Some(check_letter(at, id, l)?),
                None => None,
            };
            Ok(Work::Share(ShareJob {
                action,
                path: path.get_ref().clone(),
                letter,
            }))
        }
    }
}

fn check_script(at: &At, job: &RawJob) -> Result<Work, JobsError> {
    let id = job.id.get_ref();
    let fields = kind_fields(job);
    only(
        at,
        id,
        "macro.script",
        &fields,
        &[
            "runtime",
            "command",
            "script",
            "args",
            "working_dir",
            "env",
            "secret_env",
            "window",
            "timeout",
            "success_codes",
            "final_codes",
            "interpreter",
            "template",
            "run_as_admin",
            "detach",
        ],
    )?;
    let Some(runtime) = &job.runtime else {
        return Err(at.error(
            job.kind.span(),
            format!("job '{id}': a macro.script job needs a runtime"),
        ));
    };
    let rt = *runtime.get_ref();
    if rt == Runtime::Cmd {
        if job.command.is_none() {
            return Err(at.error(
                runtime.span(),
                format!("job '{id}': the cmd runtime needs a command"),
            ));
        }
        if let Some(s) = &job.script {
            return Err(at.error(
                s.span(),
                format!("job '{id}': the cmd runtime runs a command, not a script"),
            ));
        }
    } else {
        if let Some(c) = &job.command {
            return Err(at.error(
                c.span(),
                format!("job '{id}': only the cmd runtime takes a command; use script"),
            ));
        }
        if job.script.is_none() {
            return Err(at.error(
                runtime.span(),
                format!("job '{id}': this runtime needs a script"),
            ));
        }
    }
    if rt == Runtime::Custom {
        if job.interpreter.is_none() || job.template.is_none() {
            return Err(at.error(
                runtime.span(),
                format!("job '{id}': the custom runtime needs interpreter and template"),
            ));
        }
    } else if let Some(t) = &job.template {
        return Err(at.error(
            t.span(),
            format!("job '{id}': template only goes with the custom runtime"),
        ));
    }
    let on = |flag: &S<bool>| flag.as_ref().is_some_and(|f| *f.get_ref());
    if on(&job.run_as_admin) {
        // Windows starts an elevated program with the agent's environment
        // as it is, and a vault value never goes on a command line.
        for (name, s) in [
            ("env", span(&job.env)),
            ("secret_env", span(&job.secret_env)),
        ] {
            if let Some(s) = s {
                return Err(at.error(
                    s,
                    format!(
                        "job '{id}': {name} can't be given to a script that runs as admin; remove {name} or run_as_admin"
                    ),
                ));
            }
        }
    }
    if on(&job.detach) {
        // Nothing waits for a detached program.
        for (name, s) in [
            (
                "run_as_admin",
                span(&job.run_as_admin).filter(|_| on(&job.run_as_admin)),
            ),
            ("timeout", span(&job.timeout)),
            ("success_codes", span(&job.success_codes)),
            ("final_codes", span(&job.final_codes)),
        ] {
            if let Some(s) = s {
                return Err(at.error(
                    s,
                    format!("job '{id}': {name} doesn't go with detach = true"),
                ));
            }
        }
    }
    check_path(at, id, "script", &job.script)?;
    check_path(at, id, "working_dir", &job.working_dir)?;
    check_path(at, id, "interpreter", &job.interpreter)?;
    let timeout = match check_duration(at, &job.timeout)? {
        None => Some(DEFAULT_SCRIPT_TIMEOUT),
        Some(Duration::ZERO) => None,
        Some(d) => Some(d),
    };
    Ok(Work::Script(ScriptJob {
        runtime: rt,
        command: value(&job.command),
        script: value(&job.script),
        args: value(&job.args).unwrap_or_default(),
        working_dir: value(&job.working_dir),
        env: value(&job.env).unwrap_or_default(),
        secret_env: value(&job.secret_env).unwrap_or_default(),
        window: value(&job.window).unwrap_or_default(),
        timeout,
        success_codes: value(&job.success_codes).unwrap_or_else(|| vec![0]),
        final_codes: value(&job.final_codes).unwrap_or_default(),
        interpreter: value(&job.interpreter),
        template: value(&job.template),
        run_as_admin: value(&job.run_as_admin).unwrap_or(false),
        detach: value(&job.detach).unwrap_or(false),
    }))
}

/// A cycle through `depends_on` and `after` triggers is an error naming every
/// job in it, reported at the entry that closes it. An `after` loop would
/// re-run its jobs forever; a `depends_on` loop would never run.
fn check_cycles(
    at: &At,
    jobs: &[Spanned<RawJob>],
    ids: &HashMap<&str, usize>,
) -> Result<(), JobsError> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Open,
        Done,
    }
    fn visit(
        at: &At,
        jobs: &[Spanned<RawJob>],
        ids: &HashMap<&str, usize>,
        i: usize,
        marks: &mut [Mark],
        stack: &mut Vec<usize>,
    ) -> Result<(), JobsError> {
        marks[i] = Mark::Open;
        stack.push(i);
        let job = jobs[i].get_ref();
        let afters = job
            .triggers
            .iter()
            .filter_map(|t| t.get_ref().after.as_ref());
        for dep in job.depends_on.iter().chain(afters) {
            // Every id was checked to exist before this runs.
            let Some(&j) = ids.get(dep.get_ref().as_str()) else {
                continue;
            };
            match marks[j] {
                Mark::Done => {}
                Mark::New => visit(at, jobs, ids, j, marks, stack)?,
                Mark::Open => {
                    let from = stack.iter().position(|&k| k == j).unwrap_or(0);
                    let mut names: Vec<&str> = stack[from..]
                        .iter()
                        .map(|&k| jobs[k].get_ref().id.get_ref().as_str())
                        .collect();
                    names.push(jobs[j].get_ref().id.get_ref());
                    return Err(at.error(
                        dep.span(),
                        format!("depends_on and after make a cycle: {}", names.join(" → ")),
                    ));
                }
            }
        }
        stack.pop();
        marks[i] = Mark::Done;
        Ok(())
    }
    let mut marks = vec![Mark::New; jobs.len()];
    let mut stack = Vec::new();
    for i in 0..jobs.len() {
        if marks[i] == Mark::New {
            visit(at, jobs, ids, i, &mut marks, &mut stack)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(text: &str) -> (usize, usize, String) {
        match parse(text, r"D:\x\jobs.toml").expect_err("should be refused") {
            JobsError::Invalid {
                line,
                column,
                message,
                path,
            } => {
                assert_eq!(path, r"D:\x\jobs.toml");
                (line, column, message)
            }
            other => panic!("not an Invalid error: {other}"),
        }
    }

    const THREE: &str = r#"
[[job]]
id = "j-mount"
name = "Mount test volume"
kind = "mount"
target = "veracrypt"
volume = '{LD_DRIVE}\vaults\test.hc'
letter = "T"
vault_entry = "test-container"
triggers = [{ at_startup = true }]

[[job]]
id = "j-share"
name = "Connect test share"
kind = "mount"
target = "share"
path = '\\testserver\share'
letter = "u:"
depends_on = ["j-mount"]
triggers = [{ at_startup = true }]

[[job]]
id = "j-script"
name = "Echo"
kind = "macro.script"
runtime = "cmd"
command = "echo hello"
timeout = "0"
depends_on = ["j-mount", "j-share"]
conditions = { on_ac_power = true, idle_for = "5m" }
retry = { delay = "30s" }
triggers = [{ schedule = "daily at 09:00" }, { after = "j-share", outcome = "any" }]
"#;

    #[test]
    fn admin_takes_no_environment_and_detach_takes_no_waiting() {
        let script = |extra: &str| {
            format!(
                "[[job]]\nid = \"j\"\nname = \"J\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\n{extra}\n"
            )
        };
        for (extra, says) in [
            (
                "run_as_admin = true\nenv = { A = \"1\" }",
                "env can't be given to a script that runs as admin",
            ),
            (
                "run_as_admin = true\nsecret_env = { A = \"token\" }",
                "secret_env can't be given",
            ),
            (
                "detach = true\nrun_as_admin = true",
                "run_as_admin doesn't go with detach = true",
            ),
            (
                "detach = true\ntimeout = \"5m\"",
                "timeout doesn't go with detach = true",
            ),
            (
                "detach = true\nsuccess_codes = [0, 1]",
                "success_codes doesn't go with detach",
            ),
            (
                "detach = true\nfinal_codes = [2]",
                "final_codes doesn't go with detach",
            ),
        ] {
            let (_, _, m) = err(&script(extra));
            assert!(m.contains(says), "{extra}: {m}");
        }
        // Each alone, and the two that are merely off, load.
        for extra in [
            "run_as_admin = true",
            "run_as_admin = false\nenv = { A = \"1\" }",
            "detach = true\nenv = { A = \"1\" }\nsecret_env = { B = \"token\" }\nrun_as_admin = false",
        ] {
            let jobs = parse(&script(extra), "jobs.toml").expect(extra).jobs;
            let Work::Script(s) = &jobs[0].work else {
                panic!("a script")
            };
            assert_eq!(s.detach, extra.starts_with("detach"));
        }
    }

    #[test]
    fn a_mount_a_share_and_a_script_load() {
        let jobs = parse(THREE, "jobs.toml").expect("loads").jobs;
        assert_eq!(jobs.len(), 3);
        let Work::VeraCrypt(vc) = &jobs[0].work else {
            panic!("veracrypt")
        };
        assert_eq!(vc.letter, 'T');
        assert_eq!(vc.volume.as_deref(), Some(r"{LD_DRIVE}\vaults\test.hc"));
        assert_eq!(jobs[0].triggers, vec![Trigger::AtStartup]);
        assert_eq!(jobs[0].line, 2);
        let Work::Share(share) = &jobs[1].work else {
            panic!("share")
        };
        assert_eq!(share.letter, Some('U'));
        let Work::Script(s) = &jobs[2].work else {
            panic!("script")
        };
        assert_eq!(s.timeout, None);
        assert_eq!(s.success_codes, vec![0]);
        assert_eq!(jobs[2].depends_on, vec!["j-mount", "j-share"]);
        assert_eq!(jobs[2].conditions.idle_for, Some(Duration::from_secs(300)));
        assert_eq!(jobs[2].retry_delay, Some(Duration::from_secs(30)));
        assert_eq!(
            jobs[2].triggers[1],
            Trigger::After {
                job: "j-share".into(),
                outcome: AfterOutcome::Any
            }
        );
        assert!(jobs.iter().all(|j| j.enabled));
    }

    #[test]
    fn jobs_that_name_a_vault_entry_use_the_vault() {
        let jobs = parse(THREE, "jobs.toml").expect("loads");
        assert!(jobs.use_the_vault(), "the mount names test-container");
        let off = parse(
            &THREE.replace(
                "triggers = [{ at_startup = true }]\n\n[[job]]\nid = \"j-share\"",
                "enabled = false\ntriggers = [{ at_startup = true }]\n\n[[job]]\nid = \"j-share\"",
            ),
            "jobs.toml",
        )
        .expect("loads");
        assert!(!off.use_the_vault(), "a disabled job doesn't count");
        assert!(!Jobs::default().use_the_vault());
    }

    #[test]
    fn a_missing_file_means_no_jobs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(load(tmp.path()).expect("loads"), Jobs::default());
    }

    #[test]
    fn a_syntax_error_names_the_line_and_column() {
        let (line, column, _) = err("[[job]]\nid = \"a\"\nname = = \"x\"\n");
        assert_eq!((line, column), (3, 8));
    }

    #[test]
    fn a_windows_path_in_a_basic_string_fails_with_its_line() {
        let text = "[[job]]\nid = \"a\"\nname = \"a\"\nkind = \"mount\"\ntarget = \"veracrypt\"\nvolume = \"C:\\Users\\x.hc\"\n";
        let (line, _, message) = err(text);
        assert_eq!(line, 6, "{message}");
    }

    #[test]
    fn a_typo_in_a_kind_field_is_refused_at_its_line() {
        let text = THREE.replace("letter = \"T\"", "leter = \"T\"");
        let (line, column, message) = err(&text);
        assert_eq!((line, column), (8, 1), "{message}");
        assert!(message.contains("leter"), "{message}");
    }

    #[test]
    fn a_field_of_another_kind_is_refused() {
        let text = THREE.replace(
            "command = \"echo hello\"",
            "command = \"echo hello\"\nletter = \"Q\"",
        );
        let (line, _, message) = err(&text);
        assert_eq!(line, 28, "{message}");
        assert!(
            message.contains("letter isn't a field of a macro.script job"),
            "{message}"
        );
    }

    #[test]
    fn a_cycle_names_the_jobs_and_a_line() {
        let text = THREE.replace("triggers = [{ at_startup = true }]\n\n[[job]]\nid = \"j-share\"", "depends_on = [\"j-script\"]\ntriggers = [{ at_startup = true }]\n\n[[job]]\nid = \"j-share\"");
        let (line, column, message) = err(&text);
        assert!(
            message.contains("j-mount → j-script → j-mount"),
            "{message}"
        );
        assert!(line > 0 && column > 0);
    }

    #[test]
    fn an_after_loop_is_a_cycle() {
        let text = THREE.replace(
            "letter = \"T\"\nvault_entry = \"test-container\"\ntriggers = [{ at_startup = true }]",
            "letter = \"T\"\nvault_entry = \"test-container\"\ntriggers = [{ after = \"j-script\", outcome = \"any\" }]",
        );
        let (_, _, message) = err(&text);
        assert!(message.contains("make a cycle"), "{message}");
        assert!(message.contains("j-mount"), "{message}");
    }

    #[test]
    fn a_missing_dependency_is_named() {
        let (line, column, message) =
            err(&THREE.replace("depends_on = [\"j-mount\"]", "depends_on = [\"j-nope\"]"));
        assert!(message.contains("'j-nope'"), "{message}");
        assert_eq!((line, column), (19, 15));
    }

    #[test]
    fn duplicate_ids_and_names_are_refused() {
        let (_, _, m) = err(&THREE.replace("id = \"j-share\"", "id = \"j-mount\""));
        assert!(m.contains("already used by the job at line 2"), "{m}");
        let (_, _, m) = err(&THREE
            .replace("name = \"Echo\"", "name = \"ECHO\"\n")
            .replace("name = \"Connect test share\"", "name = \"echo\""));
        assert!(m.contains("ignoring case"), "{m}");
    }

    #[test]
    fn later_kinds_and_triggers_name_their_milestone() {
        let (_, _, m) = err("[[job]]\nid = \"s\"\nname = \"s\"\nkind = \"sync\"\n");
        assert!(m.contains("milestone M2"), "{m}");
        let (_, _, m) = err(&THREE.replace(
            "triggers = [{ schedule = \"daily at 09:00\" }",
            "triggers = [{ hotkey = \"Ctrl+Alt+J\" }",
        ));
        assert!(m.contains("milestone M4"), "{m}");
    }

    #[test]
    fn a_misspelt_path_token_is_refused() {
        let (line, _, m) = err(&THREE.replace("{LD_DRIVE}", "{LD_DIRVE}"));
        assert_eq!(line, 7);
        assert!(m.contains("{LD_DIRVE}"), "{m}");
    }

    #[test]
    fn script_rules() {
        let (_, _, m) = err(&THREE.replace("command = \"echo hello\"", "script = 'a.cmd'"));
        assert!(m.contains("needs a command"), "{m}");
        let (_, _, m) = err(&THREE.replace("runtime = \"cmd\"", "runtime = \"python\""));
        assert!(m.contains("only the cmd runtime"), "{m}");
        let (_, _, m) = err(&THREE.replace("timeout = \"0\"", "timeout = \"10\""));
        assert!(m.contains("isn't a duration"), "{m}");
    }

    #[test]
    fn mount_rules() {
        let (_, _, m) = err(&THREE.replace("letter = \"T\"", "letter = \"TT\""));
        assert!(m.contains("one drive letter"), "{m}");
        let (_, _, m) = err(&THREE.replace(r"path = '\\testserver\share'", r"path = 'D:\share'"));
        assert!(m.contains(r"starts with \\"), "{m}");
        let (_, _, m) = err(&THREE.replace("vault_entry = \"test-container\"\n", ""));
        assert!(m.contains("needs vault_entry"), "{m}");
    }

    #[test]
    fn trigger_rules() {
        let (_, _, m) = err(&THREE.replace(
            "{ after = \"j-share\", outcome = \"any\" }",
            "{ at_startup = true, schedule = \"x\" }",
        ));
        assert!(m.contains("exactly one"), "{m}");
        let (_, _, m) = err(&THREE.replace(
            "{ after = \"j-share\", outcome = \"any\" }",
            "{ after = \"j-gone\" }",
        ));
        assert!(m.contains("'j-gone'"), "{m}");
    }

    #[test]
    fn a_newer_format_is_refused() {
        let e = parse("format = 2\n", "jobs.toml").expect_err("too new");
        assert!(matches!(e, JobsError::TooNew { found: 2, .. }));
    }

    #[test]
    fn a_bad_schedule_is_named_at_its_line() {
        let (line, column, m) = err(&THREE.replace("daily at 09:00", "daily at 9am"));
        let at = THREE
            .lines()
            .position(|l| l.contains("daily at 09:00"))
            .expect("in the fixture")
            + 1;
        assert_eq!(line, at);
        assert!(column > 1, "{column}");
        assert!(m.contains("job 'j-script'"), "{m}");
        assert!(m.contains("\"9am\" isn't a time"), "{m}");
    }

    #[test]
    fn network_name_loads_and_an_empty_one_is_refused() {
        let job = |name: &str| {
            format!(
                "{THREE}\n[[job]]\nid = \"j-net\"\nname = \"Only at home\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\nconditions = {{ network_name = \"{name}\" }}\n"
            )
        };
        let jobs = parse(&job("Home WiFi"), "jobs.toml").expect("loads").jobs;
        let loaded = jobs.iter().find(|j| j.id == "j-net").expect("the job");
        assert_eq!(loaded.conditions.network_name.as_deref(), Some("Home WiFi"));

        let text = job(" ");
        let (line, column, m) = err(&text);
        assert_eq!(line, text.lines().count());
        assert!(column > 1, "{column}");
        assert!(m.contains("job 'j-net'"), "{m}");
        assert!(m.contains("network_name"), "{m}");
    }

    #[test]
    fn host_reachable_is_a_name_not_a_path() {
        for bad in [r"\\\\nas", "nas/share", "my nas", ""] {
            let text = format!(
                "{THREE}\n[[job]]\nid = \"j-host\"\nname = \"Needs the NAS\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\nconditions = {{ host_reachable = \"{bad}\" }}\n"
            );
            let (line, _, m) = err(&text);
            assert_eq!(line, text.lines().count(), "{bad}");
            assert!(m.contains("not a path"), "{bad}: {m}");
        }
    }

    #[test]
    fn a_run_gets_every_path_expanded() {
        let values = paths::TokenValues {
            ld_drive: "E:".into(),
            ld_data: r"E:\LD\LaunchDeckData".into(),
            ld_exe_dir: r"E:\LD".into(),
            userprofile: r"C:\Users\test".into(),
            desktop: r"D:\Desk".into(),
        };
        let text = format!(
            "{THREE}\n[[job]]\nid = \"j-paths\"\nname = \"Paths\"\nkind = \"macro.script\"\nruntime = \"batch\"\nscript = 'macros\\go.bat'\nworking_dir = '{{DESKTOP}}\\out'\ninterpreter = '{{LD_EXE_DIR}}\\cmd.exe'\nconditions = {{ path_exists = '{{USERPROFILE}}\\ok' }}\n"
        );
        let jobs = parse(&text, "jobs.toml").expect("parses");
        let data = r"E:\LD\LaunchDeckData";
        let job = jobs.jobs.last().expect("the job").expanded(&values, data);
        assert_eq!(
            job.conditions.path_exists.as_deref(),
            Some(r"C:\Users\test\ok")
        );
        let Work::Script(s) = &job.work else {
            panic!("a script");
        };
        assert_eq!(
            s.script.as_deref(),
            Some(r"E:\LD\LaunchDeckData\macros\go.bat")
        );
        assert_eq!(s.working_dir.as_deref(), Some(r"D:\Desk\out"));
        assert_eq!(s.interpreter.as_deref(), Some(r"E:\LD\cmd.exe"));
        let Work::VeraCrypt(v) = &jobs.jobs[0].expanded(&values, data).work else {
            panic!("a mount");
        };
        assert_eq!(v.volume.as_deref(), Some(r"E:\vaults\test.hc"));
    }
}
