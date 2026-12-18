//! `tracing` setup: one rolling file per category, a background writer
//! thread, redaction, and the crash report on panic (DESIGN §12.3, §13).
//! No Windows dependencies: the folders to redact and the Windows build for
//! crash reports are passed in.
//!
//! An event's category is its `target`: `tracing::info!(target: "scheduler",
//! ...)`. Any other target goes to `activity`. Every warning and error also
//! goes to `error.log`.

pub mod crash;
pub mod redact;
pub mod time;
mod writer;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Sender, TrySendError};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Level, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{Layer, Registry};

pub use redact::Redactor;

/// The log categories, each with its own file (DESIGN §13.1). M0 had five;
/// `vault` came with FEAT-0020 and `mount` with FEAT-0026; the others arrive
/// with the milestone that writes to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Activity,
    Error,
    Scheduler,
    Supervisor,
    Perf,
    Vault,
    Mount,
    Macro,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Category::Activity,
        Category::Error,
        Category::Scheduler,
        Category::Supervisor,
        Category::Perf,
        Category::Vault,
        Category::Mount,
        Category::Macro,
    ];

    /// The name used as a `tracing` target and as the file stem.
    pub fn name(self) -> &'static str {
        match self {
            Category::Activity => "activity",
            Category::Error => "error",
            Category::Scheduler => "scheduler",
            Category::Supervisor => "supervisor",
            Category::Perf => "perf",
            Category::Vault => "vault",
            Category::Mount => "mount",
            Category::Macro => "macro",
        }
    }

    pub fn file_name(self) -> String {
        format!("{}.log", self.name())
    }

    fn from_target(target: &str) -> Category {
        Category::ALL
            .into_iter()
            .find(|c| c.name() == target)
            .unwrap_or(Category::Activity)
    }

    fn default_level(self) -> LevelFilter {
        match self {
            Category::Error => LevelFilter::WARN,
            _ => LevelFilter::INFO,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// How logging is set up. [`LogConfig::new`] gives DESIGN §13.1's defaults.
#[derive(Debug, Clone)]
pub struct LogConfig {
    pub logs_dir: PathBuf,
    pub redactor: Redactor,
    levels: [LevelFilter; 8],
    /// Rotate a category's file when it would pass this size (2 MB).
    pub max_file_bytes: u64,
    /// Files per category, the live one included (5).
    pub files_per_category: usize,
    /// Rotated files older than this are deleted at start (14 days).
    pub keep_days: u64,
    /// Lines that may wait for the writer before new ones are dropped.
    pub channel_capacity: usize,
}

impl LogConfig {
    pub fn new(logs_dir: PathBuf, redactor: Redactor) -> Self {
        Self {
            logs_dir,
            redactor,
            levels: Category::ALL.map(Category::default_level),
            max_file_bytes: 2 * 1024 * 1024,
            files_per_category: 5,
            keep_days: 14,
            channel_capacity: 4096,
        }
    }

    /// A category's level, as `config.toml` sets it.
    pub fn set_level(&mut self, category: Category, level: LevelFilter) {
        self.levels[category.index()] = level;
    }

    pub fn level(&self, category: Category) -> LevelFilter {
        self.levels[category.index()]
    }
}

/// One formatted line on its way to the writer thread.
enum Msg {
    Line {
        category: Category,
        also_error: bool,
        text: String,
    },
    Flush(Sender<()>),
    Shutdown,
}

/// The number of recent lines kept for crash reports (DESIGN §12.3).
pub const RECENT_LINES: usize = 200;

/// Shared with the panic hook: the last [`RECENT_LINES`] lines, redacted.
pub type RecentLines = Arc<Mutex<VecDeque<String>>>;

/// Owns the writer thread. Dropping it flushes and stops the thread.
pub struct LogHandle {
    tx: Sender<Msg>,
    recent: RecentLines,
    thread: Option<JoinHandle<()>>,
}

impl LogHandle {
    /// Waits until every line sent before this call is written and flushed,
    /// or `timeout` passes. Returns whether it finished in time. Dropping a
    /// guard is not a flush anyone can rely on (docs/GOTCHAS.md, Logging).
    pub fn flush(&self, timeout: Duration) -> bool {
        let (done_tx, done_rx) = crossbeam_channel::bounded(1);
        if self.tx.send_timeout(Msg::Flush(done_tx), timeout).is_err() {
            return false;
        }
        done_rx.recv_timeout(timeout).is_ok()
    }

    /// The recent-lines buffer, for [`crash::install_panic_hook`].
    pub fn recent(&self) -> RecentLines {
        Arc::clone(&self.recent)
    }
}

impl Drop for LogHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Starts the writer thread and returns the subscriber to install (with
/// `tracing::dispatcher::set_global_default`, or `with_default` in a test)
/// and the handle that owns the thread.
pub fn start(config: LogConfig) -> std::io::Result<(Dispatch, LogHandle)> {
    std::fs::create_dir_all(&config.logs_dir)?;
    let (tx, rx) = crossbeam_channel::bounded(config.channel_capacity);
    let recent: RecentLines = Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_LINES)));
    let dropped = Arc::new(AtomicU64::new(0));

    let thread = writer::spawn(
        rx,
        config.clone(),
        Arc::clone(&recent),
        Arc::clone(&dropped),
    )?;
    let layer = CategoryLayer {
        tx: tx.clone(),
        levels: config.levels,
        dropped,
    };
    let dispatch = Dispatch::new(Registry::default().with(layer));
    Ok((
        dispatch,
        LogHandle {
            tx,
            recent,
            thread: Some(thread),
        },
    ))
}

struct CategoryLayer {
    tx: Sender<Msg>,
    levels: [LevelFilter; 8],
    dropped: Arc<AtomicU64>,
}

/// A span's fields, formatted once when it is created.
struct SpanFields(String);

impl<S> Layer<S> for CategoryLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut fields = FieldWriter::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(SpanFields(fields.fields));
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut more = FieldWriter::default();
        values.record(&mut more);
        let mut ext = span.extensions_mut();
        if let Some(existing) = ext.get_mut::<SpanFields>() {
            existing.0.push_str(&more.fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let meta = event.metadata();
        let category = Category::from_target(meta.target());
        let level = *meta.level();
        if self.levels[category.index()] < level {
            return;
        }

        let mut text = String::with_capacity(128);
        let _ = write!(
            text,
            "{} {:<5} ",
            time::UtcStamp::now().log_format(),
            level.as_str()
        );
        if let Some(scope) = ctx.event_scope(event) {
            let mut spans = String::new();
            for span in scope.from_root() {
                if let Some(fields) = span.extensions().get::<SpanFields>() {
                    spans.push_str(fields.0.trim_start());
                    spans.push(' ');
                }
            }
            if !spans.is_empty() {
                let _ = write!(text, "[{}] ", spans.trim_end());
            }
        }
        let mut fields = FieldWriter::default();
        event.record(&mut fields);
        text.push_str(&fields.message);
        text.push_str(&fields.fields);

        let msg = Msg::Line {
            category,
            also_error: level <= Level::WARN && category != Category::Error,
            text,
        };
        // Never block the caller: a full channel drops the line, and the
        // writer notes how many were dropped (DESIGN §13.1).
        if let Err(TrySendError::Full(_)) = self.tx.try_send(msg) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Formats an event's or span's fields. A field named `secret`, or starting
/// with `secret_`, is written as `***` whatever its value: the redaction for
/// values marked secret (DESIGN §13.4).
#[derive(Default)]
struct FieldWriter {
    message: String,
    fields: String,
}

fn is_secret(field: &Field) -> bool {
    let name = field.name();
    name == "secret" || name.starts_with("secret_")
}

impl Visit for FieldWriter {
    fn record_str(&mut self, field: &Field, value: &str) {
        if is_secret(field) {
            let _ = write!(self.fields, " {}=***", field.name());
        } else if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if is_secret(field) {
            let _ = write!(self.fields, " {}=***", field.name());
        } else if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn read(dir: &std::path::Path, category: Category) -> String {
        fs::read_to_string(dir.join(category.file_name())).unwrap_or_default()
    }

    fn with_logging(config: LogConfig, f: impl FnOnce()) -> LogHandle {
        let (dispatch, handle) = start(config).expect("logging starts");
        tracing::dispatcher::with_default(&dispatch, f);
        assert!(handle.flush(Duration::from_secs(10)), "flush finished");
        handle
    }

    #[test]
    fn events_go_to_their_category_and_warnings_also_to_error() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        let _h = with_logging(config, || {
            tracing::info!(target: "scheduler", "trigger fired");
            tracing::info!("plain activity");
            tracing::warn!(target: "supervisor", "heartbeat missed");
            tracing::error!(target: "error", "only in error");
            tracing::debug!(target: "scheduler", "below the level");
        });
        let scheduler = read(tmp.path(), Category::Scheduler);
        assert!(scheduler.contains("INFO  trigger fired"), "{scheduler}");
        assert!(!scheduler.contains("below the level"), "{scheduler}");
        assert!(read(tmp.path(), Category::Activity).contains("plain activity"));
        assert!(read(tmp.path(), Category::Supervisor).contains("WARN  heartbeat missed"));
        let error = read(tmp.path(), Category::Error);
        assert!(error.contains("heartbeat missed"), "{error}");
        assert!(error.contains("only in error"), "{error}");
        assert!(!error.contains("trigger fired"), "{error}");
    }

    #[test]
    fn levels_come_from_the_config() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        config.set_level(Category::Scheduler, LevelFilter::DEBUG);
        config.set_level(Category::Activity, LevelFilter::WARN);
        let _h = with_logging(config, || {
            tracing::debug!(target: "scheduler", "now visible");
            tracing::info!("now hidden");
        });
        assert!(read(tmp.path(), Category::Scheduler).contains("now visible"));
        assert!(!read(tmp.path(), Category::Activity).contains("now hidden"));
    }

    #[test]
    fn span_fields_prefix_the_line() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        let _h = with_logging(config, || {
            let span = tracing::info_span!("run", job = "backup", run = 7);
            let _g = span.enter();
            tracing::info!(target: "scheduler", files = 3, "pass done");
        });
        let line = read(tmp.path(), Category::Scheduler);
        assert!(
            line.contains("[job=backup run=7] pass done files=3"),
            "{line}"
        );
    }

    #[test]
    fn a_secret_marked_value_never_reaches_a_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        let known = "test-password-log-leak";
        let _h = with_logging(config, || {
            tracing::warn!(secret = known, "mounting");
            tracing::info!(secret_cmdline = %format!("/p {known}"), "mount command");
            let span = tracing::info_span!("mount", secret = known);
            let _g = span.enter();
            tracing::info!("inside");
        });
        for entry in fs::read_dir(tmp.path()).expect("readable").flatten() {
            let text = fs::read_to_string(entry.path()).expect("readable");
            assert!(
                !text.contains(known),
                "the test password reached {}",
                entry.file_name().to_string_lossy()
            );
        }
        assert!(read(tmp.path(), Category::Activity).contains("secret_cmdline=***"));
    }

    #[test]
    fn paths_are_redacted() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let data = tmp.path().join("app").join("LaunchDeckData");
        let app = tmp.path().join("app");
        let home = tmp.path().to_path_buf();
        let redactor = Redactor::new(true, Some(&data), Some(&app), Some(&home));
        let logs = data.join("logs");
        let config = LogConfig::new(logs.clone(), redactor);
        let (d, a, h) = (
            data.display().to_string(),
            app.display().to_string(),
            home.display().to_string(),
        );
        let _h = with_logging(config, || {
            tracing::info!("data {d} app {a} home {h}");
        });
        let line = read(&logs, Category::Activity);
        assert!(line.contains("data <data> app <app> home <home>"), "{line}");
    }

    #[test]
    fn files_rotate_by_size_and_keep_the_set_number() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        config.max_file_bytes = 1_000;
        config.files_per_category = 3;
        let _h = with_logging(config, || {
            for i in 0..200 {
                tracing::info!(target: "perf", "sample number {i:04} with some padding text");
            }
        });
        let mut names: Vec<String> = fs::read_dir(tmp.path())
            .expect("readable")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("perf"))
            .collect();
        names.sort();
        assert_eq!(names, ["perf.log", "perf.log.1", "perf.log.2"]);
        for n in &names {
            let len = fs::metadata(tmp.path().join(n)).expect("exists").len();
            assert!(len <= 1_000, "{n} is {len} bytes");
        }
        assert!(read(tmp.path(), Category::Perf).contains("sample number 0199"));
    }

    #[test]
    fn a_full_channel_drops_lines_with_a_note_instead_of_blocking() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        config.channel_capacity = 1;
        let _h = with_logging(config, || {
            for i in 0..5_000 {
                tracing::info!("burst {i}");
            }
        });
        // Whatever the writer kept up with, the caller never blocked, and
        // any drop is noted in error.log.
        let activity = read(tmp.path(), Category::Activity);
        let written = activity.lines().count();
        if written < 5_000 {
            let error = read(tmp.path(), Category::Error);
            assert!(error.contains("log lines dropped"), "{error}");
        }
    }

    #[test]
    fn recent_lines_are_kept_for_crash_reports() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let config = LogConfig::new(tmp.path().to_path_buf(), Redactor::default());
        let handle = with_logging(config, || {
            for i in 0..250 {
                tracing::info!("line {i}");
            }
        });
        let recent = handle.recent();
        let recent = recent.lock().expect("not poisoned");
        assert_eq!(recent.len(), RECENT_LINES);
        assert!(recent.back().is_some_and(|l| l.contains("line 249")));
    }
}
