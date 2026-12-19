# Spec — Runner and retry policy

**Status:** accepted by the owner on 2026-12-18 (questions 34–39, all as proposed) · **Last updated:** 2026-12-18 · **Source:** docs/DESIGN.md §3, §4.3–§4.5, §9.1 · **ADR:** ADR-003
**Owner crates:** `launchdeck-core` (the run rules, the retry policy, the runner pool), `launchdeck-platform-win` (the child-process helper and its cancel) · **Milestone:** M1 (FEAT-0024)

## 1. Purpose

The scheduler decides **when** a job is due
([scheduler.md](scheduler.md)). This spec covers what happens next: whether
the run may start, where it runs, what a failure leads to, and what a finished
run sets off.

It does not cover what each job kind does (mounts: FEAT-0026 and FEAT-0027;
script runtimes: FEAT-0028), the run record (FEAT-0025), the startup sequence
(FEAT-0029) or the tray's **Run Job** menu (FEAT-0036).

DESIGN §4.3–§4.5 give the rules in a few lines each. This spec pins what they
leave open. The points that were questions for the owner (§10) were all
answered as proposed on 2026-12-18.

## 2. User stories

- As a user with a backup that needs its drive mounted, I want the backup to
  wait for the mount and not run without it.
- As a user whose share is sometimes slow to answer, I want a failed run
  tried again a few times, and then to stop and tell me.
- As a user who clicks **Run**, I want one attempt and an answer, not a
  retry loop behind my back.
- As a user who pressed **Pause All**, I want nothing to start by itself
  until I resume.

## 3. Surfaces

- `jobs.toml`: `depends_on`, `retry = { delay = "…" }`, `{ after = "<id>" }`
  triggers, and a script's `success_codes`, `final_codes` and `timeout`
  ([jobs.md](jobs.md)).
- `config.toml`: `[retry]` (§5.2).
- The `scheduler` log: one line per decision (§8). From FEAT-0025 each run is
  also a record in the run history.
- The tray's **Run Job** menu starts a manual run (FEAT-0036).

## 4. From a trigger to a run

### 4.1 One run of a job at a time (decided, question 35)

A job never runs twice at once.

| When a trigger fires, the job… | What happens |
|---|---|
| has nothing in flight | The run goes to the dependency gate (§4.2) |
| is running, or queued for a runner | The new trigger is dropped and logged: "its earlier run is still going". A manual run gets the same answer |
| is waiting to retry | The pending retries are dropped and logged, and the new trigger starts with a fresh count (DESIGN §4.4) |
| is waiting for a dependency | The wait is dropped and logged, and the new trigger takes its place |

"A newer trigger" is any trigger of the job, of any kind: a manual run while
a scheduled run's retries are pending replaces them.

A disabled job starts nothing, by any trigger. A job with two triggers due
at the same moment runs once.

### 4.2 The dependency gate (decided, question 34)

Each job in `depends_on` is looked at in the order written:

| The dependency… | The run… |
|---|---|
| is in flight (running, queued, waiting to retry, or itself waiting) | waits for it, and is looked at again when it is no longer in flight |
| is a mount (not a dismount) that succeeded since Launch Deck started | goes on to the next dependency |
| is any other job whose latest run ended as `success` or `warning` | goes on to the next dependency |
| anything else, including a disabled job and one that hasn't run since Launch Deck started | is recorded as `blocked`, naming the dependency and how its latest run ended |

- Triggers that fire at the same moment are all in flight before any is
  looked at, so a job waits for a dependency due at the same time, whichever
  stands first in `jobs.toml`.
- A manual run goes through the same gate.
- A `blocked` run is not a failure and is not retried. It is the job's latest
  run, so jobs that depend on it are blocked in turn, each naming the job it
  depends on.
- Launch Deck never starts a dependency by itself.
- **"Latest run" means since Launch Deck started** (question 40): the run
  history is not consulted, because a mount that succeeded before a restart
  may be gone. After a restart, a job whose dependency has not run yet is
  blocked until it has.
- A retry does not go through the gate again; the first attempt did.

### 4.3 Conditions

The job's conditions are checked by the runner that takes the run, before
each attempt ([scheduler.md §5.3](scheduler.md#53-conditions)). A false one
ends the run as `skipped`, with the reason. Skipped is not retried.

### 4.4 Paths

Before each attempt the runner fills in the path tokens and makes relative
paths relative to the data folder (DESIGN §10.4): `path_exists`, a mount's
`volume` and `veracrypt_path`, a script's `script`, `working_dir` and
`interpreter`. A share's UNC path is used as written.

## 5. Failures and retries

### 5.1 How often (DESIGN §4.4; decided, question 36)

| Trigger | Attempts after the first failure |
|---|---|
| `schedule`, `at_startup`, `after`, `on_event` | 3 |
| `realtime` | 5 |
| `manual`, `hotkey` | 0 |

The counts are fixed. They are not settings.

### 5.2 How long between attempts

The delay runs from the moment the failed attempt ended.

```toml
[retry]
scheduled_delay = "60s"   # schedule, at_startup, after, on_event
realtime_delay = "15s"
```

A job's own `retry = { delay = "…" }` replaces both for that job. Any other
key in `[retry]` is a config error naming it.

When the clock is changed or the PC wakes, a pending retry is never left
further away than one delay from now.

### 5.3 What is retried

| The attempt ended with… | Retried |
|---|---|
| A non-zero exit code that is neither in `success_codes` nor in `final_codes` | yes |
| The timeout (decided, question 37) | yes |
| The process couldn't be waited on or put in its job object | yes |
| An exit code in `final_codes` | no |
| The program couldn't be started | no |
| A configuration error, a wrong password, a guard stop | no |
| `skipped`, `blocked`, `cancelled` | no |

A Windows exit code is unsigned; `success_codes` and `final_codes` match it
written either way (`-1` or `4294967295`).

### 5.4 A retry belongs to one trigger

When the next trigger of the job arrives, its pending retries are dropped
and logged with how many were left, and the new run starts at attempt 1
(§4.1). Jobs waiting for the job keep waiting through its retries.

## 6. When a run ends

### 6.1 Outcomes (DESIGN §4.5)

`success` · `warning` · `failure` · `skipped` · `blocked` · `cancelled` ·
`stopped`. A run ends "for good" when no retry follows.

### 6.2 What it sets off (decided, question 38)

| Latest run ended as | Satisfies a dependency | Fires `after` with outcome |
|---|---|---|
| `success`, `warning` | yes | `success`, `any` |
| `failure` (for good), `stopped` | no | `failure`, `any` |
| `skipped`, `blocked`, `cancelled` | no | none, not even `any` |

A failure that will be retried has not ended, and sets nothing off yet.
First the runs that waited for the job are let through or blocked, then its
`after` triggers fire. An `after` run goes through §4.1 and §4.2 like any
other.

## 7. Scheduling, threads and idle cost

- **The scheduler thread decides everything here**: the gate, the retry
  timers, what a finished run sets off. Job kinds return an outcome and
  never wait, retry or start another job.
- **The runner pool**: 2 to 4 threads, `runner-1` on, as many as the PC has
  processors within those bounds. A runner takes one attempt, checks the
  conditions, runs the job kind and hands the outcome back to the scheduler.
- **The queue between them is bounded** at the number of jobs. A job has one
  run at a time, so it can't fill, and the scheduler never waits on it.
- **Retries are timers in the scheduler**: it sleeps until the earlier of the
  next due time and the next retry. No pending retry, no extra wake-up.
- **Pause All**: nothing starts by itself. Pending retries and waits are
  dropped and logged, a failure that would have been retried ends for good,
  and `after` triggers start nothing. What is already running finishes. A
  manual run still starts. A run that was waiting for a dependency when the
  pause began is dropped, never let through on the dependency's older outcome.
- **Exit**: every running child tree is stopped at once through the helper's
  cancel, the run is logged as cancelled, and the runners end. What was
  still queued is not started. Exit doesn't wait for a script's timeout; a
  condition check already under way is waited for.

## 8. Secrets and destructive operations

An inline `cmd` command runs as `cmd /d /s /c "<command>"`: the command's
own quotes are kept, and the user's cmd AutoRun is not run inside a job.

No secret is handled here. An outcome's text is logged, so a job kind must
never put a secret in one; the child-process helper's errors name the program
only. A script's command line is not logged.

## 9. Failure and offline behaviour

Every decision is one line in the `scheduler` log, naming the job:

| Event | Level |
|---|---|
| Started, success, skipped, waiting for a dependency | info |
| An attempt failed and a retry is planned (with its time); pending retries or a wait dropped; a trigger not started; finished with warnings; cancelled | warn |
| Failed for good (with the attempts made and why no retry follows); blocked; stopped by a guard | error |

Error lines also reach the `error` log. A runner thread that panics ends the
agent, like the scheduler thread, so the supervisor restarts it: a runner
that died quietly would leave its job "running" for good.

## 10. Implementation notes

- `launchdeck-core`:
  - `runs.rs`: `Runs`, all of the rules above as a state machine that is told
    the time and never reads a clock; `TriggerKind`, `RunOutcome`.
  - `runner.rs`: the pool.
  - `scheduler.rs`: the thread owns `Runs` beside the plan; messages for a
    trigger from outside and for a finished attempt.
  - `config.rs`: `[retry]`. `jobs.rs`: `Job::expanded`.
- `launchdeck-platform-win`: `child::Cancel`, a manual-reset event the
  helper waits on beside the process.
- `apps/launchdeck`: starts both, runs the job kinds, logs.

## 11. Open questions

All answered by the owner on 2026-12-18, as proposed (ROADMAP questions
34–39):

34. A dependency that hasn't run in this session: `blocked` at once; a
    dependency in flight is waited for.
35. A trigger while the job is still running: dropped and logged.
36. Retry counts: fixed; `[retry]` holds only the delays.
37. A script timeout: retried.
38. `warning` counts as success; `stopped` as failure; skipped, blocked and
    cancelled runs fire no `after` trigger.
39. Manual runs in M1: the tray's **Run Job** menu, as its own item
    (FEAT-0036).

## What is implemented (2026-12-18)

Built in FEAT-0024 and covered by tests: everything in §4 to §7, with one
job kind that really runs, an inline `cmd` command.

Seen in the running agent on a scratch data folder: a failing script ran four
times, 10 s apart, and failed for good; the job depending on it waited and
was then blocked, naming it; an `after = failure` job ran next; a final exit
code was not retried; a two-minute script kept its next trigger from
starting; closing the agent stopped that script at once.

Not yet: every other script runtime, vault values in a script's environment
and "run as admin" (FEAT-0028), mounts (FEAT-0026, FEAT-0027) — a job of
those kinds fails at once, not retried, with a line naming the item. `at_startup`
is fired by the startup sequence ([startup.md](startup.md)). A manual run is started from the tray's **Run Job** menu
(FEAT-0036; built, not yet used on screen). Every attempt is a record in the run history, with a script's
output ([history.md](history.md)); the `macro` log gets the output with FEAT-0028.
