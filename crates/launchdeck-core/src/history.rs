//! The run history (DESIGN §4.5, §13.2; docs/specs/history.md): one row per
//! attempt of every run in `state\launchdeck.db`, written by the `history`
//! thread (ADR-033), and what the scheduler needs from it at start to know
//! which times were missed while Launch Deck was off.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior, params};

use crate::mount::Known;
use crate::runs::{Ended, TriggerKind};
use crate::scheduler::ExitOnPanic;

pub const FILE_NAME: &str = "launchdeck.db";

/// The schema this build reads and writes (`PRAGMA user_version`).
pub const SCHEMA: u32 = 2;

/// Records that may wait for the disk before a sender has to.
pub const QUEUE: usize = 1024;

/// How long the output of a run that succeeded is kept (question 41).
const OUTPUT_KEPT: SignedDuration = SignedDuration::from_hours(7 * 24);

const PRUNE_EVERY: SignedDuration = SignedDuration::from_hours(24);

/// Longer than any one attempt runs: `failed_runs` looks no further back
/// than this before `since` for a start (a week; a script's own timeout
/// is minutes, a sync pass hours).
const LONGEST_ATTEMPT: SignedDuration = SignedDuration::from_hours(7 * 24);

/// What a run that never ended is recorded with (question 42).
pub const INTERRUPTED: &str = "Launch Deck stopped before this run ended";

/// Each step brings the schema one version on; step 0 makes version 1.
const STEPS: [&str; SCHEMA as usize] = [
    "
    CREATE TABLE runs (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        job_id TEXT NOT NULL,
        job_name TEXT NOT NULL,
        kind TEXT NOT NULL,
        trigger TEXT NOT NULL,
        attempt INTEGER NOT NULL,
        started_at INTEGER NOT NULL,
        ended_at INTEGER,
        outcome TEXT,
        summary TEXT,
        error TEXT,
        output TEXT
    );
    CREATE INDEX runs_started ON runs (started_at);
    CREATE INDEX runs_job ON runs (job_id, started_at);
    CREATE TABLE jobs_seen (
        job_id TEXT PRIMARY KEY,
        since INTEGER NOT NULL
    );
",
    "
    CREATE TABLE mounts (
        job_id TEXT PRIMARY KEY,
        volume TEXT NOT NULL,
        serial INTEGER NOT NULL,
        at INTEGER NOT NULL
    );
",
];

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error(
        "{path} was written by a newer Launch Deck (its version is {found}; this one reads up to {SCHEMA}). Use that Launch Deck, or move the file away to start a new history."
    )]
    Newer { path: String, found: u32 },
    #[error("{path}: {source}")]
    Db {
        path: String,
        source: rusqlite::Error,
    },
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}

/// One attempt, as the history names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub job_id: String,
    pub job_name: String,
    /// `mount`, `share` or `script`.
    pub kind: &'static str,
    pub trigger: TriggerKind,
    /// 1 for the first.
    pub attempt: u32,
}

/// How an attempt ended. No text here may hold a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub outcome: Ended,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub output: Option<String>,
}

/// What the `history` thread is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// An attempt began; `key` names it until its `Ended`.
    Started {
        key: u64,
        attempt: Attempt,
        at: Timestamp,
    },
    Ended {
        key: u64,
        at: Timestamp,
        end: End,
    },
    /// An attempt that never ran: skipped, blocked, or cancelled in the
    /// queue.
    Whole {
        attempt: Attempt,
        at: Timestamp,
        end: End,
    },
    /// A missed time of this job was let go (`catch_up = "skip"`): nothing
    /// before `at` counts as missed again.
    Settled {
        job_id: String,
        at: Timestamp,
    },
    /// How far a startup job got, for the startup journal. Not a row: the
    /// thread writes it to the journal file (docs/specs/startup.md §5).
    Startup {
        job_id: String,
        state: crate::startup::Step,
        at: Timestamp,
    },
    /// A mount job mounted `volume`, whose file system has this serial
    /// number (docs/specs/mounts.md §5.2).
    Mounted {
        job_id: String,
        known: Known,
        at: Timestamp,
    },
}

/// A row, as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub run_id: i64,
    pub job_id: String,
    pub job_name: String,
    pub kind: String,
    pub trigger: String,
    pub attempt: u32,
    pub started_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    /// `None` while it runs.
    pub outcome: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub output: Option<String>,
}

/// What opening the database found.
pub struct Opened {
    pub db: Db,
    /// The schema version found; 0 for a new file.
    pub was: u32,
}

/// What the agent starts with.
pub struct Begun {
    pub db: Db,
    /// The schema version found; 0 for a new file.
    pub was: u32,
    /// A damaged database was renamed to this.
    pub set_aside: Option<PathBuf>,
    /// Runs a crash or a kill cut off, now failures.
    pub interrupted: usize,
    /// The jobs of those runs, by id, each once.
    pub interrupted_jobs: Vec<String>,
    /// Since when each scheduled job's times count as missed.
    pub since: HashMap<String, Timestamp>,
    /// The volume each mount job mounted last.
    pub mounts: HashMap<String, Known>,
}

/// A batch that wasn't stored in full.
#[derive(Debug)]
pub struct Failed {
    pub error: HistoryError,
    /// Records that weren't written; 0 when only the retention pass failed.
    pub lost: usize,
}

/// What a retention pass removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub rows: usize,
    pub outputs: usize,
}

/// The database. Owned by one thread at a time.
pub struct Db {
    conn: Connection,
    path: PathBuf,
    /// Attempts that began in this session and haven't ended: key to row.
    running: HashMap<u64, i64>,
    /// Each job's latest attempt written in this session, which the next
    /// attempt of the same run joins.
    latest: HashMap<String, Latest>,
    pruned_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Latest {
    run_id: i64,
    trigger: TriggerKind,
    attempt: u32,
}

impl Db {
    /// What the agent does at start (specs/history.md §4.4, §5.3, §6.2):
    /// opens the database, ends the runs a crash cut off, and reads each of
    /// `jobs`' baselines. A database SQLite calls damaged, at any of these
    /// steps, is set aside and a new one started.
    pub fn begin(state_dir: &Path, jobs: &[&str], now: Timestamp) -> Result<Begun, HistoryError> {
        match Self::begin_once(state_dir, jobs, now) {
            // The connection that found the damage is closed by now.
            Err(HistoryError::Db { source, .. }) if damaged(&source) => {
                let aside = set_aside(&state_dir.join(FILE_NAME), now)?;
                let mut begun = Self::begin_once(state_dir, jobs, now)?;
                begun.set_aside = Some(aside);
                Ok(begun)
            }
            other => other,
        }
    }

    fn begin_once(state_dir: &Path, jobs: &[&str], now: Timestamp) -> Result<Begun, HistoryError> {
        let Opened { mut db, was } = Self::open(state_dir)?;
        let interrupted_jobs = db.unfinished_jobs()?;
        let interrupted = db.fail_interrupted()?;
        let since = db.baselines(jobs, now)?;
        let mounts = db.mounts()?;
        Ok(Begun {
            db,
            was,
            set_aside: None,
            interrupted,
            interrupted_jobs,
            since,
            mounts,
        })
    }

    /// Looks at `launchdeck.db` without changing it, for `--self-test`: its
    /// schema version, or `None` when there is no database yet.
    pub fn check(state_dir: &Path) -> Result<Option<u32>, HistoryError> {
        let path = state_dir.join(FILE_NAME);
        if !path.exists() {
            return Ok(None);
        }
        let fail = |source| HistoryError::Db {
            path: path.display().to_string(),
            source,
        };
        let conn =
            Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(fail)?;
        let found: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(fail)?;
        if found > SCHEMA {
            return Err(HistoryError::Newer {
                path: path.display().to_string(),
                found,
            });
        }
        // Reads the schema, which the version alone doesn't.
        conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(fail)?;
        Ok(Some(found))
    }

    /// Opens `launchdeck.db` in `state_dir`: makes it or upgrades it, and
    /// refuses a newer one (specs/history.md §5.3).
    pub fn open(state_dir: &Path) -> Result<Opened, HistoryError> {
        let path = state_dir.join(FILE_NAME);
        let fail = |source| HistoryError::Db {
            path: path.display().to_string(),
            source,
        };
        let newer = |found| HistoryError::Newer {
            path: path.display().to_string(),
            found,
        };
        let mut conn = Connection::open(&path).map_err(fail)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(fail)?;
        // The first statement that reads the file: a file that isn't a
        // database fails here.
        let was: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(fail)?;
        if was > SCHEMA {
            return Err(newer(was));
        }
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(fail)?;
        // `temp_store`: SQLite never writes a temporary file outside the
        // data folder.
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;")
            .map_err(fail)?;
        if was < SCHEMA {
            // The write lock first, and the version read again under it, so
            // two processes can't both upgrade.
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(fail)?;
            let from: u32 = tx
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .map_err(fail)?;
            if from > SCHEMA {
                return Err(newer(from));
            }
            for (step, sql) in STEPS.iter().enumerate().skip(from as usize) {
                tx.execute_batch(sql).map_err(fail)?;
                tx.pragma_update(None, "user_version", step as u32 + 1)
                    .map_err(fail)?;
            }
            tx.commit().map_err(fail)?;
        }
        Ok(Opened {
            db: Self {
                conn,
                path,
                running: HashMap::new(),
                latest: HashMap::new(),
                pruned_at: None,
            },
            was,
        })
    }

    /// Runs that a crash or a kill cut off become failures (question 42).
    /// For the agent at start only: any row without an outcome counts, so
    /// nothing else may be running on this database.
    pub fn fail_interrupted(&mut self) -> Result<usize, HistoryError> {
        let result = self.conn.execute(
            "UPDATE runs SET outcome = 'failure', error = ?1 WHERE outcome IS NULL",
            [INTERRUPTED],
        );
        result.map_err(|e| self.fail(e))
    }

    /// The jobs whose runs have no outcome, by id, each once, in the order
    /// they started: what was going when Launch Deck last stopped.
    pub fn unfinished_jobs(&self) -> Result<Vec<String>, HistoryError> {
        let read = || -> rusqlite::Result<Vec<String>> {
            let mut query = self.conn.prepare(
                "SELECT job_id FROM runs WHERE outcome IS NULL \
                 GROUP BY job_id ORDER BY MIN(started_at)",
            )?;
            query.query_map([], |r| r.get::<_, String>(0))?.collect()
        };
        read().map_err(|e| self.fail(e))
    }

    fn fail(&self, source: rusqlite::Error) -> HistoryError {
        HistoryError::Db {
            path: self.path.display().to_string(),
            source,
        }
    }

    /// For each of `jobs` (the enabled ones with a schedule), the time since
    /// which a planned time counts as missed: the later of its latest
    /// `schedule` row and the moment it was first seen or last settled. A
    /// job seen for the first time gets `now` (specs/history.md §6.2).
    pub fn baselines(
        &mut self,
        jobs: &[&str],
        now: Timestamp,
    ) -> Result<HashMap<String, Timestamp>, HistoryError> {
        let result = self.baselines_in_tx(jobs, now);
        result.map_err(|e| self.fail(e))
    }

    fn baselines_in_tx(
        &mut self,
        jobs: &[&str],
        now: Timestamp,
    ) -> rusqlite::Result<HashMap<String, Timestamp>> {
        let tx = self.conn.transaction()?;
        let mut out = HashMap::with_capacity(jobs.len());
        {
            // A job that left, or lost its schedule, starts afresh if it
            // comes back: what it "missed" while it was off isn't owed.
            let mut seen = tx.prepare("SELECT job_id FROM jobs_seen")?;
            let seen = seen
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            for id in seen.iter().filter(|id| !jobs.contains(&id.as_str())) {
                tx.execute("DELETE FROM jobs_seen WHERE job_id = ?1", [id])?;
            }
            let mut add =
                tx.prepare("INSERT OR IGNORE INTO jobs_seen (job_id, since) VALUES (?1, ?2)")?;
            let mut since = tx.prepare("SELECT since FROM jobs_seen WHERE job_id = ?1")?;
            let mut latest = tx.prepare(
                "SELECT MAX(started_at) FROM runs WHERE job_id = ?1 AND trigger = 'schedule'",
            )?;
            let mut keep = tx.prepare("UPDATE jobs_seen SET since = ?2 WHERE job_id = ?1")?;
            for id in jobs {
                add.execute(params![id, now.as_millisecond()])?;
                let since: i64 = since.query_row([id], |r| r.get(0))?;
                let latest: Option<i64> = latest.query_row([id], |r| r.get(0))?;
                let baseline = since.max(latest.unwrap_or(i64::MIN));
                if baseline > since {
                    // Kept here too: the row it came from is pruned one day,
                    // and its time must not count as missed again.
                    keep.execute(params![id, baseline])?;
                }
                out.insert((*id).to_string(), from_ms(baseline));
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// Writes `records` in one transaction, then prunes if a day has passed
    /// since the last time.
    pub fn store(&mut self, records: &[Record], keep_days: u32) -> Result<Pruned, Failed> {
        if let Err(e) = self.write(records) {
            // Their ends are lost with the batch. Forgotten here, the rows
            // stay without an outcome; kept, a later end could never come.
            for record in records {
                if let Record::Ended { key, .. } = record {
                    self.running.remove(key);
                }
            }
            return Err(Failed {
                error: self.fail(e),
                lost: records.len(),
            });
        }
        let Some(at) = records.iter().map(Record::at).max() else {
            return Ok(Pruned::default());
        };
        let due = self
            .pruned_at
            .is_none_or(|last| at.duration_since(last) >= PRUNE_EVERY);
        if !due {
            return Ok(Pruned::default());
        }
        self.prune(at, keep_days)
            .map_err(|error| Failed { error, lost: 0 })
    }

    fn write(&mut self, records: &[Record]) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        // Applied to `running` and `latest` only once the transaction is in.
        let mut began = Vec::new();
        let mut ended = Vec::new();
        let mut latest: Vec<(&str, Latest)> = Vec::new();
        for record in records {
            match record {
                Record::Started { attempt, at, .. } | Record::Whole { attempt, at, .. } => {
                    let before = latest
                        .iter()
                        .rev()
                        .find(|(job, _)| *job == attempt.job_id)
                        .map(|(_, l)| *l)
                        .or_else(|| self.latest.get(&attempt.job_id).copied());
                    // A retry joins its run only if the attempt before it is
                    // the last thing written for the job.
                    let run_id = before
                        .filter(|l| {
                            l.trigger == attempt.trigger && l.attempt + 1 == attempt.attempt
                        })
                        .map(|l| l.run_id);
                    let end = match record {
                        Record::Whole { end, .. } => Some(end),
                        _ => None,
                    };
                    let (row, run_id) = insert(&tx, attempt, *at, end, run_id)?;
                    latest.push((
                        &attempt.job_id,
                        Latest {
                            run_id,
                            trigger: attempt.trigger,
                            attempt: attempt.attempt,
                        },
                    ));
                    if let Record::Started { key, .. } = record {
                        began.push((*key, row));
                    }
                }
                Record::Ended { key, at, end } => {
                    let row = began
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, row)| *row)
                        .or_else(|| self.running.get(key).copied());
                    // No row: its start was lost with a failed write.
                    if let Some(row) = row {
                        tx.prepare_cached(
                            "UPDATE runs SET ended_at = ?2, outcome = ?3, summary = ?4,
                             error = ?5, output = ?6 WHERE id = ?1",
                        )?
                        .execute(params![
                            row,
                            at.as_millisecond(),
                            end.outcome.name(),
                            end.summary,
                            end.error,
                            end.output
                        ])?;
                    }
                    ended.push(*key);
                }
                Record::Settled { job_id, at } => {
                    tx.prepare_cached("UPDATE jobs_seen SET since = ?2 WHERE job_id = ?1")?
                        .execute(params![job_id, at.as_millisecond()])?;
                }
                // The journal's, not the database's.
                Record::Startup { .. } => {}
                Record::Mounted { job_id, known, at } => {
                    tx.prepare_cached(
                        "INSERT INTO mounts (job_id, volume, serial, at) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT (job_id) DO UPDATE SET volume = excluded.volume,
                         serial = excluded.serial, at = excluded.at",
                    )?
                    .execute(params![
                        job_id,
                        known.volume,
                        known.serial,
                        at.as_millisecond()
                    ])?;
                }
            }
        }
        tx.commit()?;
        self.running.extend(began);
        for key in ended {
            self.running.remove(&key);
        }
        for (job, l) in latest {
            self.latest.insert(job.to_string(), l);
        }
        Ok(())
    }

    /// Deletes rows older than `keep_days`, and empties the output of runs
    /// that didn't fail once it is a week old (specs/history.md §4.3, §4.5).
    pub fn prune(&mut self, now: Timestamp, keep_days: u32) -> Result<Pruned, HistoryError> {
        let result = self.prune_in_tx(now, keep_days);
        let pruned = result.map_err(|e| self.fail(e))?;
        self.pruned_at = Some(now);
        Ok(pruned)
    }

    fn prune_in_tx(&mut self, now: Timestamp, keep_days: u32) -> rusqlite::Result<Pruned> {
        let before = |age: SignedDuration| {
            now.checked_sub(age)
                .map_or(i64::MIN, |then| then.as_millisecond())
        };
        let tx = self.conn.transaction()?;
        let rows = tx.execute(
            "DELETE FROM runs WHERE started_at < ?1 AND outcome IS NOT NULL",
            [before(SignedDuration::from_hours(
                i64::from(keep_days) * 24,
            ))],
        )?;
        let outputs = tx.execute(
            "UPDATE runs SET output = NULL WHERE output IS NOT NULL AND started_at < ?1
             AND outcome NOT IN ('failure', 'warning', 'stopped')",
            [before(OUTPUT_KEPT)],
        )?;
        tx.commit()?;
        Ok(Pruned { rows, outputs })
    }

    /// The volume each mount job mounted last.
    pub fn mounts(&self) -> Result<HashMap<String, Known>, HistoryError> {
        let read = || -> rusqlite::Result<HashMap<String, Known>> {
            let mut all = self
                .conn
                .prepare("SELECT job_id, volume, serial FROM mounts")?;
            all.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    Known {
                        volume: r.get(1)?,
                        serial: r.get(2)?,
                    },
                ))
            })?
            .collect()
        };
        read().map_err(|e| self.fail(e))
    }

    /// The runs whose last attempt failed for good (`failure` or `stopped`)
    /// and ended at or after `since`, oldest first
    /// (docs/specs/notifications.md §4.1). Names are as stored.
    pub fn failed_runs(
        &self,
        since: Timestamp,
    ) -> Result<Vec<crate::notify::FailedRun>, HistoryError> {
        let read = || -> rusqlite::Result<Vec<crate::notify::FailedRun>> {
            let mut last = self.conn.prepare(
                // A run a crash cut off has no end time: its start counts.
                // An attempt ends after it starts, so `started_at` narrows the
                // rows through its index before the last-attempt check, a
                // subquery, runs for the few that are left.
                "SELECT job_id, job_name, kind, COALESCE(ended_at, started_at) AS t, attempt
                 FROM runs r
                 WHERE started_at >= ?2 AND outcome IN ('failure', 'stopped') AND t >= ?1
                 AND id = (SELECT MAX(id) FROM runs WHERE run_id = r.run_id)
                 ORDER BY t, id",
            )?;
            last.query_map(
                [
                    since.as_millisecond(),
                    (since - LONGEST_ATTEMPT).as_millisecond(),
                ],
                |r| {
                    Ok(crate::notify::FailedRun {
                        job_id: r.get(0)?,
                        job_name: r.get(1)?,
                        kind: r.get(2)?,
                        ended_at: from_ms(r.get(3)?),
                        attempts: r.get(4)?,
                    })
                },
            )?
            .collect()
        };
        read().map_err(|e| self.fail(e))
    }

    /// Every row, oldest first.
    pub fn rows(&self) -> Result<Vec<Row>, HistoryError> {
        let read = || -> rusqlite::Result<Vec<Row>> {
            let mut all = self.conn.prepare(
                "SELECT id, run_id, job_id, job_name, kind, trigger, attempt, started_at,
                 ended_at, outcome, summary, error, output FROM runs ORDER BY id",
            )?;
            all.query_map([], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    run_id: r.get(1)?,
                    job_id: r.get(2)?,
                    job_name: r.get(3)?,
                    kind: r.get(4)?,
                    trigger: r.get(5)?,
                    attempt: r.get(6)?,
                    started_at: from_ms(r.get(7)?),
                    ended_at: r.get::<_, Option<i64>>(8)?.map(from_ms),
                    outcome: r.get(9)?,
                    summary: r.get(10)?,
                    error: r.get(11)?,
                    output: r.get(12)?,
                })
            })?
            .collect()
        };
        read().map_err(|e| self.fail(e))
    }
}

impl Record {
    fn at(&self) -> Timestamp {
        match self {
            Self::Started { at, .. }
            | Self::Ended { at, .. }
            | Self::Whole { at, .. }
            | Self::Settled { at, .. }
            | Self::Startup { at, .. }
            | Self::Mounted { at, .. } => *at,
        }
    }
}

/// Inserts an attempt's row and returns its id and its run's. Without a
/// `run_id` to join, the attempt starts a run of its own.
fn insert(
    tx: &rusqlite::Transaction<'_>,
    attempt: &Attempt,
    at: Timestamp,
    end: Option<&End>,
    run_id: Option<i64>,
) -> rusqlite::Result<(i64, i64)> {
    tx.prepare_cached(
        "INSERT INTO runs (run_id, job_id, job_name, kind, trigger, attempt, started_at,
         ended_at, outcome, summary, error, output)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?
    .execute(params![
        run_id.unwrap_or(0),
        attempt.job_id,
        attempt.job_name,
        attempt.kind,
        attempt.trigger.name(),
        attempt.attempt,
        at.as_millisecond(),
        end.map(|_| at.as_millisecond()),
        end.map(|e| e.outcome.name()),
        end.and_then(|e| e.summary.as_deref()),
        end.and_then(|e| e.error.as_deref()),
        end.and_then(|e| e.output.as_deref()),
    ])?;
    let id = tx.last_insert_rowid();
    if run_id.is_none() {
        tx.prepare_cached("UPDATE runs SET run_id = id WHERE id = ?1")?
            .execute([id])?;
    }
    Ok((id, run_id.unwrap_or(id)))
}

fn from_ms(ms: i64) -> Timestamp {
    Timestamp::from_millisecond(ms).unwrap_or(if ms < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

/// SQLite says the file isn't a database, or is one that is broken.
fn damaged(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

/// Renames the database and its WAL files so a new one can start. Nothing is
/// deleted or replaced. The stamp is UTC.
fn set_aside(path: &Path, now: Timestamp) -> Result<PathBuf, HistoryError> {
    let stamp = now
        .to_zoned_datetime(TimeZone::UTC)
        .strftime("%Y%m%d-%H%M%S")
        .to_string();
    let named = |suffix: &str| {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    };
    // A name nothing has yet: a rename would replace what is there.
    let mut tag = format!(".damaged-{stamp}");
    let mut n = 1;
    while named(&tag).exists() {
        n += 1;
        tag = format!(".damaged-{stamp}-{n}");
    }
    // The database itself last: if a rename fails, it is still where it
    // was, never a new database beside another one's WAL.
    for suffix in ["-wal", "-shm", ""] {
        let from = named(suffix);
        if suffix.is_empty() || from.exists() {
            std::fs::rename(&from, named(&format!("{tag}{suffix}"))).map_err(|source| {
                HistoryError::Io {
                    path: from.display().to_string(),
                    source,
                }
            })?;
        }
    }
    Ok(named(&tag))
}

/// Hands records to the `history` thread. Cheap to clone.
#[derive(Clone)]
pub struct Recorder {
    tx: Sender<Record>,
}

impl Recorder {
    /// Waits if the thread is [`QUEUE`] records behind: a record is never
    /// dropped. After the thread has stopped, this does nothing.
    pub fn record(&self, record: Record) {
        let _ = self.tx.send(record);
    }
}

/// The `history` thread. Dropping it writes what is waiting and stops it,
/// once every [`Recorder`] is gone.
pub struct History {
    tx: Option<Sender<Record>>,
    thread: Option<JoinHandle<()>>,
}

impl History {
    /// Prunes once, as of `now`, then writes what it is given. `on_error`
    /// runs on the thread, with the number of records a failed write lost.
    pub fn start(
        db: Db,
        keep_days: u32,
        now: Timestamp,
        on_error: impl FnMut(HistoryError, usize) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_journal(db, keep_days, now, on_error, None, |_| {})
    }

    /// As [`History::start`]; the thread also keeps the startup journal,
    /// from the [`Record::Startup`] records. `on_journal_error` runs on the
    /// thread when the journal couldn't be written.
    pub fn start_with_journal(
        mut db: Db,
        keep_days: u32,
        now: Timestamp,
        mut on_error: impl FnMut(HistoryError, usize) + Send + 'static,
        mut journal: Option<crate::startup::JournalFile>,
        mut on_journal_error: impl FnMut(crate::startup::JournalError) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx): (Sender<Record>, Receiver<Record>) = crossbeam_channel::bounded(QUEUE);
        let thread = std::thread::Builder::new()
            .name("history".into())
            .spawn(move || {
                let _exit_if_panicking = ExitOnPanic;
                if let Err(e) = db.prune(now, keep_days) {
                    on_error(e, 0);
                }
                let mut batch = Vec::new();
                // Blocks until there is a record; ends when every sender is
                // gone.
                while let Ok(first) = rx.recv() {
                    batch.push(first);
                    batch.extend(rx.try_iter());
                    if let Err(failed) = db.store(&batch, keep_days) {
                        on_error(failed.error, failed.lost);
                    }
                    if let Some(journal) = &mut journal {
                        for record in &batch {
                            if let Record::Startup { job_id, state, .. } = record
                                && let Err(e) = journal.set(job_id, *state)
                            {
                                on_journal_error(e);
                            }
                        }
                    }
                    batch.clear();
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
        })
    }

    pub fn recorder(&self) -> Recorder {
        Recorder {
            tx: self.tx.clone().expect("the sender lives until drop"),
        }
    }
}

impl Drop for History {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).expect("in range")
    }

    fn attempt(job: &str, trigger: TriggerKind, n: u32) -> Attempt {
        Attempt {
            job_id: job.into(),
            job_name: format!("Job {job}"),
            kind: "script",
            trigger,
            attempt: n,
        }
    }

    fn end(outcome: Ended) -> End {
        End {
            outcome,
            summary: None,
            error: None,
            output: None,
        }
    }

    fn open(dir: &Path, _now: Timestamp) -> Opened {
        Db::open(dir).expect("opens")
    }

    #[test]
    fn an_empty_folder_gets_a_database_at_the_current_version() {
        let dir = tempfile::tempdir().expect("temp dir");
        let opened = open(dir.path(), at(0));
        assert_eq!(opened.was, 0);
        assert!(dir.path().join(FILE_NAME).is_file());
        drop(opened);
        let again = open(dir.path(), at(1));
        assert_eq!(again.was, SCHEMA);
        assert!(again.db.rows().expect("reads").is_empty());
    }

    #[test]
    fn a_version_1_database_is_upgraded_and_keeps_its_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        {
            let conn = Connection::open(dir.path().join(FILE_NAME)).expect("opens");
            conn.execute_batch(STEPS[0]).expect("version 1");
            conn.execute_batch(
                "INSERT INTO runs (run_id, job_id, job_name, kind, trigger, attempt, started_at)
                 VALUES (1, 'j-1', 'Job j-1', 'script', 'manual', 1, 1000);
                 PRAGMA user_version = 1;",
            )
            .expect("a row");
        }
        let opened = open(dir.path(), at(0));
        assert_eq!(opened.was, 1);
        assert_eq!(opened.db.rows().expect("reads").len(), 1);
        assert!(opened.db.mounts().expect("reads").is_empty());
        drop(opened);
        assert_eq!(open(dir.path(), at(1)).was, SCHEMA);
    }

    #[test]
    fn a_mount_is_remembered_per_job_and_replaced_by_the_next() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mounted = |job: &str, volume: &str, serial| Record::Mounted {
            job_id: job.into(),
            known: Known {
                volume: volume.into(),
                serial,
            },
            at: at(10),
        };
        {
            let mut db = open(dir.path(), at(0)).db;
            db.store(
                &[
                    mounted("m-work", r"D:\vaults\work.hc", 7),
                    mounted("m-home", r"D:\vaults\home.hc", u32::MAX),
                    mounted("m-work", r"D:\vaults\work2.hc", 8),
                ],
                90,
            )
            .expect("writes");
        }
        let begun = Db::begin(dir.path(), &[], at(20)).expect("begins");
        assert_eq!(begun.mounts.len(), 2);
        assert_eq!(
            begun.mounts["m-work"],
            Known {
                volume: r"D:\vaults\work2.hc".into(),
                serial: 8
            }
        );
        assert_eq!(begun.mounts["m-home"].serial, u32::MAX);
    }

    #[test]
    fn a_run_round_trips_start_end_and_output() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        db.store(
            &[Record::Started {
                key: 7,
                attempt: attempt("j-1", TriggerKind::Schedule, 1),
                at: at(10),
            }],
            90,
        )
        .expect("writes");
        let rows = db.rows().expect("reads");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, None);
        assert_eq!(rows[0].ended_at, None);
        assert_eq!(rows[0].started_at, at(10));
        db.store(
            &[Record::Ended {
                key: 7,
                at: at(12),
                end: End {
                    outcome: Ended::Success,
                    summary: Some("exit code 0".into()),
                    error: None,
                    output: Some("hello\n".into()),
                },
            }],
            90,
        )
        .expect("writes");
        let rows = db.rows().expect("reads");
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.run_id, row.id);
        assert_eq!(
            (
                row.job_id.as_str(),
                row.job_name.as_str(),
                row.kind.as_str()
            ),
            ("j-1", "Job j-1", "script")
        );
        assert_eq!((row.trigger.as_str(), row.attempt), ("schedule", 1));
        assert_eq!(row.ended_at, Some(at(12)));
        assert_eq!(row.outcome.as_deref(), Some("success"));
        assert_eq!(row.summary.as_deref(), Some("exit code 0"));
        assert_eq!(row.output.as_deref(), Some("hello\n"));
    }

    #[test]
    fn a_start_and_its_end_in_one_batch_are_one_row() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        db.store(
            &[
                Record::Started {
                    key: 1,
                    attempt: attempt("j-1", TriggerKind::Manual, 1),
                    at: at(1),
                },
                Record::Ended {
                    key: 1,
                    at: at(2),
                    end: end(Ended::Cancelled),
                },
            ],
            90,
        )
        .expect("writes");
        let rows = db.rows().expect("reads");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome.as_deref(), Some("cancelled"));
    }

    #[test]
    fn retries_share_the_run_of_the_first_attempt() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let failed = End {
            error: Some("exit code 3".into()),
            ..end(Ended::Failure)
        };
        let mut records = Vec::new();
        for n in 1..=3u32 {
            records.push(Record::Started {
                key: u64::from(n),
                attempt: attempt("j-1", TriggerKind::Schedule, n),
                at: at(i64::from(n) * 60),
            });
            records.push(Record::Ended {
                key: u64::from(n),
                at: at(i64::from(n) * 60 + 1),
                end: failed.clone(),
            });
        }
        // Another job's run in between, and a later run of the same job.
        records.insert(
            2,
            Record::Whole {
                attempt: attempt("j-2", TriggerKind::Schedule, 1),
                at: at(61),
                end: end(Ended::Skipped),
            },
        );
        records.push(Record::Whole {
            attempt: attempt("j-1", TriggerKind::Schedule, 1),
            at: at(600),
            end: end(Ended::Blocked),
        });
        db.store(&records, 90).expect("writes");
        let rows = db.rows().expect("reads");
        let of_j1: Vec<_> = rows.iter().filter(|r| r.job_id == "j-1").collect();
        assert_eq!(of_j1.len(), 4);
        let first = of_j1[0].id;
        assert_eq!(
            of_j1.iter().map(|r| r.run_id).collect::<Vec<_>>(),
            [first, first, first, of_j1[3].id]
        );
        let skipped = rows.iter().find(|r| r.job_id == "j-2").expect("there");
        assert_eq!(skipped.outcome.as_deref(), Some("skipped"));
        assert_eq!(skipped.ended_at, Some(skipped.started_at));
    }

    #[test]
    fn the_start_names_the_jobs_a_crash_cut_off_once_each() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let started = |key, job: &str, attempt_no, t| Record::Started {
            key,
            attempt: attempt(job, TriggerKind::Schedule, attempt_no),
            at: at(t),
        };
        db.store(
            &[
                started(1, "j-late", 1, 9),
                started(2, "j-early", 1, 5),
                started(3, "j-late", 2, 12),
            ],
            90,
        )
        .expect("writes");
        drop(db);
        let begun = Db::begin(dir.path(), &[], at(100)).expect("begins");
        assert_eq!(begun.interrupted_jobs, ["j-early", "j-late"]);
        assert_eq!(begun.interrupted, 3);
        // Named before they were settled; a second start finds none.
        drop(begun);
        assert!(
            Db::begin(dir.path(), &[], at(200))
                .expect("begins")
                .interrupted_jobs
                .is_empty()
        );
    }

    #[test]
    fn the_failed_runs_are_those_whose_last_attempt_failed_since_a_time() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let run = |key: u64, job: &str, n: u32, start: i64, outcome: Ended| {
            [
                Record::Started {
                    key,
                    attempt: attempt(job, TriggerKind::Schedule, n),
                    at: at(start),
                },
                Record::Ended {
                    key,
                    at: at(start + 1),
                    end: end(outcome),
                },
            ]
        };
        let mut records = Vec::new();
        // Failed three times: one failed run of three attempts.
        records.extend(run(1, "retried", 1, 10, Ended::Failure));
        records.extend(run(2, "retried", 2, 20, Ended::Failure));
        records.extend(run(3, "retried", 3, 30, Ended::Failure));
        // Failed, then succeeded on a retry: recovered.
        records.extend(run(4, "recovered", 1, 10, Ended::Failure));
        records.extend(run(5, "recovered", 2, 20, Ended::Success));
        // Stopped by a guard.
        records.extend(run(6, "guarded", 1, 40, Ended::Stopped));
        // Before `since`.
        records.extend(run(7, "early", 1, 1, Ended::Failure));
        records.extend(run(8, "fine", 1, 50, Ended::Success));
        records.push(Record::Started {
            key: 9,
            attempt: attempt("cut", TriggerKind::Schedule, 1),
            at: at(60),
        });
        db.store(&records, 90).expect("writes");
        drop(db);
        let mut db = open(dir.path(), at(100)).db;
        db.fail_interrupted().expect("writes");
        let failed = db.failed_runs(at(5)).expect("reads");
        let seen: Vec<(&str, u32, Timestamp)> = failed
            .iter()
            .map(|f| (f.job_id.as_str(), f.attempts, f.ended_at))
            .collect();
        assert_eq!(
            seen,
            [
                ("retried", 3, at(31)),
                ("guarded", 1, at(41)),
                ("cut", 1, at(60))
            ]
        );
        assert_eq!(failed[0].job_name, "Job retried");
        assert_eq!(failed[0].kind, "script");
    }

    #[test]
    fn a_run_cut_off_becomes_a_failure_at_the_next_open() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        db.store(
            &[Record::Started {
                key: 1,
                attempt: attempt("j-1", TriggerKind::Schedule, 1),
                at: at(5),
            }],
            90,
        )
        .expect("writes");
        // The agent dies here.
        drop(db);
        let mut db = open(dir.path(), at(100)).db;
        // Opening alone changes nothing: `--self-test` opens it too.
        assert_eq!(db.rows().expect("reads")[0].outcome, None);
        assert_eq!(db.fail_interrupted().expect("writes"), 1);
        let rows = db.rows().expect("reads");
        assert_eq!(rows[0].outcome.as_deref(), Some("failure"));
        assert_eq!(rows[0].error.as_deref(), Some(INTERRUPTED));
        assert_eq!(rows[0].ended_at, None);
    }

    #[test]
    fn a_newer_database_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        drop(open(dir.path(), at(0)));
        let path = dir.path().join(FILE_NAME);
        {
            let conn = Connection::open(&path).expect("opens");
            conn.pragma_update(None, "user_version", SCHEMA + 1)
                .expect("sets");
        }
        let before = std::fs::read(&path).expect("reads");
        let Err(err) = Db::open(dir.path()) else {
            panic!("a newer database was opened");
        };
        assert!(matches!(
            Db::check(dir.path()),
            Err(HistoryError::Newer { .. })
        ));
        assert!(matches!(err, HistoryError::Newer { found, .. } if found == SCHEMA + 1));
        assert!(err.to_string().contains("newer Launch Deck"), "{err}");
        assert_eq!(std::fs::read(&path).expect("reads"), before);
    }

    #[test]
    fn a_damaged_database_is_set_aside_and_a_new_one_started() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        let junk = b"this is not a database, it is a text file of some length\n".repeat(40);
        std::fs::write(&path, &junk).expect("writes");
        // Looking doesn't touch it.
        assert!(Db::check(dir.path()).is_err());
        assert_eq!(std::fs::read(&path).expect("reads"), junk);
        let begun = Db::begin(dir.path(), &["j-1"], at(0)).expect("begins");
        let aside = begun.set_aside.clone().expect("set aside");
        assert_eq!(aside.parent(), Some(dir.path()));
        let name = aside.file_name().expect("a name").to_string_lossy();
        assert!(name.starts_with("launchdeck.db.damaged-2027"), "{name}");
        assert_eq!(std::fs::read(&aside).expect("kept"), junk);
        assert_eq!(begun.was, 0);
        assert_eq!(begun.since["j-1"], at(0));
        assert!(begun.db.rows().expect("reads").is_empty());
        drop(begun);

        // A second one in the same second replaces nothing.
        std::fs::write(&path, &junk).expect("writes");
        let again = Db::begin(dir.path(), &[], at(0)).expect("begins");
        let second = again.set_aside.clone().expect("set aside");
        assert_ne!(second, aside);
        assert_eq!(std::fs::read(&aside).expect("kept"), junk);
        assert_eq!(std::fs::read(&second).expect("kept"), junk);
    }

    #[test]
    fn damage_past_the_first_page_is_found_and_set_aside_too() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        {
            let mut db = open(dir.path(), at(0)).db;
            let rows: Vec<Record> = (0..400)
                .map(|n| Record::Whole {
                    attempt: attempt("j-1", TriggerKind::Schedule, 1),
                    at: at(n),
                    end: End {
                        output: Some("some output to fill the pages ".repeat(20)),
                        ..end(Ended::Success)
                    },
                })
                .collect();
            db.store(&rows, 90).expect("writes");
            // Everything into the main file, and no WAL left behind.
            db.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .expect("checkpoints");
        }
        let mut bytes = std::fs::read(&path).expect("reads");
        assert!(bytes.len() > 16 * 4096, "{}", bytes.len());
        // The header and the schema stay; the tables' pages are torn.
        for byte in &mut bytes[4096..] {
            *byte = 0xA5;
        }
        std::fs::write(&path, &bytes).expect("writes");
        let begun = Db::begin(dir.path(), &["j-1"], at(1000)).expect("begins");
        let aside = begun.set_aside.clone().expect("set aside");
        assert_eq!(std::fs::read(&aside).expect("kept"), bytes);
        assert!(begun.db.rows().expect("reads").is_empty());
    }

    #[test]
    fn a_time_that_ran_isnt_missed_again_once_its_row_is_pruned() {
        let dir = tempfile::tempdir().expect("temp dir");
        let day = 86_400;
        let mut db = open(dir.path(), at(0)).db;
        db.baselines(&["yearly"], at(0)).expect("reads");
        db.write(&[Record::Whole {
            attempt: attempt("yearly", TriggerKind::Schedule, 1),
            at: at(10 * day),
            end: end(Ended::Success),
        }])
        .expect("writes");
        // A restart, which notes the run.
        assert_eq!(
            db.baselines(&["yearly"], at(11 * day)).expect("reads")["yearly"],
            at(10 * day)
        );
        assert_eq!(db.prune(at(200 * day), 90).expect("prunes").rows, 1);
        assert_eq!(
            db.baselines(&["yearly"], at(201 * day)).expect("reads")["yearly"],
            at(10 * day)
        );
    }

    #[test]
    fn a_retry_whose_earlier_attempt_was_lost_starts_its_own_run() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let whole = |trigger, n, seconds| Record::Whole {
            attempt: attempt("j-1", trigger, n),
            at: at(seconds),
            end: end(Ended::Failure),
        };
        db.store(
            &[
                whole(TriggerKind::Schedule, 1, 0),
                whole(TriggerKind::Schedule, 2, 10),
                // A new run; its second attempt never reached the database.
                whole(TriggerKind::Schedule, 1, 60),
                whole(TriggerKind::Schedule, 3, 80),
                // Another trigger's second attempt isn't this run's either.
                whole(TriggerKind::After, 4, 90),
            ],
            90,
        )
        .expect("writes");
        let rows = db.rows().expect("reads");
        let run_ids: Vec<i64> = rows.iter().map(|r| r.run_id).collect();
        assert_eq!(
            run_ids,
            [rows[0].id, rows[0].id, rows[2].id, rows[3].id, rows[4].id]
        );
    }

    #[test]
    fn looking_changes_nothing_and_finds_no_database_or_its_version() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(Db::check(dir.path()).expect("looks"), None);
        assert!(!dir.path().join(FILE_NAME).exists());
        drop(open(dir.path(), at(0)));
        assert_eq!(Db::check(dir.path()).expect("looks"), Some(SCHEMA));
    }

    #[test]
    fn old_rows_go_and_old_output_of_good_runs_is_emptied() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let day = 86_400;
        let with_output = |outcome| End {
            output: Some("text".into()),
            ..end(outcome)
        };
        let whole = |job: &str, days_ago: i64, outcome| Record::Whole {
            attempt: attempt(job, TriggerKind::Schedule, 1),
            at: at((100 - days_ago) * day),
            end: with_output(outcome),
        };
        db.write(&[
            whole("too-old", 91, Ended::Failure),
            whole("old-failure", 30, Ended::Failure),
            whole("old-warning", 30, Ended::Warning),
            whole("old-stopped", 30, Ended::Stopped),
            whole("old-success", 8, Ended::Success),
            whole("old-skipped", 8, Ended::Skipped),
            whole("new-success", 6, Ended::Success),
            Record::Started {
                key: 1,
                attempt: attempt("ancient-but-running", TriggerKind::Schedule, 1),
                at: at(-200 * day),
            },
        ])
        .expect("writes");
        let pruned = db.prune(at(100 * day), 90).expect("prunes");
        assert_eq!(
            pruned,
            Pruned {
                rows: 1,
                outputs: 2
            }
        );
        let rows = db.rows().expect("reads");
        let output = |job: &str| {
            rows.iter()
                .find(|r| r.job_id == job)
                .unwrap_or_else(|| panic!("{job} is gone"))
                .output
                .clone()
        };
        assert!(rows.iter().all(|r| r.job_id != "too-old"));
        for kept in ["old-failure", "old-warning", "old-stopped", "new-success"] {
            assert_eq!(output(kept).as_deref(), Some("text"), "{kept}");
        }
        for emptied in ["old-success", "old-skipped"] {
            assert_eq!(output(emptied), None, "{emptied}");
        }
        // Still running: never deleted under it.
        assert_eq!(output("ancient-but-running"), None);
    }

    #[test]
    fn retention_runs_with_a_record_once_a_day() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        let day = 86_400;
        let old = |job: &str| Record::Whole {
            attempt: attempt(job, TriggerKind::Schedule, 1),
            at: at(-100 * day),
            end: end(Ended::Success),
        };
        let now = |seconds| Record::Whole {
            attempt: attempt("now", TriggerKind::Schedule, 1),
            at: at(seconds),
            end: end(Ended::Success),
        };
        // The first record of a session prunes.
        assert_eq!(db.store(&[old("a"), now(0)], 90).expect("writes").rows, 1);
        // Within the day: not again.
        assert_eq!(
            db.store(&[old("b"), now(3600)], 90).expect("writes").rows,
            0
        );
        assert_eq!(db.store(&[now(day)], 90).expect("writes").rows, 1);
    }

    #[test]
    fn a_baseline_is_the_later_of_first_seen_and_the_latest_scheduled_run() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        // First seen: nothing was missed.
        let first = db.baselines(&["j-1", "j-2"], at(100)).expect("reads");
        assert_eq!(first["j-1"], at(100));
        assert_eq!(first["j-2"], at(100));
        db.write(&[
            Record::Whole {
                attempt: attempt("j-1", TriggerKind::Schedule, 1),
                at: at(500),
                end: end(Ended::Skipped),
            },
            // A manual run doesn't move it.
            Record::Whole {
                attempt: attempt("j-2", TriggerKind::Manual, 1),
                at: at(700),
                end: end(Ended::Success),
            },
        ])
        .expect("writes");
        let later = db.baselines(&["j-1", "j-2"], at(1000)).expect("reads");
        assert_eq!(later["j-1"], at(500));
        assert_eq!(later["j-2"], at(100));
    }

    #[test]
    fn a_settled_time_and_a_job_that_came_back_miss_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut db = open(dir.path(), at(0)).db;
        db.baselines(&["j-1", "j-2"], at(100)).expect("reads");
        db.write(&[Record::Settled {
            job_id: "j-1".into(),
            at: at(400),
        }])
        .expect("writes");
        // j-2 is disabled for a while.
        let without = db.baselines(&["j-1"], at(500)).expect("reads");
        assert_eq!(without["j-1"], at(400));
        assert!(!without.contains_key("j-2"));
        let back = db.baselines(&["j-1", "j-2"], at(900)).expect("reads");
        assert_eq!(back["j-2"], at(900));
    }

    #[test]
    fn the_thread_writes_what_it_was_given_before_it_stops() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = open(dir.path(), at(0)).db;
        let history =
            History::start(db, 90, at(0), |e, lost| panic!("{lost} lost: {e}")).expect("starts");
        let recorder = history.recorder();
        for n in 0..50u64 {
            recorder.record(Record::Started {
                key: n,
                attempt: attempt("j-1", TriggerKind::Manual, 1),
                at: at(n as i64),
            });
            recorder.record(Record::Ended {
                key: n,
                at: at(n as i64),
                end: end(Ended::Success),
            });
        }
        drop(recorder);
        drop(history);
        let rows = open(dir.path(), at(1000)).db.rows().expect("reads");
        assert_eq!(rows.len(), 50);
        assert!(rows.iter().all(|r| r.outcome.as_deref() == Some("success")));
    }

    #[test]
    fn the_thread_keeps_the_startup_journal_beside_the_rows() {
        use crate::startup::{self, JournalFile, Step};
        let dir = tempfile::tempdir().expect("temp dir");
        let db = open(dir.path(), at(0)).db;
        let path = dir.path().join(startup::FILE);
        let plan = startup::plan(None, "s1", &["j-mount", "j-script"]);
        let journal = JournalFile::begin(path.clone(), plan.journal).expect("writes");
        let history = History::start_with_journal(
            db,
            90,
            at(0),
            |e, lost| panic!("{lost} lost: {e}"),
            Some(journal),
            |e| panic!("{e}"),
        )
        .expect("starts");
        let recorder = history.recorder();
        let step = |job: &str, state| Record::Startup {
            job_id: job.into(),
            state,
            at: at(1),
        };
        recorder.record(step("j-mount", Step::Running));
        recorder.record(step("j-mount", Step::Done));
        recorder.record(step("j-script", Step::Running));
        drop(recorder);
        drop(history);
        // As a crash would leave it: the mount done, the script under way.
        let left = startup::read(&path).expect("reads").expect("a journal");
        let states: Vec<_> = left.jobs.iter().map(|j| (j.id.as_str(), j.state)).collect();
        assert_eq!(
            states,
            [("j-mount", Step::Done), ("j-script", Step::Running)]
        );
        // The next start in the same logon goes on from there.
        let next = startup::plan(Some(&left), "s1", &["j-mount", "j-script"]);
        assert!(next.resumed);
        assert_eq!(next.run, ["j-script"]);
        assert_eq!(next.done, ["j-mount"]);
        // And no row was made of a journal record.
        assert!(
            open(dir.path(), at(10))
                .db
                .rows()
                .expect("reads")
                .is_empty()
        );
    }
}
