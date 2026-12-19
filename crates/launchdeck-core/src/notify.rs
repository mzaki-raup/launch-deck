//! The daily error digest, per-job failure notices and `state\notify.toml`
//! (DESIGN §13.3; docs/specs/notifications.md). What is shown, and when;
//! the tray in `launchdeck-platform-win` shows it.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::schedule::{Schedule, TimeOfDay};

/// The file, in the data folder's `state` folder (ADR-037).
pub const FILE: &str = "notify.toml";

const FORMAT: u32 = 1;

/// How long a job's failure notice holds back the next one (question 66).
pub const NOTICE_GAP: SignedDuration = SignedDuration::from_hours(1);

/// How far back the failures kept in memory reach: yesterday's start is at
/// most two days ago.
pub const KEEP: SignedDuration = SignedDuration::from_hours(48);

/// A run that failed for good (docs/specs/notifications.md §4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedRun {
    pub job_id: String,
    /// As shown: already cut to fit.
    pub job_name: String,
    /// `mount`, `share` or `script`.
    pub kind: String,
    pub ended_at: Timestamp,
    /// The attempts the run took, 1 for none retried.
    pub attempts: u32,
}

/// The failures since `after`, today and yesterday in `now`'s time zone,
/// grouped by day and job type; `None` when there are none.
pub fn summary(
    runs: &[FailedRun],
    after: Option<Timestamp>,
    now: &ZonedDateTime,
) -> Option<String> {
    let today = now.date();
    let yesterday = today.yesterday().ok()?;
    let mut days: BTreeMap<Date, Vec<&FailedRun>> = BTreeMap::new();
    for run in runs
        .iter()
        .filter(|r| after.is_none_or(|a| r.ended_at > a) && r.ended_at <= now.timestamp())
    {
        let day = run
            .ended_at
            .to_zoned_datetime(now.time_zone().clone())
            .date();
        if day == today || day == yesterday {
            days.entry(day).or_default().push(run);
        }
    }
    if days.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(runs) = days.get(&yesterday) {
        parts.push(format!("Yesterday: {}.", day_text(runs)));
    }
    match days.get(&today) {
        Some(runs) => parts.push(format!("Today: {}.", day_text(runs))),
        None => parts.push("Today: no errors.".to_string()),
    }
    Some(parts.join(" "))
}

/// A job in a day's text: its id, its name and its attempts that day.
type JobLine<'a> = (&'a str, &'a str, u32);

/// One day's failures: "2 scripts failed (Backup ×3 attempts, Clean), 1
/// mount job failed (Work)".
fn day_text(runs: &[&FailedRun]) -> String {
    // Each kind, with each of its jobs in the order it first failed, and
    // the kind's count of failed runs.
    let mut kinds: Vec<(&str, Vec<JobLine>, usize)> = Vec::new();
    for run in runs {
        let at = match kinds.iter().position(|(k, ..)| *k == run.kind) {
            Some(at) => at,
            None => {
                kinds.push((&run.kind, Vec::new(), 0));
                kinds.len() - 1
            }
        };
        let (_, jobs, count) = &mut kinds[at];
        *count += 1;
        match jobs.iter_mut().find(|(id, ..)| *id == run.job_id) {
            Some((_, _, attempts)) => *attempts += run.attempts,
            None => jobs.push((&run.job_id, &run.job_name, run.attempts)),
        }
    }
    kinds
        .iter()
        .map(|(kind, jobs, count)| {
            const SHOWN: usize = 3;
            let mut names: Vec<String> = jobs
                .iter()
                .take(SHOWN)
                .map(|(_, name, attempts)| match attempts {
                    0 | 1 => (*name).to_string(),
                    n => format!("{name} ×{n} attempts"),
                })
                .collect();
            if jobs.len() > SHOWN {
                names.push(format!("and {} more", jobs.len() - SHOWN));
            }
            format!(
                "{count} {} failed ({})",
                kind_name(kind, *count),
                names.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A job type as a person says it, singular or plural.
fn kind_name(kind: &str, count: usize) -> String {
    let (one, many) = match kind {
        "mount" => ("mount job", "mount jobs"),
        "share" => ("network share", "network shares"),
        "script" => ("script", "scripts"),
        other => return format!("{other} job{}", if count == 1 { "" } else { "s" }),
    };
    (if count == 1 { one } else { many }).to_string()
}

/// When the daily digest is next due: the first `at` strictly after `now`
/// on the clock of `tz`, with a daily schedule's handling of DST changes
/// (docs/specs/scheduler.md §4.5).
pub fn next_digest(now: Timestamp, tz: &TimeZone, at: TimeOfDay) -> Timestamp {
    Schedule::Daily(vec![at])
        .next_after(now, tz)
        .unwrap_or(now + SignedDuration::from_hours(24))
}

/// At most one failure notice per job per [`NOTICE_GAP`] (question 66).
#[derive(Debug, Default)]
pub struct NoticeLimit {
    /// Per job: when its last notice was shown, and its failures since.
    jobs: HashMap<String, (Timestamp, u32)>,
}

impl NoticeLimit {
    /// A failure of `job_id` at `now`: `Some(n)` to show a notice, with `n`
    /// failures held back since the last one; `None` to show nothing.
    pub fn failed(&mut self, job_id: &str, now: Timestamp) -> Option<u32> {
        match self.jobs.get_mut(job_id) {
            Some((shown, missed)) if now.duration_since(*shown) < NOTICE_GAP => {
                *missed += 1;
                None
            }
            Some((shown, missed)) => {
                let held = *missed;
                *shown = now;
                *missed = 0;
                Some(held)
            }
            None => {
                self.jobs.insert(job_id.to_string(), (now, 0));
                Some(0)
            }
        }
    }
}

/// `state\notify.toml` (ADR-037).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    /// When a digest was last shown.
    pub last_digest: Option<Timestamp>,
    /// When the user last opened Settings.
    pub looked_at: Option<Timestamp>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    looked_at: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum MarksError {
    #[error("Couldn't read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    /// It was renamed to `set_aside`.
    #[error("{path} couldn't be read ({reason}); it was set aside as {set_aside}")]
    Damaged {
        path: String,
        reason: String,
        set_aside: String,
    },
    #[error("Couldn't write {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
}

/// The marks in `state_dir`. A missing file is no marks; a damaged one is
/// set aside as `notify.toml.bad` and counts as missing, with the error to
/// log.
pub fn read_marks(state_dir: &Path) -> (Marks, Option<MarksError>) {
    let path = state_dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Marks::default(), None),
        Err(source) => {
            let e = MarksError::Read {
                path: path.display().to_string(),
                source,
            };
            return (Marks::default(), Some(e));
        }
    };
    let parsed = toml::from_str::<File>(&text)
        .map_err(|e| e.message().to_string())
        .and_then(|f| {
            if f.format != FORMAT {
                return Err(format!("its format is {}", f.format));
            }
            let time = |t: Option<String>| -> Result<Option<Timestamp>, String> {
                t.map(|t| t.parse::<Timestamp>().map_err(|e| e.to_string()))
                    .transpose()
            };
            Ok(Marks {
                last_digest: time(f.last_digest)?,
                looked_at: time(f.looked_at)?,
            })
        });
    match parsed {
        Ok(marks) => (marks, None),
        Err(reason) => {
            let set_aside: PathBuf = state_dir.join(format!("{FILE}.bad"));
            let _ = std::fs::rename(&path, &set_aside);
            let e = MarksError::Damaged {
                path: path.display().to_string(),
                reason,
                set_aside: set_aside.display().to_string(),
            };
            (Marks::default(), Some(e))
        }
    }
}

/// Writes the marks whole: a temporary file, flushed, then renamed over the
/// old one.
pub fn write_marks(state_dir: &Path, marks: &Marks) -> Result<(), MarksError> {
    let path = state_dir.join(FILE);
    let failed = |source: std::io::Error| MarksError::Write {
        path: path.display().to_string(),
        source,
    };
    let file = File {
        format: FORMAT,
        last_digest: marks.last_digest.map(|t| t.to_string()),
        looked_at: marks.looked_at.map(|t| t.to_string()),
    };
    let text = toml::to_string(&file).map_err(|e| failed(std::io::Error::other(e)))?;
    let tmp = path.with_extension("toml.tmp");
    let mut out = std::fs::File::create(&tmp).map_err(failed)?;
    out.write_all(text.as_bytes())
        .and_then(|()| out.sync_all())
        .map_err(failed)?;
    drop(out);
    std::fs::rename(&tmp, &path).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tz() -> TimeZone {
        TimeZone::fixed(jiff::tz::offset(1))
    }

    fn at(text: &str) -> ZonedDateTime {
        text.parse::<jiff::civil::DateTime>()
            .expect("a date and time")
            .to_zoned_datetime(tz())
            .expect("in range")
    }

    fn failed(job: &str, kind: &str, ended: &str, attempts: u32) -> FailedRun {
        FailedRun {
            job_id: job.to_lowercase(),
            job_name: job.to_string(),
            kind: kind.to_string(),
            ended_at: at(ended).timestamp(),
            attempts,
        }
    }

    #[test]
    fn the_digest_groups_by_day_then_type_and_counts_attempts() {
        let now = at("2026-12-19T09:00");
        let runs = [
            failed("Backup", "script", "2026-12-18T02:00", 4),
            failed("Clean", "script", "2026-12-18T03:00", 1),
            failed("Backup", "script", "2026-12-18T20:00", 1),
            failed("Work", "mount", "2026-12-19T08:30", 1),
            // Two days ago: not today or yesterday.
            failed("Old", "share", "2026-12-17T23:59", 1),
        ];
        assert_eq!(
            summary(&runs, None, &now).expect("failures"),
            "Yesterday: 3 scripts failed (Backup ×5 attempts, Clean). \
             Today: 1 mount job failed (Work)."
        );
    }

    #[test]
    fn a_day_with_nothing_says_so_and_a_quiet_yesterday_is_left_out() {
        let now = at("2026-12-19T09:00");
        let only_yesterday = [failed("Nas", "share", "2026-12-18T10:00", 1)];
        assert_eq!(
            summary(&only_yesterday, None, &now).expect("failures"),
            "Yesterday: 1 network share failed (Nas). Today: no errors."
        );
        let only_today = [failed("Nas", "share", "2026-12-19T01:00", 1)];
        assert_eq!(
            summary(&only_today, None, &now).expect("failures"),
            "Today: 1 network share failed (Nas)."
        );
    }

    #[test]
    fn nothing_since_the_last_digest_means_no_digest() {
        let now = at("2026-12-19T09:00");
        let runs = [failed("Nas", "share", "2026-12-18T10:00", 1)];
        assert_eq!(summary(&[], None, &now), None);
        let shown = at("2026-12-18T11:00").timestamp();
        assert_eq!(summary(&runs, Some(shown), &now), None);
        // A failure after it is reported, alone.
        let later = [
            runs[0].clone(),
            failed("Work", "mount", "2026-12-19T08:00", 2),
        ];
        assert_eq!(
            summary(&later, Some(shown), &now).expect("failures"),
            "Today: 1 mount job failed (Work ×2 attempts)."
        );
    }

    #[test]
    fn many_jobs_of_one_type_name_three_then_count_the_rest() {
        let now = at("2026-12-19T09:00");
        let runs: Vec<FailedRun> = ["A", "B", "C", "D", "E"]
            .iter()
            .map(|j| failed(j, "script", "2026-12-19T08:00", 1))
            .collect();
        assert_eq!(
            summary(&runs, None, &now).expect("failures"),
            "Today: 5 scripts failed (A, B, C, and 2 more)."
        );
    }

    #[test]
    fn the_digest_is_due_today_until_its_time_then_tomorrow() {
        let nine = TimeOfDay { hour: 9, minute: 0 };
        let next = |now: &str| next_digest(at(now).timestamp(), &tz(), nine);
        assert_eq!(next("2026-12-19T08:59"), at("2026-12-19T09:00").timestamp());
        assert_eq!(next("2026-12-19T09:00"), at("2026-12-20T09:00").timestamp());
        // Across a year end.
        assert_eq!(next("2026-12-31T23:00"), at("2027-01-01T09:00").timestamp());
    }

    #[test]
    fn a_dst_change_keeps_the_local_time() {
        let berlin = TimeZone::get("Europe/Berlin").expect("the time zone database");
        let before = "2026-03-28T10:00"
            .parse::<jiff::civil::DateTime>()
            .expect("date")
            .to_zoned_datetime(berlin.clone())
            .expect("in range");
        let due = next_digest(
            before.timestamp(),
            &berlin,
            TimeOfDay { hour: 9, minute: 0 },
        )
        .to_zoned_datetime(berlin);
        assert_eq!(due.date(), jiff::civil::date(2026, 3, 29));
        assert_eq!((due.datetime().hour(), due.datetime().minute()), (9, 0));
    }

    #[test]
    fn one_notice_per_job_per_hour_counting_what_it_held_back() {
        let mut limit = NoticeLimit::default();
        let t0 = at("2026-12-19T09:00").timestamp();
        let m = |minutes: i64| t0 + SignedDuration::from_mins(minutes);
        assert_eq!(limit.failed("a", t0), Some(0));
        assert_eq!(limit.failed("a", m(10)), None);
        assert_eq!(limit.failed("a", m(59)), None);
        // Another job has its own hour.
        assert_eq!(limit.failed("b", m(30)), Some(0));
        assert_eq!(limit.failed("a", m(60)), Some(2));
        assert_eq!(limit.failed("a", m(61)), None);
    }

    #[test]
    fn the_marks_round_trip_and_a_damaged_file_is_set_aside() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(read_marks(dir.path()).0, Marks::default());
        let marks = Marks {
            last_digest: Some(at("2026-12-19T09:00").timestamp()),
            looked_at: None,
        };
        write_marks(dir.path(), &marks).expect("written");
        assert!(dir.path().join(FILE).is_file());
        assert!(!dir.path().join("notify.toml.tmp").exists());
        let (read, error) = read_marks(dir.path());
        assert_eq!(read, marks);
        assert!(error.is_none());

        std::fs::write(
            dir.path().join(FILE),
            "format = 1\nlast_digest = \"soon\"\n",
        )
        .expect("written");
        let (read, error) = read_marks(dir.path());
        assert_eq!(read, Marks::default());
        assert!(matches!(error, Some(MarksError::Damaged { .. })));
        assert!(dir.path().join("notify.toml.bad").is_file());
        assert!(!dir.path().join(FILE).exists());
    }
}
