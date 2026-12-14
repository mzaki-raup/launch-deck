//! The log thread: receives formatted lines, redacts them, writes each to
//! its category's file with size-based rotation, and keeps the recent lines
//! for crash reports (DESIGN §13.1).

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crossbeam_channel::Receiver;

use crate::{Category, LogConfig, Msg, RECENT_LINES, RecentLines};

pub(crate) fn spawn(
    rx: Receiver<Msg>,
    config: LogConfig,
    recent: RecentLines,
    dropped: Arc<AtomicU64>,
) -> io::Result<JoinHandle<()>> {
    remove_expired(&config);
    std::thread::Builder::new()
        .name("log".into())
        .spawn(move || run(&rx, &config, &recent, &dropped))
}

fn run(rx: &Receiver<Msg>, config: &LogConfig, recent: &RecentLines, dropped: &AtomicU64) {
    let mut files: Vec<RotatingFile> = Category::ALL
        .iter()
        .map(|c| {
            RotatingFile::new(
                config.logs_dir.join(c.file_name()),
                config.max_file_bytes,
                config.files_per_category,
            )
        })
        .collect();

    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Line {
                category,
                also_error,
                text,
            } => {
                let line = config.redactor.apply(&text);
                files[category.index()].write_line(&line);
                if also_error {
                    files[Category::Error.index()].write_line(&line);
                }
                if let Ok(mut r) = recent.lock() {
                    if r.len() == RECENT_LINES {
                        r.pop_front();
                    }
                    r.push_back(format!("{}: {line}", category.name()));
                }
            }
            Msg::Flush(done) => {
                note_dropped(&mut files, dropped);
                flush_all(&mut files);
                let _ = done.send(());
                continue;
            }
            Msg::Shutdown => break,
        }
        // Write in batches; flush once the queue is empty, so a quiet app
        // has everything on disk without a flush per line.
        if rx.is_empty() {
            note_dropped(&mut files, dropped);
            flush_all(&mut files);
        }
    }
    note_dropped(&mut files, dropped);
    flush_all(&mut files);
}

fn note_dropped(files: &mut [RotatingFile], dropped: &AtomicU64) {
    let n = dropped.swap(0, Ordering::Relaxed);
    if n > 0 {
        let line = format!(
            "{} WARN  {n} log lines dropped: the log writer could not keep up",
            crate::time::UtcStamp::now().log_format()
        );
        files[Category::Error.index()].write_line(&line);
    }
}

fn flush_all(files: &mut [RotatingFile]) {
    for f in files {
        f.flush();
    }
}

/// Deletes rotated files (`<category>.log.<n>`) older than `keep_days`.
fn remove_expired(config: &LogConfig) {
    let Ok(entries) = fs::read_dir(&config.logs_dir) else {
        return;
    };
    let max_age = Duration::from_secs(config.keep_days * 86_400);
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rotated = Category::ALL.iter().any(|c| {
            name.strip_prefix(&format!("{}.", c.file_name()))
                .is_some_and(|n| n.parse::<u32>().is_ok())
        });
        if !rotated {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A category's file: `<name>.log`, rotated to `.1`, `.2`, … by size.
struct RotatingFile {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    size: u64,
    max_bytes: u64,
    files: usize,
}

impl RotatingFile {
    fn new(path: PathBuf, max_bytes: u64, files: usize) -> Self {
        Self {
            path,
            file: None,
            size: 0,
            max_bytes,
            files: files.max(1),
        }
    }

    fn write_line(&mut self, line: &str) {
        let len = line.len() as u64 + 1;
        if self.file.is_none() {
            self.open();
        }
        if self.size > 0 && self.size + len > self.max_bytes {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        // A failed write can't be logged anywhere better; the next open
        // retries.
        if file
            .write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .is_ok()
        {
            self.size += len;
        } else {
            self.file = None;
        }
    }

    fn open(&mut self) {
        let opened = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path);
        if let Ok(f) = opened {
            self.size = f.metadata().map(|m| m.len()).unwrap_or(0);
            self.file = Some(BufWriter::new(f));
        }
    }

    fn rotate(&mut self) {
        if let Some(mut f) = self.file.take() {
            let _ = f.flush();
        }
        let numbered = |n: usize| -> PathBuf { suffixed(&self.path, n) };
        if self.files > 1 {
            let _ = fs::remove_file(numbered(self.files - 1));
            for n in (1..self.files - 1).rev() {
                let _ = fs::rename(numbered(n), numbered(n + 1));
            }
            let _ = fs::rename(&self.path, numbered(1));
        } else {
            let _ = fs::remove_file(&self.path);
        }
        self.size = 0;
        self.open();
    }

    fn flush(&mut self) {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
    }
}

fn suffixed(path: &Path, n: usize) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".{n}"));
    PathBuf::from(s)
}
