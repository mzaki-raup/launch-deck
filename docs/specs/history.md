# Spec — Run History

**Status:** accepted (owner, 2026-12-18: questions 40–46) · **Last updated:** 2026-12-18 · **Source:** docs/DESIGN.md §4.5, §13.2 · **ADR:** ADR-007, ADR-029, ADR-033
**Owner crates:** `launchdeck-core` (`history.rs`), wired in `apps/launchdeck` · **Milestone:** M1 (FEAT-0025)

## 1. Purpose

The run history is the record of what Launch Deck did: one row per attempt
of every run, kept in `state\launchdeck.db`. The History page and the daily
digest (later items) read it; logs stay what they are, a tool for diagnosis.
It also tells the scheduler, at start, which scheduled times were missed
while Launch Deck wasn't running.

Not here: the History page (M3), the digest (its own item), the sync state
tables (M2), and a script's output in the `macro` log (FEAT-0028).

## 2. User stories

- As a home-lab user, I want to see that last night's backup ran, how it
  ended and what it printed, a month later.
- As a portable-toolkit user, I want a job that was due while the PC was off
  to run once when I start Launch Deck.

## 3. Surfaces

- `state\launchdeck.db` and SQLite's `-wal` and `-shm` files beside it.
- `config.toml`: `[history]` (§5.1).
- The `activity` and `error` logs: the database being made, upgraded, set
  aside or refused; records that couldn't be written.
- No tray item and no settings page yet.

## 4. What is recorded

### 4.1 Rows

One row per **attempt** of a run. Attempts of one run share a `run_id`.

| What happened | Row |
|---|---|
| An attempt started | Written at once, with no end and no outcome: it is running |
| It ended | The same row gets its end, outcome, summary or error, and output |
| A condition didn't hold | One row, `skipped`, with the reason; start and end are the same moment |
| A dependency blocked it | One row, `blocked`, naming the dependency |
| Queued when Launch Deck exited | One row, `cancelled` |

Not rows (question 45): a trigger dropped because the job's earlier run was
still going, a trigger dropped by Pause All, pending retries dropped by a
newer trigger, and a run still waiting for a dependency. They never became a
run. They stay lines in the `scheduler` log.

### 4.2 Columns

| Column | Holds |
|---|---|
| `id` | The row's number |
| `run_id` | The `id` of the run's first attempt |
| `job_id`, `job_name`, `kind` | The job as it was then, so a row outlives its job. `kind`: `mount`, `share` or `script` |
| `trigger` | `schedule`, `at_startup`, `after`, `on_event`, `realtime`, `manual`, `hotkey` |
| `attempt` | 1 for the first |
| `started_at`, `ended_at` | UTC, in milliseconds since 1970. `ended_at` is empty while running, and for an interrupted run (§4.4) |
| `outcome` | DESIGN §4.5's seven words; empty while running |
| `summary` | What a success or warning reported (a script: its exit code) |
| `error` | Why it failed, was skipped, blocked or stopped |
| `output` | A script's captured output (§4.3) |

DESIGN §4.5 named an error *category*; no job kind reports one, so there is
none. The outcome and whether a retry followed say the same.

### 4.3 Output

A script's stdout, then its stderr under a line `--- stderr ---` when it
wrote any, each already cut to its last 64 KiB by the child-process helper
(DESIGN §9.1). A stream that was cut begins with the line
`[the start of this output was not kept]`.

- **Redacted like a log line** (DESIGN §13.4): with `[log] redact = true`
  the data folder, the exe folder and the user profile become `<data>`,
  `<app>` and `<home>`. So do `summary` and `error`.
- **A secret a script prints itself is not recognised.** From FEAT-0028,
  vault values given to a script are masked in its output before it gets
  here; until then no script receives one.
- **Kept** (question 41): for a `failure`, `warning` or `stopped` row, as
  long as the row. For any other row, 7 days; then the output is emptied and
  the row stays.

### 4.4 A run that never ended

If Launch Deck crashed or was killed, its running rows have no outcome. At
the agent's next start (not `--self-test`, which only opens the database)
each becomes a `failure` with the error "Launch Deck stopped
before this run ended" (question 42). Its `ended_at` stays empty: nobody
knows when. It is not retried.

### 4.5 Retention

Rows older than `[history] keep_days` (default 90) are deleted; a row that
is still running never is. This runs at start, and after that with the first
record written once 24 hours have passed. No timer wakes for it.

## 5. Data

### 5.1 `config.toml`

```toml
[history]
keep_days = 90     # 1 to 3650
```

The 7 days for the output of successful runs are fixed.

### 5.2 The database

- SQLite through `rusqlite` with `bundled` (ADR-007), WAL mode,
  `synchronous = NORMAL`, `temp_store = MEMORY` so SQLite never writes a
  temporary file outside the data folder.
- **Schema version** in `PRAGMA user_version`. The run history is version 1;
  version 2 adds the `mounts` table ([mounts.md §5.2](mounts.md)). An
  empty file is brought to the current version in one transaction; each
  later version is one more step in the same list.
- Table `runs` (§4.2), with indexes on `started_at` and on
  `(job_id, started_at)`.
- Table `jobs_seen` (`job_id`, `since`): since when a planned time of each
  enabled job with a schedule counts as missed (§6.2).

### 5.3 A database that can't be used (question 43)

| At start | What Launch Deck does |
|---|---|
| No file | Makes it |
| An older version | Upgrades it, in one transaction |
| **A newer version** | Touches nothing, says so, and **exits**. An older Launch Deck never writes into a newer one's data |
| **Damaged** (SQLite says it is not a database, or corrupt, when it is opened, when unfinished runs are closed or when the baselines are read) | Renames it to `launchdeck.db.damaged-<yyyymmdd-hhmmss>` (UTC) with its `-wal` and `-shm`, starts a new one, and says so in the `error` log. Nothing is replaced: a name already taken gets `-2` |
| Anything else (locked, no access, disk full) | Says so and exits, as for a data folder that can't be written |

The set-aside file is never deleted by Launch Deck. A tray state for "the
history was set aside" waits for the tray's error state (not built yet).

## 6. Scheduling, threads and idle cost

### 6.1 The `history` thread (question 44, ADR-033)

- One named thread owns the database connection. Nothing else touches it.
- Records reach it over a bounded channel (1,024). It takes everything that
  is waiting and writes it in **one transaction**.
- It blocks on the channel. With nothing to record, it never wakes.
- **If the channel is full, the sender waits.** A record is never dropped to
  keep a schedule on time; the disk would have to be a thousand records
  behind.
- A write that fails (disk full) is an `error` log line with the number of
  records lost. Jobs keep running.
- At exit the thread writes what is waiting and ends. A script cancelled by
  the exit is recorded as `cancelled`.
- A panic on it ends the agent, like any thread (the supervisor restarts
  it).

### 6.2 Catch-up after Launch Deck was off (question 30, question 46)

At start, for each enabled job with a schedule:

- Its **baseline** is the later of the start of its latest `schedule` row
  and the job's time in `jobs_seen`: when Launch Deck first saw it, or last
  let a missed time of it go (`catch_up = "skip"`, so the same time isn't
  logged at every start).
- A job that is disabled, removed or loses its schedule leaves `jobs_seen`.
  If it comes back it is new: what passed meanwhile isn't owed.
- A job seen for the first time has now as its baseline: it missed nothing.
- If one of its times lies after the baseline and before now, it was
  **missed**. `catch_up = "once"` runs it once; `"skip"` logs it. Catch-up
  runs are 10 s apart in `jobs.toml` order, as after a sleep
  ([scheduler.md §5.2](scheduler.md)).
- A row counts whatever its outcome: a time that was skipped or blocked was
  handled.
- A time dropped by Pause All, or because the earlier run was still going,
  left no row. If Launch Deck is restarted before the job's next run, that
  time is caught up once.
- Editing a job's schedule keeps its baseline. A time of the new schedule
  that lies between the baseline and now counts as missed.

Catch-up runs begin once the startup sequence is over
([startup.md §4.3](startup.md)); with no startup jobs, right at start.

### 6.3 The dependency gate does not read the history (question 40)

"Latest run" stays "since Launch Deck started" ([runner.md §4](runner.md)).
A mount that succeeded before a restart may be gone.

## 7. Secrets and destructive operations

- No secret is written: the text comes from `RunOutcome`, which may hold
  none, and from a script's output (§4.3).
- Launch Deck deletes rows past retention and empties old output. It never
  deletes a database file; a damaged one is renamed.

## 8. Failure and offline behaviour

Covered in §5.3 and §6.1. A share being down, a locked vault or a missing
interpreter are outcomes of runs; they are recorded like any other.

## 9. Implementation notes

- `launchdeck-core/src/history.rs`: `Db::begin` (the agent's start: open,
  close unfinished runs, baselines, set aside if damaged), `Db::open`
  (create, upgrade, refuse), `Db::check` (read-only, for `--self-test`),
  `History` (the thread and its sender), the record types, `prune`.
  `rusqlite` 0.44, `bundled` (ADR-029).
- A retry joins its run when the attempt before it is the last thing
  written for the job in this session; otherwise it starts a run of its own.
- A job's baseline is written back to `jobs_seen` at start, so it outlives
  the row it came from.
- `Planner::new` takes the baselines.
- `apps/launchdeck`: opens the database before the scheduler starts; the
  runner records the start and the end of each attempt, redacted; the
  scheduler's `Blocked` event becomes a row. `--self-test` looks at the
  database without changing it.
- No Windows API.

## 10. Open questions

40. After a restart, does a dependency's run from before it count?
    **Answered 2026-12-18 (owner): no**, this session only.
41. How long is output kept? **Answered 2026-12-18 (owner):** with the row
    for failures, warnings and guard stops; 7 days for the rest.
42. A run cut off by a crash. **Answered 2026-12-18 (owner): a failure.**
43. A damaged or newer database. **Answered 2026-12-18 (owner):** set a
    damaged one aside and start anew; refuse a newer one.
44. Who writes? **Answered 2026-12-18 (owner): a `history` thread**
    (ADR-033).
45. Which events are rows? **Answered 2026-12-18 (owner): only runs.**
46. Catch-up after the PC was off: **in FEAT-0025** (owner, 2026-12-18).

## What is implemented (2026-12-18)

All of the above (FEAT-0025). Seen in the running agent on a scratch data
folder: rows for success, a failure and its three retries in one run,
skipped and blocked runs; output with the profile folder as `<home>`; a run
killed with the agent recorded as failed at the next start; catch-up once
per job after being off over a due time; a newer database refused and left
alone; a junk file set aside. Tested but not seen in the app: retention and
the 7-day rule, and damage past the first page. Not built: any upgrade step
(there is only version 1), and a tray state for a set-aside database.

Known limits: a row's time is the attempt's start, not its planned time; rows
dated in the future by a wrong clock hold catch-up back and are never
pruned; SQLite doesn't support WAL on a network share, so a data folder on a
share is untested.
