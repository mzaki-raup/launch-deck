//! Redaction of the user's paths from log lines and crash reports
//! (DESIGN §12.3, §13.4).
//!
//! The data folder becomes `<data>`, the exe folder `<app>` and the user
//! profile `<home>`. The folders are inputs rather than looked up here, so
//! this crate stays platform-agnostic. Both folders are redacted, not only the
//! data folder: the exe folder is usually its parent, so redacting one alone
//! still leaks the user's path (docs/GOTCHAS.md, Tray, Startup and
//! Supervisor).

use std::path::Path;

/// Replaces known folders with their placeholders.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// Longest first, so a folder inside another is replaced before its
    /// parent.
    pairs: Vec<(String, &'static str)>,
}

impl Redactor {
    /// `enabled = false` (config `redact = false`) leaves lines as they are.
    pub fn new(
        enabled: bool,
        data: Option<&Path>,
        app: Option<&Path>,
        home: Option<&Path>,
    ) -> Self {
        if !enabled {
            return Self::default();
        }
        let mut pairs = Vec::new();
        for (path, placeholder) in [(data, "<data>"), (app, "<app>"), (home, "<home>")] {
            let Some(path) = path else { continue };
            let s = path
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_string();
            if s.is_empty() {
                continue;
            }
            // The verbatim form first, so `\\?\` doesn't survive in front of
            // the placeholder.
            if !s.starts_with(r"\\?\") {
                pairs.push((format!(r"\\?\{s}"), placeholder));
            }
            pairs.push((s, placeholder));
        }
        pairs.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
        Self { pairs }
    }

    /// The line with every known folder replaced. Matching ignores ASCII
    /// case, as Windows paths do: `d:\tools` and `D:\Tools` are one folder.
    pub fn apply(&self, line: &str) -> String {
        let mut out = line.to_string();
        for (needle, placeholder) in &self.pairs {
            out = replace_ignoring_ascii_case(&out, needle, placeholder);
        }
        out
    }
}

/// Replaces every match of `needle`, comparing ASCII letters without case.
/// ASCII lowercasing keeps every byte offset, so offsets found in the
/// lowered copy are valid in the original.
fn replace_ignoring_ascii_case(haystack: &str, needle: &str, with: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower_hay = haystack.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut from = 0;
    while let Some(found) = lower_hay[from..].find(&lower_needle) {
        let start = from + found;
        out.push_str(&haystack[from..start]);
        out.push_str(with);
        from = start + needle.len();
    }
    out.push_str(&haystack[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor() -> Redactor {
        Redactor::new(
            true,
            Some(Path::new(r"C:\Users\pat\Tools\LaunchDeck\LaunchDeckData")),
            Some(Path::new(r"C:\Users\pat\Tools\LaunchDeck")),
            Some(Path::new(r"C:\Users\pat")),
        )
    }

    #[test]
    fn nested_folders_get_the_most_specific_placeholder() {
        let r = redactor();
        assert_eq!(
            r.apply(r"opened C:\Users\pat\Tools\LaunchDeck\LaunchDeckData\jobs.toml"),
            r"opened <data>\jobs.toml"
        );
        assert_eq!(
            r.apply(r"exe C:\Users\pat\Tools\LaunchDeck\LaunchDeck.exe"),
            r"exe <app>\LaunchDeck.exe"
        );
        assert_eq!(
            r.apply(r"source C:\Users\pat\Documents\work"),
            r"source <home>\Documents\work"
        );
    }

    #[test]
    fn the_verbatim_prefix_goes_too() {
        assert_eq!(
            redactor().apply(r"at \\?\C:\Users\pat\Tools\LaunchDeck\LaunchDeckData\state"),
            r"at <data>\state"
        );
    }

    #[test]
    fn a_path_in_another_case_is_still_redacted() {
        let r = redactor();
        assert_eq!(
            r.apply(r"opened c:\users\PAT\tools\launchdeck\LaunchDeckData\jobs.toml"),
            r"opened <data>\jobs.toml"
        );
        assert_eq!(r.apply(r"C:\USERS\PAT\Desktop"), r"<home>\Desktop");
    }

    #[test]
    fn non_ascii_text_around_a_match_survives() {
        let r = redactor();
        assert_eq!(
            r.apply(r"é C:\Users\pat\Dökumente ü"),
            r"é <home>\Dökumente ü"
        );
    }

    #[test]
    fn disabled_changes_nothing() {
        let r = Redactor::new(false, Some(Path::new(r"C:\Users\pat")), None, None);
        assert_eq!(r.apply(r"C:\Users\pat\x"), r"C:\Users\pat\x");
    }
}
