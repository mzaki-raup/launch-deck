# Threads, scheduling and subprocess rules

There is **no tokio** in this project and no async runtime
([ADR-003](../../docs/DECISIONS.md)).

- The concurrency model is a small set of named threads talking over
  crossbeam channels, described in
  [DESIGN §3](../../docs/DESIGN.md#3-process-threads-and-command-line).
- Don't add an async runtime.
- Don't add `async fn` to a library crate just to make a call look tidier.
- `deny.toml` bans `tokio` outright.

## The threads in the agent

| Thread | Owns |
|---|---|
| **UI thread** (main) | The Win32 message loop, tray, notifications, `RegisterHotKey`, session and power events. Never blocks. |
| **Scheduler thread** | The min-heap of `(next_due, job_id)`, the dependency graph, retry timers, conditions. |
| **Runner pool** (2–4) | Runs: mounts, sync passes, script processes. |
| **Watcher thread** | The `notify` watchers. Debounces events into run requests. |
| **Input thread** | Only while recording or playing an input macro: the `WH_MOUSE_LL` hook with its own message loop, and `SendInput` playback. Exits when idle. |
| **IPC thread** | The named-pipe server for the settings app, `--run`, `--dismount-all` and the supervisor heartbeat. |
| **Log thread** | Writes log lines from a bounded channel (DESIGN §13). |

## The scheduler owns timing

- **Only the scheduler decides when a job runs.** A job kind never sleeps in a
  loop of its own, never retries itself, and never starts another job. It
  returns a `RunOutcome`.
- **Nothing polls when nothing is due.**
  - The scheduler waits on a condition variable until the next due time or an
    event, with a bounded timeout.
  - When it wakes, it re-checks the clock, because a laptop that slept or a
    clock change must not leave a schedule hours late.
  - It re-plans after resume, a clock or time-zone change, and DST.
- **Missed schedules** follow the job's `catch_up` setting: run once after the
  startup sequence, staggered, or skip (DESIGN §4.2). Never run once per
  missed slot.
- **The retry policy is exact** (DESIGN §4.4):
  - **3** retries for scheduled, startup, `after` and `on_event` triggers.
  - **5** retries for real-time triggers.
  - **0** retries for manual and hotkey triggers.
  - Retries belong to one slot. When the next slot arrives, any pending
    retries are dropped and logged.
  - Only retryable failures retry. A configuration error, a wrong password or
    a guard stop never does.
- **Conditions** are checked when a trigger fires. A false condition records
  `skipped`, not an error.
- **Dependencies** gate the run. A dependency that failed for good records
  `blocked`, naming the dependency.
- **Event-driven sources are not polled.** That covers file changes, session
  lock, resume, network change and a drive letter appearing. Use the Windows
  notification. If one has to fall back to polling (SMB watching, DESIGN
  §8.6), log it and show it in the settings app.

## Into the UI thread

- **Run outcomes reach the UI thread as one
  `PostMessage(WM_APP_EVENT)` per batch**, not one per run.
- **Every channel into the UI thread is bounded.** Decide and state what
  happens when it is full: tray state coalesces, because only the latest state
  matters, and notifications are rate-limited.

## Sync passes

- **A pass runs on a runner thread**, never on the UI or scheduler thread.
- **A real-time job never runs two passes at once.** Events that arrive
  during a pass are merged into the next one.
- **Debounce.** Wait for a quiet period (default 2 s, maximum wait 30 s).
  Watcher overflow means one full pass.
- **Cancellation is real.** A cancel stops between files, leaves `.ldtmp`
  files for the next pass to clean, and records `cancelled`.

## Child processes

- **Use the `launchdeck-platform-win` helper.** Every child, whether a script,
  `VeraCrypt.exe` or `cmd.exe`, is spawned through it, never through a bare
  `std::process::Command::new`. The helper:
  - assigns the child to a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`,
    so a timeout, a cancel or an agent crash kills the whole tree
  - uses `CREATE_NO_WINDOW` unless the job asks for `visible` or `minimized`
  - enforces a timeout (default 10 min for scripts)
- **Capture stdout and stderr on their own threads**, so a chatty child can't
  deadlock on a full pipe. Keep the last 64 KiB per run.
- **Never set `PATH`** (or any variable) on the agent's own process
  environment. Pass environment additions to the child only.

## Processes

- **`launchdeck.exe` with no flags is the supervisor.**
  - It spawns `--agent` and watches its process handle and heartbeat.
  - It restarts the agent after a crash or hang, with backoff (1 s, 2 s, 5 s,
    10 s, 30 s).
  - Three crashes in two minutes means **safe mode**, not another restart
    (DESIGN §12, ADR-011).
- **The supervisor does nothing else.** It owns no tray icon, no job, no vault
  and no network.
- **Restarts resume from the startup journal.** Mount jobs are idempotent, so
  a resumed startup never mounts twice (DESIGN §7, §12.3).
- **The settings app is its own process** (`--settings`), started on demand.
  It talks to the agent only over the named pipe.

## Errors

- **Surface a failure where the user will see it**: the run record, the tray
  state, the daily digest, the settings page's status line and the `error`
  log. A silent fallback is a defect.
