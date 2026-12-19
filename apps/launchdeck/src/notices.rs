//! The error digest, per-job failure notices and the tray's error state, on
//! the UI thread (DESIGN §13.3; docs/specs/notifications.md). The scheduler
//! hands each failed run over through a [`FailureFeed`].

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use launchdeck_core::config::NotifySettings;
use launchdeck_core::notify::{self, FailedRun, Marks, NoticeLimit};
use launchdeck_platform_win::tray::{self, Ui, UiWaker};

/// How long a job name may be in a notice: cut in the middle beyond it.
const NAME_MAX: usize = 32;

/// The most failed runs waiting for the UI thread. Beyond it the oldest go:
/// a list of names gets shorter, nothing else.
const FEED_MAX: usize = 256;

/// A run that failed for good, as the scheduler saw it end.
pub struct Failure {
    pub run: FailedRun,
    /// Its error: never a secret (DESIGN §13.4).
    pub error: String,
}

/// Failed runs on their way from the scheduler thread to the UI thread:
/// bounded, and one wake-up per batch.
#[derive(Default)]
pub struct FailureFeed {
    inner: Mutex<Feed>,
}

#[derive(Default)]
struct Feed {
    waiting: Vec<Failure>,
    dropped: usize,
    waker: Option<UiWaker>,
}

impl FailureFeed {
    fn lock(&self) -> MutexGuard<'_, Feed> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// From the scheduler thread.
    pub fn push(&self, failure: Failure) {
        let mut feed = self.lock();
        if feed.waiting.len() >= FEED_MAX {
            feed.waiting.remove(0);
            feed.dropped += 1;
        }
        let first = feed.waiting.is_empty();
        feed.waiting.push(failure);
        if first && let Some(waker) = feed.waker {
            waker.wake();
        }
    }

    fn set_waker(&self, waker: UiWaker) {
        let mut feed = self.lock();
        feed.waker = Some(waker);
        if !feed.waiting.is_empty() {
            waker.wake();
        }
    }

    fn take(&self) -> (Vec<Failure>, usize) {
        let mut feed = self.lock();
        (
            std::mem::take(&mut feed.waiting),
            std::mem::take(&mut feed.dropped),
        )
    }
}

/// What the balloon that is up is about, for a click on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Failures,
    Other,
}

pub struct Notices {
    settings: NotifySettings,
    state_dir: PathBuf,
    marks: Marks,
    /// The failed runs of the last two days, oldest first.
    runs: Vec<FailedRun>,
    /// The jobs that ask for a notice of their own.
    notify: HashSet<String>,
    limit: NoticeLimit,
    feed: Arc<FailureFeed>,
    /// When the daily digest is next due.
    due: Option<Timestamp>,
    shown: Option<Shown>,
}

impl Notices {
    /// `runs`: the failed runs the history holds, as stored. `feed`: what
    /// the scheduler hands over. `notify`: the jobs with `notify.on_failure`.
    pub fn new(
        settings: NotifySettings,
        state_dir: PathBuf,
        runs: Vec<FailedRun>,
        feed: Arc<FailureFeed>,
        notify: HashSet<String>,
    ) -> Self {
        let (marks, error) = notify::read_marks(&state_dir);
        if let Some(e) = error {
            tracing::warn!("{e}");
        }
        let runs = runs.into_iter().map(shortened).collect();
        Self {
            settings,
            state_dir,
            marks,
            runs,
            notify,
            limit: NoticeLimit::default(),
            feed,
            due: None,
            shown: None,
        }
    }

    /// Whether `job` gets a notice of its own when it fails.
    pub fn notifies(&self, job_id: &str) -> bool {
        self.settings.on_each_failure || self.notify.contains(job_id)
    }

    /// The icon is up: the error state, the start's digest, the daily time.
    pub fn ready(&mut self, ui: &Ui) {
        let now = ZonedDateTime::now();
        let looked = self.marks.looked_at;
        ui.set_errors(
            self.runs
                .iter()
                .any(|r| looked.is_none_or(|at| r.ended_at > at)),
        );
        self.feed.set_waker(ui.waker());
        if self.settings.digest.at_start() {
            self.digest(ui, &now);
        }
        self.arm(ui, &now);
    }

    /// Another notice went up (a restart, safe mode): a click on it isn't
    /// about failures.
    pub fn other_shown(&mut self) {
        self.shown = Some(Shown::Other);
    }

    /// The scheduler handed over failed runs.
    pub fn collect(&mut self, ui: &Ui) {
        let (failures, dropped) = self.feed.take();
        if dropped > 0 {
            tracing::warn!(
                "{dropped} failed runs came faster than they could be shown; the digest names fewer jobs"
            );
        }
        if failures.is_empty() {
            return;
        }
        ui.set_errors(true);
        for Failure { run, error } in failures {
            let run = shortened(run);
            if self.notifies(&run.job_id) {
                match self.limit.failed(&run.job_id, run.ended_at) {
                    Some(held) => {
                        let (title, text) = failure_notice(&run, &error, held);
                        tracing::info!("failure notice for job '{}' shown", run.job_id);
                        ui.notify(&title, &text);
                        self.shown = Some(Shown::Failures);
                    }
                    None => tracing::info!(
                        "failure notice for job '{}' held back: one was shown within the hour",
                        run.job_id
                    ),
                }
            }
            self.runs.push(run);
        }
    }

    /// The digest timer fired.
    pub fn digest_due(&mut self, ui: &Ui) {
        let now = ZonedDateTime::now();
        match self.due {
            // Early: the clock moved since it was armed.
            Some(due) if due > now.timestamp() => self.arm(ui, &now),
            _ => {
                self.digest(ui, &now);
                self.due = None;
                self.arm(ui, &now);
            }
        }
    }

    /// The PC woke, or the clock or time zone changed: a digest missed
    /// meanwhile is shown now, and the next time is worked out again.
    pub fn clock_moved(&mut self, ui: &Ui) {
        if self.due.is_some_and(|due| due <= Timestamp::now()) {
            self.digest_due(ui);
        } else {
            self.due = None;
            self.arm(ui, &ZonedDateTime::now());
        }
    }

    /// Open Settings, or a click on a failures notice: the failures since
    /// the user last looked, then the error state is cleared.
    pub fn open_settings(&mut self, ui: &Ui) {
        let now = ZonedDateTime::now();
        let failures = notify::summary(&self.runs, self.marks.looked_at, &now).map_or_else(
            || "No failures since you last looked.".to_string(),
            |s| {
                format!(
                    "Failures since you last looked:\n\n{s}\n\nThe details are in the logs folder."
                )
            },
        );
        ui.show_box(format!(
            "{failures}\n\nThe settings app arrives in milestone M3."
        ));
        self.marks.looked_at = Some(now.timestamp());
        self.save();
        ui.set_errors(false);
    }

    pub fn clicked(&mut self, ui: &Ui) {
        if self.shown.take() == Some(Shown::Failures) {
            self.open_settings(ui);
        }
    }

    pub fn suppressed(&mut self) {
        tracing::info!(
            "Windows didn't show the notice (Do not disturb or the like); the tray icon keeps the news"
        );
        self.shown = None;
    }

    fn digest(&mut self, ui: &Ui, now: &ZonedDateTime) {
        let cutoff = now.timestamp() - notify::KEEP;
        self.runs.retain(|r| r.ended_at >= cutoff);
        let Some(text) = notify::summary(&self.runs, self.marks.last_digest, now) else {
            tracing::info!("error digest: nothing to report");
            return;
        };
        tracing::info!("error digest shown: {text}");
        ui.notify("Launch Deck: errors", &text);
        self.shown = Some(Shown::Failures);
        self.marks.last_digest = Some(now.timestamp());
        self.save();
    }

    fn arm(&mut self, ui: &Ui, now: &ZonedDateTime) {
        if !self.settings.digest.daily() {
            return;
        }
        let due = *self.due.get_or_insert_with(|| {
            notify::next_digest(
                now.timestamp(),
                &TimeZone::system(),
                self.settings.digest_time,
            )
        });
        let after = now.timestamp().duration_until(due);
        ui.arm_digest(after.try_into().unwrap_or_default());
    }

    fn save(&self) {
        if let Err(e) = notify::write_marks(&self.state_dir, &self.marks) {
            tracing::error!("{e}; the next start may show a digest again");
        }
    }
}

/// A failed run with its job's name cut to fit a notice.
fn shortened(mut run: FailedRun) -> FailedRun {
    run.job_name = tray::shorten_middle(&run.job_name, NAME_MAX);
    run
}

/// A job's own failure notice: a title and a text. `held`: the failures of
/// this job not shown in the last hour.
fn failure_notice(run: &FailedRun, error: &str, held: u32) -> (String, String) {
    let mut text = match run.attempts {
        0 | 1 => error.to_string(),
        n => format!("After {n} attempts: {error}"),
    };
    match held {
        0 => {}
        1 => text.push_str(" It also failed once more since the last notice."),
        n => text.push_str(&format!(
            " It also failed {n} more times since the last notice."
        )),
    }
    (format!("{} failed", run.job_name), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(attempts: u32) -> FailedRun {
        FailedRun {
            job_id: "backup".into(),
            job_name: "Nightly backup".into(),
            kind: "script".into(),
            ended_at: Timestamp::UNIX_EPOCH,
            attempts,
        }
    }

    #[test]
    fn a_failure_notice_names_the_job_its_attempts_and_what_it_held_back() {
        assert_eq!(
            failure_notice(&run(1), "exit code 2", 0),
            ("Nightly backup failed".into(), "exit code 2".into())
        );
        assert_eq!(
            failure_notice(&run(4), "exit code 2", 3).1,
            "After 4 attempts: exit code 2 It also failed 3 more times since the last notice."
        );
    }

    #[test]
    fn the_feed_keeps_the_newest_and_counts_what_it_dropped() {
        let feed = FailureFeed::default();
        for i in 0..FEED_MAX + 2 {
            let mut r = run(1);
            r.job_id = i.to_string();
            feed.push(Failure {
                run: r,
                error: String::new(),
            });
        }
        let (waiting, dropped) = feed.take();
        assert_eq!(waiting.len(), FEED_MAX);
        assert_eq!(dropped, 2);
        assert_eq!(waiting[0].run.job_id, "2");
        assert!(feed.take().0.is_empty());
    }

    #[test]
    fn a_long_job_name_is_cut_to_fit() {
        let mut long = run(1);
        long.job_name = "x".repeat(80);
        assert_eq!(shortened(long).job_name.chars().count(), NAME_MAX);
    }
}
