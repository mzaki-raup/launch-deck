//! Path tokens in `jobs.toml` and `config.toml` (DESIGN §10.4,
//! docs/specs/jobs.md §4.5). Pure string work, so it behaves the same on
//! every platform the tests run on; the agent supplies the values.

/// The tokens a path may use.
pub const TOKENS: [&str; 5] = [
    "LD_DRIVE",
    "LD_DATA",
    "LD_EXE_DIR",
    "USERPROFILE",
    "DESKTOP",
];

/// What each token stands for on this run, filled in by the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenValues {
    /// The exe's drive, such as `E:`.
    pub ld_drive: String,
    pub ld_data: String,
    pub ld_exe_dir: String,
    pub userprofile: String,
    pub desktop: String,
}

impl TokenValues {
    fn get(&self, token: &str) -> Option<&str> {
        match token {
            "LD_DRIVE" => Some(&self.ld_drive),
            "LD_DATA" => Some(&self.ld_data),
            "LD_EXE_DIR" => Some(&self.ld_exe_dir),
            "USERPROFILE" => Some(&self.userprofile),
            "DESKTOP" => Some(&self.desktop),
            _ => None,
        }
    }
}

/// Every `{NAME}` in `raw` whose name looks like a token (a capital letter,
/// then capital letters, digits and `_`), with its byte offset. Other braces are part of a
/// file name.
fn token_like(raw: &str) -> impl Iterator<Item = (usize, &str)> {
    raw.match_indices('{').filter_map(move |(start, _)| {
        let rest = &raw[start + 1..];
        let end = rest.find('}')?;
        let name = &rest[..end];
        let looks = name.starts_with(|c: char| c.is_ascii_uppercase())
            && name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        looks.then_some((start, name))
    })
}

/// The first misspelt token in `raw`: something written like a token that
/// isn't one of [`TOKENS`].
pub fn unknown_token(raw: &str) -> Option<&str> {
    token_like(raw)
        .map(|(_, name)| name)
        .find(|name| !TOKENS.contains(name))
}

/// Whether a Windows path is absolute (`C:\…`, `C:/…`, `\\server\…`) or
/// rooted (`\…`). Anything else is relative to the data folder.
fn is_rooted(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with('\\')
        || path.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/'))
}

/// Expands the tokens in `raw`, then makes a relative result relative to the
/// data folder. The file was checked at load, so an unknown token can't
/// reach here; one that does is left as written.
pub fn expand(raw: &str, values: &TokenValues, data_root: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 32);
    let mut copied = 0;
    for (start, name) in token_like(raw) {
        if let Some(value) = values.get(name) {
            out.push_str(&raw[copied..start]);
            out.push_str(value);
            copied = start + name.len() + 2;
        }
    }
    out.push_str(&raw[copied..]);
    if is_rooted(&out) {
        out
    } else {
        format!("{}\\{out}", data_root.trim_end_matches(['\\', '/']))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> TokenValues {
        TokenValues {
            ld_drive: "E:".into(),
            ld_data: r"E:\LaunchDeck\LaunchDeckData".into(),
            ld_exe_dir: r"E:\LaunchDeck".into(),
            userprofile: r"C:\Users\test-user".into(),
            desktop: r"C:\Users\test-user\Desktop".into(),
        }
    }

    #[test]
    fn every_token_expands() {
        let v = values();
        let data = r"E:\LaunchDeck\LaunchDeckData";
        assert_eq!(
            expand(r"{LD_DRIVE}\vaults\a.hc", &v, data),
            r"E:\vaults\a.hc"
        );
        assert_eq!(
            expand(r"{LD_DATA}\x", &v, data),
            r"E:\LaunchDeck\LaunchDeckData\x"
        );
        assert_eq!(expand(r"{LD_EXE_DIR}\x", &v, data), r"E:\LaunchDeck\x");
        assert_eq!(
            expand(r"{USERPROFILE}\x", &v, data),
            r"C:\Users\test-user\x"
        );
        assert_eq!(
            expand(r"{DESKTOP}\x", &v, data),
            r"C:\Users\test-user\Desktop\x"
        );
    }

    #[test]
    fn relative_paths_are_inside_the_data_folder() {
        let v = values();
        assert_eq!(
            expand(r"runtimes\py\python.exe", &v, r"E:\D\"),
            r"E:\D\runtimes\py\python.exe"
        );
        assert_eq!(expand(r"D:\abs", &v, r"E:\D"), r"D:\abs");
        assert_eq!(expand(r"\\nas\share", &v, r"E:\D"), r"\\nas\share");
    }

    #[test]
    fn other_braces_are_part_of_the_name() {
        let v = values();
        assert_eq!(unknown_token(r"D:\{backup}\{2026}\x"), None);
        assert_eq!(expand(r"D:\{backup}\x", &v, r"E:\D"), r"D:\{backup}\x");
    }

    #[test]
    fn a_misspelt_token_is_found() {
        assert_eq!(unknown_token(r"{LD_DIRVE}\x"), Some("LD_DIRVE"));
        assert_eq!(unknown_token(r"{LD_DRIVE}\{HOME}"), Some("HOME"));
        assert_eq!(unknown_token(r"{LD_DRIVE}\x"), None);
    }
}
