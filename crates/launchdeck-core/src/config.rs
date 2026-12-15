//! `config.toml` (DESIGN §10.3, §10.5). M0 reads `format` and `[log]`; the
//! other sections belong to the milestones that use them and are not read
//! yet. A missing file means the defaults.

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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            format: FORMAT,
            log: LogSettings::default(),
        }
    }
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
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
