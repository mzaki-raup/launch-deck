//! `config.toml` (DESIGN §10.3, §10.5). M0 reads `format` and `[log]`, M1
//! adds `[vault]`; the other sections belong to the items that use them and
//! are not read yet. A missing file means the defaults.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

/// The newest `config.toml` format this build understands.
pub const FORMAT: u32 = 1;

pub const FILE_NAME: &str = "config.toml";

/// Why `config.toml` can't be used. Every message names the file, and a
/// syntax or type error names the line (.claude/rules/workflow.md).
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("Couldn't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path} isn't valid: {message}")]
    Invalid { path: String, message: String },
    #[error(
        "{path} has format {found}, which is newer than this Launch Deck understands ({FORMAT}). Use a newer Launch Deck, or restore an older copy of the file."
    )]
    TooNew { path: String, found: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Config {
    #[serde(default = "default_format")]
    pub format: u32,
    #[serde(default)]
    pub log: LogSettings,
    #[serde(default)]
    pub vault: VaultSettings,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub retry: RetrySettings,
    #[serde(default)]
    pub history: HistorySettings,
    #[serde(default)]
    pub general: GeneralSettings,
    #[serde(default)]
    pub recovery: RecoverySettings,
    #[serde(default)]
    pub notify: NotifySettings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            format: FORMAT,
            log: LogSettings::default(),
            vault: VaultSettings::default(),
            ui: UiSettings::default(),
            retry: RetrySettings::default(),
            history: HistorySettings::default(),
            general: GeneralSettings::default(),
            recovery: RecoverySettings::default(),
            notify: NotifySettings::default(),
        }
    }
}

/// `[general]` (DESIGN §10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneralSettings {
    /// Keep the `Run` value that starts Launch Deck at logon
    /// (docs/specs/startup.md §4.1).
    #[serde(default)]
    pub start_with_windows: bool,
    /// How long a start by Windows waits before it does anything.
    #[serde(default = "default_start_delay", deserialize_with = "duration_field")]
    pub start_delay: std::time::Duration,
    /// Dismount every VeraCrypt volume on Exit (docs/specs/mounts.md §4.7).
    #[serde(default = "default_true")]
    pub dismount_on_exit: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            start_delay: default_start_delay(),
            dismount_on_exit: true,
        }
    }
}

fn default_start_delay() -> std::time::Duration {
    std::time::Duration::from_secs(10)
}

/// `[notify]` (DESIGN §10.3, §13.3; docs/specs/notifications.md §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifySettings {
    #[serde(default)]
    pub digest: DigestWhen,
    /// The daily digest's local time.
    #[serde(default = "default_digest_time", deserialize_with = "clock_time")]
    pub digest_time: crate::schedule::TimeOfDay,
    /// A notice for every job's failure, not only those that ask for one.
    #[serde(default)]
    pub on_each_failure: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            digest: DigestWhen::default(),
            digest_time: default_digest_time(),
            on_each_failure: false,
        }
    }
}

/// When the error digest is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestWhen {
    Off,
    OnStart,
    Daily,
    #[default]
    OnStartAndDaily,
}

impl DigestWhen {
    pub fn at_start(self) -> bool {
        matches!(self, Self::OnStart | Self::OnStartAndDaily)
    }

    pub fn daily(self) -> bool {
        matches!(self, Self::Daily | Self::OnStartAndDaily)
    }
}

fn default_digest_time() -> crate::schedule::TimeOfDay {
    crate::schedule::TimeOfDay { hour: 9, minute: 0 }
}

/// A local time as `"HH:MM"`.
fn clock_time<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<crate::schedule::TimeOfDay, D::Error> {
    let text = String::deserialize(d)?;
    let bad = || {
        serde::de::Error::custom(format!(
            "\"{text}\" isn't a time of day as \"HH:MM\", such as \"09:00\""
        ))
    };
    let (h, m) = text.split_once(':').ok_or_else(bad)?;
    if h.len() != 2 || m.len() != 2 {
        return Err(bad());
    }
    let (hour, minute): (u8, u8) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if hour > 23 || minute > 59 {
        return Err(bad());
    }
    Ok(crate::schedule::TimeOfDay { hour, minute })
}

/// `[recovery]` (DESIGN §10.3, §12.3; docs/specs/supervisor.md §5): when
/// the supervisor starts the agent in safe mode, and when it calls it hung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoverySettings {
    /// This many crashes within `crash_window` mean safe mode: 1 to 100.
    #[serde(default = "default_max_restarts")]
    pub max_restarts: u32,
    /// 10 seconds to a day.
    #[serde(default = "default_crash_window", deserialize_with = "duration_field")]
    pub crash_window: std::time::Duration,
    /// No heartbeat for this long is a hang: 15 seconds to an hour, three
    /// heartbeats at least.
    #[serde(default = "default_hang_timeout", deserialize_with = "duration_field")]
    pub hang_timeout: std::time::Duration,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            max_restarts: default_max_restarts(),
            crash_window: default_crash_window(),
            hang_timeout: default_hang_timeout(),
        }
    }
}

fn default_max_restarts() -> u32 {
    3
}

fn default_crash_window() -> std::time::Duration {
    std::time::Duration::from_secs(120)
}

fn default_hang_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(30)
}

/// `[history]` (DESIGN §13.2; docs/specs/history.md §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySettings {
    /// How long a run's row is kept: 1 to 3650.
    #[serde(default = "default_history_days")]
    pub keep_days: u32,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            keep_days: default_history_days(),
        }
    }
}

fn default_history_days() -> u32 {
    90
}

/// `[retry]` (DESIGN §4.4, §10.3): the delay between attempts, which a job
/// can override. The number of retries is fixed by the trigger (question 36).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrySettings {
    #[serde(
        default = "default_scheduled_delay",
        deserialize_with = "duration_field"
    )]
    pub scheduled_delay: std::time::Duration,
    #[serde(
        default = "default_realtime_delay",
        deserialize_with = "duration_field"
    )]
    pub realtime_delay: std::time::Duration,
}

impl Default for RetrySettings {
    fn default() -> Self {
        Self {
            scheduled_delay: default_scheduled_delay(),
            realtime_delay: default_realtime_delay(),
        }
    }
}

fn default_scheduled_delay() -> std::time::Duration {
    std::time::Duration::from_secs(60)
}

fn default_realtime_delay() -> std::time::Duration {
    std::time::Duration::from_secs(15)
}

/// `[ui]` (DESIGN §5.5, §10.3; Q25).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiSettings {
    /// The vault windows' and the tray menu's colours.
    #[serde(default)]
    pub theme: Theme,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Follows Windows' app mode.
    System,
}

/// `[vault]` (DESIGN §6.2, §10.3; Q20–Q22).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultSettings {
    #[serde(default)]
    pub unlock: UnlockMode,
    /// No keyboard or mouse input for this long locks the vault; zero is
    /// never (Q21).
    #[serde(default, deserialize_with = "duration_field")]
    pub auto_lock_idle: std::time::Duration,
    #[serde(default)]
    pub lock_on_windows_lock: bool,
    #[serde(default = "default_true")]
    pub lock_on_sleep: bool,
}

impl Default for VaultSettings {
    fn default() -> Self {
        Self {
            unlock: UnlockMode::default(),
            auto_lock_idle: std::time::Duration::ZERO,
            lock_on_windows_lock: false,
            lock_on_sleep: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockMode {
    /// This PC's DPAPI wrap unlocks without asking (ADR-016).
    #[default]
    ThisPc,
    AskAtLogon,
    AskWhenNeeded,
}

fn duration_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::time::Duration, D::Error> {
    let text = String::deserialize(d)?;
    crate::duration::parse(&text).map_err(serde::de::Error::custom)
}

fn default_format() -> u32 {
    FORMAT
}

/// `[log]` (DESIGN §10.3, §13).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogSettings {
    #[serde(default = "default_true")]
    pub redact: bool,
    #[serde(default = "default_keep_days")]
    pub keep_days: u64,
    /// `[log.levels]`: a category name and its level. Category names are
    /// checked by the caller, which knows the categories.
    #[serde(default)]
    pub levels: BTreeMap<String, LogLevel>,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            redact: true,
            keep_days: default_keep_days(),
            levels: BTreeMap::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_keep_days() -> u64 {
    14
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// Loads `<data>\config.toml`, or the defaults when it doesn't exist.
pub fn load(data_root: &Path) -> Result<Config, ConfigError> {
    let path = data_root.join(FILE_NAME);
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(source) => {
            return Err(ConfigError::Read {
                path: shown,
                source,
            });
        }
    };
    parse(&text, &shown)
}

/// Parses the text of a `config.toml`; `shown` names it in errors.
pub fn parse(text: &str, shown: &str) -> Result<Config, ConfigError> {
    let config: Config = toml::from_str(text).map_err(|e| ConfigError::Invalid {
        path: shown.to_string(),
        message: e.to_string().trim_end().to_string(),
    })?;
    if config.format > FORMAT {
        return Err(ConfigError::TooNew {
            path: shown.to_string(),
            found: config.format,
        });
    }
    let recovery = config.recovery;
    let secs = std::time::Duration::from_secs;
    let bad = if !(1..=100).contains(&recovery.max_restarts) {
        Some(format!(
            "[recovery] max_restarts is {}; it must be 1 to 100",
            recovery.max_restarts
        ))
    } else if !(secs(10)..=secs(86_400)).contains(&recovery.crash_window) {
        Some("[recovery] crash_window must be 10 seconds to a day".to_string())
    } else if !(secs(15)..=secs(3_600)).contains(&recovery.hang_timeout) {
        Some("[recovery] hang_timeout must be 15 seconds to an hour".to_string())
    } else {
        None
    };
    if let Some(message) = bad {
        return Err(ConfigError::Invalid {
            path: shown.to_string(),
            message,
        });
    }
    if !(1..=3650).contains(&config.history.keep_days) {
        return Err(ConfigError::Invalid {
            path: shown.to_string(),
            message: format!(
                "[history] keep_days is {}; it must be 1 to 3650",
                config.history.keep_days
            ),
        });
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismount_on_exit_is_on_unless_turned_off() {
        assert!(Config::default().general.dismount_on_exit);
        let with_others = "[general]\nstart_with_windows = false\n";
        assert!(
            parse(with_others, "config.toml")
                .expect("parses")
                .general
                .dismount_on_exit
        );
        let off = "[general]\ndismount_on_exit = false\n";
        assert!(
            !parse(off, "config.toml")
                .expect("parses")
                .general
                .dismount_on_exit
        );
    }

    #[test]
    fn notify_has_the_designs_defaults_and_refuses_a_time_that_isnt_one() {
        let n = Config::default().notify;
        assert_eq!(n.digest, DigestWhen::OnStartAndDaily);
        assert_eq!(
            n.digest_time,
            crate::schedule::TimeOfDay { hour: 9, minute: 0 }
        );
        assert!(!n.on_each_failure);
        let set = parse(
            "[notify]\ndigest = \"daily\"\ndigest_time = \"18:30\"\non_each_failure = true\n",
            "config.toml",
        )
        .expect("parses")
        .notify;
        assert!(set.digest.daily() && !set.digest.at_start());
        assert_eq!(
            set.digest_time,
            crate::schedule::TimeOfDay {
                hour: 18,
                minute: 30
            }
        );
        assert!(set.on_each_failure);
        for bad in ["\"9:00\"", "\"25:00\"", "\"09:60\"", "\"nine\""] {
            let e = parse(&format!("[notify]\ndigest_time = {bad}\n"), "config.toml")
                .expect_err("refused");
            assert!(e.to_string().contains("HH:MM"), "{e}");
        }
        assert!(parse("[notify]\ndigest = \"hourly\"\n", "config.toml").is_err());
    }

    #[test]
    fn recovery_has_the_designs_numbers_and_refuses_ones_that_cant_work() {
        let r = Config::default().recovery;
        assert_eq!(r.max_restarts, 3);
        assert_eq!(r.crash_window, std::time::Duration::from_secs(120));
        assert_eq!(r.hang_timeout, std::time::Duration::from_secs(30));
        let set = parse(
            "[recovery]\nmax_restarts = 5\ncrash_window = \"10m\"\nhang_timeout = \"1m\"\n",
            "config.toml",
        )
        .expect("parses")
        .recovery;
        assert_eq!(set.max_restarts, 5);
        assert_eq!(set.crash_window, std::time::Duration::from_secs(600));
        assert_eq!(set.hang_timeout, std::time::Duration::from_secs(60));
        for (text, named) in [
            ("max_restarts = 0", "max_restarts"),
            ("crash_window = \"5s\"", "crash_window"),
            // Shorter than three heartbeats.
            ("hang_timeout = \"10s\"", "hang_timeout"),
            ("restarts = 3", "restarts"),
        ] {
            let e = parse(&format!("[recovery]\n{text}\n"), "config.toml")
                .expect_err("refused")
                .to_string();
            assert!(e.contains(named), "{text}: {e}");
        }
    }

    #[test]
    fn start_with_windows_is_off_and_waits_ten_seconds_unless_set() {
        let general = Config::default().general;
        assert!(!general.start_with_windows);
        assert_eq!(general.start_delay, std::time::Duration::from_secs(10));
        let set = parse(
            "[general]\nstart_with_windows = true\nstart_delay = \"0s\"\n",
            "config.toml",
        )
        .expect("parses")
        .general;
        assert!(set.start_with_windows);
        assert_eq!(set.start_delay, std::time::Duration::ZERO);
        // A key it doesn't know is named, not passed over.
        let err =
            parse("[general]\ndismount_on_exti = false\n", "config.toml").expect_err("a typo");
        assert!(err.to_string().contains("dismount_on_exti"), "{err}");
    }

    #[test]
    fn a_missing_file_means_the_defaults() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(load(tmp.path()).expect("loads"), Config::default());
    }

    #[test]
    fn log_settings_and_later_sections() {
        let config = parse(
            r#"
            format = 1
            [general]
            start_with_windows = false
            [log]
            redact = false
            keep_days = 7
            [log.levels]
            scheduler = "debug"
            "#,
            "config.toml",
        )
        .expect("parses");
        assert!(!config.log.redact);
        assert_eq!(config.log.keep_days, 7);
        assert_eq!(config.log.levels.get("scheduler"), Some(&LogLevel::Debug));
    }

    #[test]
    fn errors_name_the_file_and_the_line() {
        let err = parse("format = 1\n[log]\nredact = \"yes\"\n", r"D:\x\config.toml")
            .expect_err("a string is not a bool");
        let message = err.to_string();
        assert!(message.contains(r"D:\x\config.toml"), "{message}");
        assert!(message.contains("line 3"), "{message}");
        assert!(message.contains("column"), "{message}");
    }

    #[test]
    fn vault_settings_and_their_defaults() {
        let d = parse("", "config.toml").expect("empty").vault;
        assert_eq!(d, VaultSettings::default());
        assert!(d.lock_on_sleep && !d.lock_on_windows_lock);
        assert_eq!(
            (d.unlock, d.auto_lock_idle),
            (UnlockMode::ThisPc, std::time::Duration::ZERO)
        );
        let v = parse(
            "[vault]\nunlock = \"ask_at_logon\"\nauto_lock_idle = \"15m\"\nlock_on_windows_lock = true\nlock_on_sleep = false\n",
            "config.toml",
        )
        .expect("parses")
        .vault;
        assert_eq!(v.unlock, UnlockMode::AskAtLogon);
        assert_eq!(v.auto_lock_idle, std::time::Duration::from_secs(900));
        assert!(v.lock_on_windows_lock && !v.lock_on_sleep);
        let err = parse("[vault]\nauto_lock_idle = \"15\"\n", "config.toml").expect_err("no unit");
        assert!(err.to_string().contains("line 2"), "{err}");
        assert!(parse("[vault]\nunlock = \"always\"\n", "config.toml").is_err());
    }

    #[test]
    fn the_theme_is_dark_unless_set() {
        assert_eq!(
            parse("", "config.toml").expect("empty").ui.theme,
            Theme::Dark
        );
        for (text, theme) in [
            ("light", Theme::Light),
            ("system", Theme::System),
            ("dark", Theme::Dark),
        ] {
            let config =
                parse(&format!("[ui]\ntheme = \"{text}\"\n"), "config.toml").expect("parses");
            assert_eq!(config.ui.theme, theme);
        }
        let err = parse("[ui]\ntheme = \"blue\"\n", r"D:\x\config.toml").expect_err("unknown");
        assert!(err.to_string().contains(r"D:\x\config.toml"), "{err}");
        assert!(err.to_string().contains("line 2"), "{err}");
    }

    #[test]
    fn an_unknown_log_key_is_an_error() {
        let err = parse("[log]\nredcat = true\n", "config.toml").expect_err("typo");
        assert!(err.to_string().contains("redcat"), "{err}");
    }

    #[test]
    fn a_newer_format_is_refused() {
        let err = parse("format = 2\n", "config.toml").expect_err("too new");
        assert!(matches!(err, ConfigError::TooNew { found: 2, .. }));
    }

    #[test]
    fn a_windows_path_in_a_basic_string_fails_with_the_line() {
        // The trap users will hit: "C:\Users" is an invalid escape.
        let err = parse(
            "format = 1\n[general]\npath = \"C:\\Users\\pat\"\n",
            "config.toml",
        )
        .expect_err("invalid escape");
        assert!(err.to_string().contains("line 3"), "{err}");
    }

    #[test]
    fn retry_delays_and_no_counts() {
        let d = parse("", "config.toml").expect("empty").retry;
        assert_eq!(
            (d.scheduled_delay.as_secs(), d.realtime_delay.as_secs()),
            (60, 15)
        );
        let r = parse(
            "[retry]\nscheduled_delay = \"2m\"\nrealtime_delay = \"5s\"\n",
            "config.toml",
        )
        .expect("parses")
        .retry;
        assert_eq!(
            (r.scheduled_delay.as_secs(), r.realtime_delay.as_secs()),
            (120, 5)
        );
        // The counts are fixed (question 36).
        let err = parse("[retry]\nscheduled_attempts = 5\n", "config.toml")
            .expect_err("the count isn't a setting");
        assert!(err.to_string().contains("scheduled_attempts"), "{err}");
    }

    #[test]
    fn history_days_default_to_90_and_have_limits() {
        assert_eq!(
            parse("", "config.toml").expect("empty").history.keep_days,
            90
        );
        let set = parse("[history]\nkeep_days = 30\n", "config.toml").expect("parses");
        assert_eq!(set.history.keep_days, 30);
        for bad in ["0", "3651"] {
            let err = parse(&format!("[history]\nkeep_days = {bad}\n"), "config.toml")
                .expect_err("out of range");
            assert!(err.to_string().contains("1 to 3650"), "{err}");
        }
    }
}
