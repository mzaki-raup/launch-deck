//! The portable data folder (DESIGN §10.1, §10.2).
//!
//! `LaunchDeckData\` beside the exe, or `--data-dir <path>`. It is proven
//! writable by writing to it; if it isn't, resolution fails and nothing is
//! left behind. There is no fallback location: portability never breaks
//! silently (ADR-004).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The folder name beside the exe when no `--data-dir` is given.
pub const DEFAULT_DIR_NAME: &str = "LaunchDeckData";

/// Subfolders made once the folder is proven writable. The others in
/// DESIGN §10.2 (`vault`, `macros`, `runtimes`) are made by the milestone
/// that first writes to them.
pub const SUBDIRS: [&str; 3] = ["logs", "crash", "state"];

/// Windows' classic path limit; a `\\?\` prefix is kept on longer paths.
const MAX_PATH: usize = 260;

static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Why the data folder can't be used.
#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("{}", not_writable_message(path, source))]
    NotWritable { path: PathBuf, source: io::Error },
    #[error(
        "Launch Deck can't find the folder its exe is in, so it can't find its data folder: {0}"
    )]
    NoExeFolder(io::Error),
}

fn not_writable_message(path: &Path, source: &io::Error) -> String {
    let shown = for_display(path);
    let hint = if shown
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("program files")
    {
        "\nFolders under Program Files are read-only for normal users."
    } else {
        ""
    };
    // The OS error ends with its own code, so it goes last on its line.
    format!(
        "Launch Deck can't write to its data folder {}.\nWindows said: {source}{hint}\nMove the Launch Deck folder somewhere writable, or start it with --data-dir <folder>.",
        shown.display()
    )
}

/// A data folder that was proven writable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// The folder, without a `\\?\` prefix unless the path needs one.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `root/<name>`.
    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.root.join(name)
    }

    /// Whether `path` lies inside the data folder. Both sides are compared in
    /// the same form, so an existing path (which canonicalizes to `\\?\`) and
    /// a path that doesn't exist yet both work (docs/GOTCHAS.md, Storage).
    pub fn contains(&self, path: &Path) -> bool {
        comparable(path).starts_with(comparable(&self.root))
    }
}

/// Resolves the data folder: `explicit` if given, else `LaunchDeckData`
/// beside `exe`. Creates it if missing, proves it writable, then makes
/// [`SUBDIRS`]. On failure, every folder this call created is removed again.
pub fn resolve(explicit: Option<&Path>, exe: &Path) -> Result<DataDir, DataDirError> {
    let wanted = match explicit {
        Some(p) => std::path::absolute(p).map_err(|source| DataDirError::NotWritable {
            path: p.to_path_buf(),
            source,
        })?,
        None => exe
            .parent()
            .ok_or_else(|| {
                DataDirError::NoExeFolder(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{} has no parent folder", exe.display()),
                ))
            })?
            .join(DEFAULT_DIR_NAME),
    };

    let created = create_missing(&wanted).map_err(|source| DataDirError::NotWritable {
        path: wanted.clone(),
        source,
    })?;

    let proven = probe(&wanted).and_then(|()| {
        for sub in SUBDIRS {
            fs::create_dir_all(wanted.join(sub))?;
        }
        Ok(())
    });
    if let Err(source) = proven {
        remove_created(&created);
        return Err(DataDirError::NotWritable {
            path: wanted,
            source,
        });
    }

    let root = fs::canonicalize(&wanted).map_err(|source| DataDirError::NotWritable {
        path: wanted.clone(),
        source,
    })?;
    Ok(DataDir {
        root: for_display(&root),
    })
}

/// Creates `dir` and any missing parents, returning the folders it made,
/// deepest last.
fn create_missing(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
        .map(Path::to_path_buf)
        .collect();
    missing.reverse();
    let mut created = Vec::with_capacity(missing.len());
    for p in missing {
        match fs::create_dir(&p) {
            Ok(()) => created.push(p),
            // Another thread or process made it first: not ours to remove.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                remove_created(&created);
                return Err(e);
            }
        }
    }
    Ok(created)
}

/// Removes folders this call created, deepest first, without recursing: a
/// folder that gained contents meanwhile is left alone.
fn remove_created(created: &[PathBuf]) {
    for p in created.iter().rev() {
        let _ = fs::remove_dir(p);
    }
}

/// Writes and deletes a probe file whose name is unique per call, so two
/// threads or processes resolving the same folder never collide
/// (docs/GOTCHAS.md, Storage).
fn probe(dir: &Path) -> io::Result<()> {
    let n = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!(".ld-write-probe-{}-{n}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let written = file.write_all(b"ok").and_then(|()| file.sync_all());
    drop(file);
    let removed = fs::remove_file(&path);
    written?;
    removed
}

/// Strips a `\\?\` (or `\\?\UNC\`) prefix for anything stored or shown,
/// but keeps it on a path too long to work without it.
pub fn for_display(path: &Path) -> PathBuf {
    let stripped = strip_verbatim(path);
    if stripped.as_os_str().len() >= MAX_PATH {
        path.to_path_buf()
    } else {
        stripped
    }
}

/// The form both sides of a containment check are compared in: absolute,
/// canonical where the path exists, and never `\\?\`-prefixed.
fn comparable(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = fs::canonicalize(&absolute).unwrap_or(absolute);
    strip_verbatim(&canonical)
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_exe(dir: &Path) -> PathBuf {
        dir.join("LaunchDeck.exe")
    }

    #[test]
    fn defaults_to_launchdeckdata_beside_the_exe() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dd = resolve(None, &fake_exe(tmp.path())).expect("resolves");
        let expected =
            for_display(&fs::canonicalize(tmp.path().join(DEFAULT_DIR_NAME)).expect("exists"));
        assert_eq!(dd.root(), expected);
        for sub in SUBDIRS {
            assert!(dd.join(sub).is_dir(), "{sub} was created");
        }
    }

    #[test]
    fn an_explicit_folder_wins_and_is_created() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let explicit = tmp.path().join("a").join("b");
        let dd = resolve(Some(&explicit), &fake_exe(tmp.path())).expect("resolves");
        assert!(dd.root().ends_with(Path::new("a").join("b")));
        assert!(!tmp.path().join(DEFAULT_DIR_NAME).exists());
        assert!(dd.join("logs").is_dir());
    }

    #[test]
    fn no_probe_file_is_left_behind() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dd = resolve(None, &fake_exe(tmp.path())).expect("resolves");
        let leftovers: Vec<_> = fs::read_dir(dd.root())
            .expect("readable")
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".ld-write-probe")
            })
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn an_unwritable_folder_is_refused_and_nothing_is_created() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // A file where a parent folder should be: nothing can be made below it.
        let blocker = tmp.path().join("blocker");
        fs::write(&blocker, b"x").expect("write blocker");
        let wanted = blocker.join("data");
        let err = resolve(Some(&wanted), &fake_exe(tmp.path())).expect_err("refused");
        let DataDirError::NotWritable { path, .. } = &err else {
            panic!("wrong error kind");
        };
        assert_eq!(path, &wanted);
        let message = err.to_string();
        assert!(
            message.contains("can't write to its data folder"),
            "{message}"
        );
        assert!(message.contains("--data-dir"), "{message}");
        let names: Vec<_> = fs::read_dir(tmp.path())
            .expect("readable")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["blocker"], "nothing else was created");
    }

    #[test]
    fn program_files_gets_a_hint() {
        let message = not_writable_message(
            Path::new(r"C:\Program Files\LaunchDeck\LaunchDeckData"),
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        assert!(message.contains("read-only for normal users"), "{message}");
    }

    #[test]
    fn eight_threads_resolving_one_folder_all_succeed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let exe = fake_exe(tmp.path());
        let results: Vec<_> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8).map(|_| s.spawn(|| resolve(None, &exe))).collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("thread finished"))
                .collect()
        });
        for r in &results {
            assert!(r.is_ok(), "{:?}", r.as_ref().err().map(ToString::to_string));
        }
    }

    #[test]
    fn verbatim_prefix_is_stripped_unless_the_path_is_long() {
        assert_eq!(
            for_display(Path::new(r"\\?\D:\Tools\LaunchDeckData")),
            PathBuf::from(r"D:\Tools\LaunchDeckData")
        );
        assert_eq!(
            for_display(Path::new(r"\\?\UNC\nas\share\LaunchDeckData")),
            PathBuf::from(r"\\nas\share\LaunchDeckData")
        );
        let long = format!(r"\\?\D:\{}", "x".repeat(300));
        assert_eq!(for_display(Path::new(&long)), PathBuf::from(&long));
    }

    #[test]
    fn containment_works_for_existing_and_missing_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dd = resolve(None, &fake_exe(tmp.path())).expect("resolves");
        // Exists, so it canonicalizes (to `\\?\` on Windows).
        assert!(dd.contains(&dd.join("logs")));
        assert!(dd.contains(&fs::canonicalize(dd.join("logs")).expect("exists")));
        // Doesn't exist yet.
        assert!(dd.contains(&dd.join("state").join("new.db")));
        // Outside.
        assert!(!dd.contains(tmp.path()));
        assert!(!dd.contains(&tmp.path().join("LaunchDeckDataX")));
    }
}
