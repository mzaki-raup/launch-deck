//! The crash report written on a panic (DESIGN §12.3):
//! `crash\<date>-<time>.txt` with the version, the Windows build, the panic
//! message and backtrace, and the last log lines, all redacted. The newest
//! 20 are kept. No secret is ever in one: log lines were already redacted,
//! and values marked secret never became text (DESIGN §13.4).

use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};

use crate::time::UtcStamp;
use crate::{RecentLines, Redactor};

/// Crash reports kept; older ones are deleted when a new one is written.
pub const KEEP_REPORTS: usize = 20;

/// What a crash report needs besides the panic itself.
#[derive(Debug, Clone)]
pub struct CrashContext {
    pub crash_dir: PathBuf,
    pub version: String,
    /// The Windows build, from `launchdeck-platform-win`.
    pub os: String,
    pub redactor: Redactor,
    pub recent: RecentLines,
}

/// Installs a panic hook that writes a crash report, then runs the hook
/// that was there before (which prints the panic in a debug build).
pub fn install_panic_hook(ctx: CrashContext) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_report(
            &ctx,
            &panic_text(info),
            &Backtrace::force_capture().to_string(),
        );
        previous(info);
    }));
}

fn panic_text(info: &PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".to_string());
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("unnamed");
    match info.location() {
        Some(l) => format!(
            "thread '{name}' panicked at {}:{}: {message}",
            l.file(),
            l.line()
        ),
        None => format!("thread '{name}' panicked: {message}"),
    }
}

/// Writes one report and prunes old ones. Returns the report's path.
pub fn write_report(ctx: &CrashContext, panic: &str, backtrace: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(&ctx.crash_dir)?;
    let stamp = UtcStamp::now();
    let mut path = ctx.crash_dir.join(format!("{}.txt", stamp.file_format()));
    let mut n = 1;
    while path.exists() {
        path = ctx
            .crash_dir
            .join(format!("{}-{n}.txt", stamp.file_format()));
        n += 1;
    }

    let mut text = String::with_capacity(16 * 1024);
    text.push_str("Launch Deck crash report\n");
    text.push_str(&format!("Time: {}\n", stamp.log_format()));
    text.push_str(&format!("Version: {}\n", ctx.version));
    text.push_str(&format!("Windows: {}\n\n", ctx.os));
    text.push_str(&format!("{panic}\n\nBacktrace:\n{backtrace}\n\n"));
    text.push_str("Last log lines:\n");
    // try_lock: the panic may have happened while the log thread held it.
    if let Ok(recent) = ctx.recent.try_lock() {
        for line in recent.iter() {
            text.push_str(line);
            text.push('\n');
        }
    } else {
        text.push_str("(unavailable: the log buffer was in use)\n");
    }

    fs::write(&path, ctx.redactor.apply(&text))?;
    prune(&ctx.crash_dir);
    Ok(path)
}

/// Keeps the newest [`KEEP_REPORTS`] reports. Names sort by time.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    if reports.len() <= KEEP_REPORTS {
        return;
    }
    reports.sort();
    let excess = reports.len() - KEEP_REPORTS;
    for p in reports.into_iter().take(excess) {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    fn context(dir: &Path, home: &Path) -> CrashContext {
        let recent: RecentLines = Arc::new(Mutex::new(VecDeque::from([format!(
            "activity: opened {}",
            home.join("work").display()
        )])));
        CrashContext {
            crash_dir: dir.join("crash"),
            version: "0.0.0".into(),
            os: "Windows 11 build 26300".into(),
            redactor: Redactor::new(true, None, None, Some(home)),
            recent,
        }
    }

    #[test]
    fn a_report_has_every_part_and_is_redacted() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let ctx = context(tmp.path(), &home);
        let panic = format!(
            "thread 'main' panicked at {}: boom",
            home.join("src.rs").display()
        );
        let path = write_report(&ctx, &panic, "0: frame").expect("written");
        assert_eq!(path.parent(), Some(ctx.crash_dir.as_path()));
        let text = fs::read_to_string(&path).expect("readable");
        for part in [
            "Version: 0.0.0",
            "Windows: Windows 11 build 26300",
            "boom",
            "0: frame",
            "Last log lines:",
        ] {
            assert!(text.contains(part), "missing {part}: {text}");
        }
        assert!(text.contains("<home>"), "{text}");
        assert!(!text.contains(&home.display().to_string()), "{text}");
    }

    #[test]
    fn only_the_newest_twenty_are_kept() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ctx = context(tmp.path(), &tmp.path().join("home"));
        fs::create_dir_all(&ctx.crash_dir).expect("dir");
        for i in 0..25 {
            fs::write(
                ctx.crash_dir.join(format!("2000-01-01-0000{i:02}Z.txt")),
                "old",
            )
            .expect("write");
        }
        write_report(&ctx, "boom", "").expect("written");
        let count = fs::read_dir(&ctx.crash_dir).expect("readable").count();
        assert_eq!(count, KEEP_REPORTS);
        assert!(!ctx.crash_dir.join("2000-01-01-000000Z.txt").exists());
    }
}
