# Spec — The startup sequence, its journal and Start with Windows

**Status:** Accepted (owner, 2026-12-19: questions 56, 57 and 58) · **Milestone:** M1 · **Item:** FEAT-0029
**Design:** [DESIGN §5.1](../DESIGN.md#51-start-with-windows) · [§7](../DESIGN.md#7-secure-mounts) · [§12](../DESIGN.md#12-startup-supervisor-and-recovery) · ADR-004 · ADR-035

## 1. Purpose

What Launch Deck does when it starts and when it ends: the jobs marked
`at_startup` run first and in order, a journal lets a restart after a crash
go on where the sequence stopped, and one `Run` value makes Windows start
Launch Deck at logon. The supervisor that does the restarting is FEAT-0030.

## 2. User stories

- I log on, and my containers are mounted and my shares connected, in the
  order their dependencies need, before anything scheduled runs.
- If Launch Deck crashes halfway, the restart runs what was left and doesn't
  run my startup script a second time.
- I turn **Start with Windows** on and Launch Deck is there after the next
  logon; I move the folder to another drive and it still is.
- I log off, and my containers are dismounted as they are on Exit.

## 3. Surfaces

- `config.toml`: `[general] start_with_windows`, `start_delay`.
- The command line: `--autostart`.
- `LaunchDeckData\state\startup-journal.toml`.
- `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `LaunchDeck`.
- The `scheduler` and `activity` logs.

## 4. Behaviour

### 4.1 Start with Windows

At every start the `Run` value is made to match `start_with_windows`:

| Option | The value now | What happens |
|---|---|---|
| on | missing | written |
| on | starts another exe or another data folder (the folder was moved) | replaced |
| on | right | nothing |
| off | missing, or the `Run` key itself is missing | nothing |
| off | is exactly what this copy would write, or starts an exe that no longer exists | deleted |
| off | starts anything else that exists: another copy, or this exe with another data folder | left alone, and logged (question 58) |

- The value is `"<exe>" --autostart`, with ` --data-dir "<folder>"` added
  when this start was given `--data-dir`, as a whole path. What Windows
  starts is what the user ran.
- "No longer exists" is as seen at that moment: the value of a copy on a
  USB stick that is unplugged is deleted by another copy with the option
  off. That copy writes it again at its next start.
- Until the settings app (M3) the option is changed by editing
  `config.toml`; it takes effect at the next start.
- If Task Manager's Startup page has the entry disabled, Windows skips it
  whatever the value says. Launch Deck doesn't undo that; it logs a warning
  at each start while the option is on.
- A failure to read, write or delete the value is logged as an error and
  nothing else changes.
- This is the only thing Launch Deck writes outside its data folder
  (ADR-004).

### 4.2 A start by Windows

`--autostart` is the supervisor, after waiting `start_delay` (default 10 s,
`0s` for none); it then starts the agent ([supervisor.md](supervisor.md)).
During the wait there is no tray icon and nothing runs. A copy started by
hand meanwhile finds the first one already there and exits; the first has
no window yet to bring forward.

### 4.3 The startup sequence

**Every start runs it (question 56)**, by Windows or by hand.

1. The enabled jobs with an `at_startup` trigger are the startup jobs.
2. They are triggered together, so each waits for the jobs it depends on,
   wherever they stand in `jobs.toml` ([runner.md](runner.md)). Each run is
   an ordinary run: conditions, 3 retries, the history.
3. A mount that needs the vault waits for it as any mount does
   ([mounts.md §4.3](mounts.md)); jobs that don't need the vault don't wait.
4. Jobs due by schedule meanwhile run as usual.
5. When every startup job has ended for good (its last attempt, a block, or
   a trigger that started nothing), the sequence is over, and only then do
   the catch-up runs for times missed while Launch Deck was off begin,
   spread out as before ([history.md §6](history.md)).
   - A job that a schedule ran on time during the sequence gets no
     catch-up run: it has just run.
   - A startup mount that waits for the vault holds the catch-up runs back
     for as long as it waits, also those of jobs that need no vault
     (question 59).

**Going on after a crash.** The journal (§5) names the Windows logon it
belongs to and whether it was closed.

| The journal found at start | This start |
|---|---|
| none, or damaged (logged) | every startup job runs |
| closed (Exit, or the session ended) | every startup job runs |
| open, from another logon | every startup job runs: nothing an earlier logon mounted or started is still there |
| open, from this logon | `done` jobs are not run and satisfy a dependency; `skipped` and `failed` jobs are not run and satisfy none; `pending` and `running` jobs run |

- A job that was `running` when Launch Deck died runs again. A mount job
  finds its volume mounted and says so; a script runs a second time from
  its start. That is DESIGN §12.3.
- A `done` job that is a dependency counts as succeeded in the new agent.
- The logon is named by its Windows logon id and logon time. If Windows
  won't give both, every startup job runs.

### 4.4 The end

Exit, and **the end of the Windows session (logoff, shutdown, restart;
question 57)**, do the same:

1. Every run is stopped.
2. If `[general] dismount_on_exit` is on: every VeraCrypt volume is
   dismounted, never forced, then Launch Deck's own shares are disconnected
   ([mounts.md §4.7](mounts.md), [shares.md](shares.md)).
3. The journal is closed.

At the end of the session Windows ends the process as soon as this is done,
and may end it sooner: Launch Deck asks for the time with a shutdown block
reason ("Dismounting volumes"), and the user can still choose "Shut down
anyway". What wasn't dismounted then stays mounted until the PC restarts;
the journal stays open, which is harmless, since the next logon is another
logon.

## 5. Data

`state\startup-journal.toml`, format 1 (ADR-035):

```toml
format = 1
session = "0000000000b882c3-1dd8dd6b7614ac6"
closed = false

[[job]]
id = "mount-work"
state = "done"        # pending | running | done | skipped | failed
```

- `done`: ended as success or warning. `skipped`: a condition didn't hold.
  `failed`: failed for good, blocked, or stopped by a guard. A run that was
  cancelled, or dropped by Pause All or a newer trigger, keeps its state,
  so after a crash it runs again.
- Written whole each time: to `startup-journal.toml.tmp`, flushed, renamed.
- Holds job ids and nothing else from a job.

`config.toml`, `[general]`: `start_with_windows` (bool, default `false`),
`start_delay` (duration, default `"10s"`). `[general]` now refuses a key it
doesn't know, naming it.

## 6. Scheduling, threads and idle cost

- No new thread. The journal is written by the `history` thread, from
  records the scheduler hands it as it does a run's rows; the first journal
  of a start and the closing are written by the main thread, before the
  scheduler exists and after it has stopped.
- Nothing polls: the scheduler holds the catch-up runs back by not planning
  them until the last startup job ends.
- The start delay is one sleep on the main thread before anything exists.

## 7. Secrets and destructive operations

- The `Run` value and the journal hold paths and job ids, no secret.
- Dismounting at the session's end is never forced.

## 8. Failure and offline behaviour

| Case | What happens |
|---|---|
| The journal can't be written | Logged as an error; the startup jobs run; after a crash they would all run again |
| The journal is damaged | Logged; every startup job runs |
| A startup job fails for good | `failed` in the journal; jobs that depend on it are `blocked`; the sequence ends when the rest have |
| Pause All during the sequence | Waiting startup jobs are dropped as for any trigger; the sequence ends |
| The `Run` value can't be written | Logged as an error at every start |

## 9. Implementation notes

- `launchdeck-core::startup`: the journal, `plan`, and the `Run` value's
  decision (`autostart`). `scheduler::Scheduler::start_with_startup`,
  `runs::Runs::satisfied`, `history::Record::Startup`.
- `launchdeck-platform-win`: `autostart` (the registry), `system::logon_session`,
  `tray::UiEvent::SessionEnding` (`WM_ENDSESSION`).
- `apps/launchdeck/src/startup.rs`, and `Leaving` in `main.rs`.

## 10. Open questions

- Question 59: should a startup job that waits for the vault hold back the
  catch-up runs of jobs that need no vault?
- If the tray's menu is open when Windows ends the session, the end-of-
  session work waits for the menu to close and Windows may not wait for it.
- In safe mode no startup job runs and the journal is left as it is
  ([supervisor.md §4.4](supervisor.md)).
- The startup step "the digest is shown if due" (DESIGN §12.1) belongs to
  the digest's own item.

## What is implemented (2026-12-19)

All of §4 and §5. Checked in the agent on a scratch data folder: order,
a kill mid-sequence and the start after it, Exit, `--autostart`, and the
real `Run` value written, fixed after a move, left for another copy, and
removed. **Not checked:** an actual logon, and the end of a Windows
session; both need the owner to log off and on.
