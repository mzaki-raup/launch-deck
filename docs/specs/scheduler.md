# Spec — Scheduler

**Status:** accepted by the owner on 2026-12-17 (questions 27–32, all as proposed) · **Last updated:** 2026-12-17 · **Source:** docs/DESIGN.md §3, §4.2, §4.3, §12.1 · **ADR:** ADR-003, ADR-029
**Owner crates:** `launchdeck-core` (schedules, planning, the scheduler thread, condition rules), `launchdeck-platform-win` (power, idle and clock-change signals) · **Milestone:** M1 (FEAT-0023)

## 1. Purpose

The scheduler decides **when** a job is due. It parses the `schedule`
expressions in `jobs.toml`, plans each job's next time, waits for it without
polling, checks the job's conditions when it arrives, and hands the run to the
runner. It also decides what happens to a time that passed while the PC was
off or asleep.

It does not run anything, retry anything or gate on dependencies: those are
the runner and the retry policy (FEAT-0024, DESIGN §4.4). It does not write
the run record (FEAT-0025). `at_startup` belongs to the startup sequence
(FEAT-0029), and `realtime`, `hotkey` and `on_event` to later milestones.

DESIGN §4.2 names the schedule forms in one line each. This spec pins what
that line leaves open. The points that were questions for the owner (§10) were all answered as
proposed on 2026-12-17.

## 2. User stories

- As a home-lab user, I want "daily at 23:30" to mean 23:30 on my clock all
  year, so that a backup doesn't move by an hour twice a year.
- As a power user, I want a cron expression I already have to work unchanged,
  so that I don't have to translate it.
- As a laptop user, I want one catch-up run after the lid opens, not one for
  every hour it was shut.
- As any user, I want a mistyped schedule to stop at load with its line, so
  that a job never silently has no schedule.

## 3. Surfaces

- `jobs.toml`: `triggers = [{ schedule = "<expression>" }]`, `conditions`,
  `catch_up` (docs/specs/jobs.md §4.2, §4.3).
- `--self-test` and the agent's start: a bad expression fails the load as
  `jobs.toml, line L, column C: job '<id>': <what's wrong, with an example>`.
- The `scheduler` log: one line when a job is planned (its next time), when a
  trigger fires, when a condition skips it (with the reason), when a missed
  time is caught up or skipped, and when the plan is rebuilt (with why).
- From M3, the Jobs page shows each job's next time; it asks the agent.

## 4. Schedules

### 4.1 The forms

Keywords and day names ignore case. Times are 24-hour `HH:MM` on the PC's
local clock. Several times or days are separated by commas.

| Form | Example | Due |
|---|---|---|
| `every <duration>` | `every 15m` | §4.2 |
| `daily at <times>` | `daily at 09:00, 18:30` | Every day at each time |
| `weekly <days> at <times>` | `weekly mon-fri at 07:00` | On those weekdays at each time. Days: `mon` … `sun` or the full name; a list (`mon,wed,fri`) or a range (`mon-fri`) |
| `monthly <days> at <times>` | `monthly 1, 15 at 06:00` | On those days of the month at each time. Days: `1`–`31`, or `last` |
| `cron <expression>` | `cron "30 23 * * 1-5"` | §4.3 |

Anything else is a load error that shows the five forms.

### 4.2 `every` (decided, question 27)

- The duration is as in docs/specs/jobs.md §4.5, at least one minute, and
  shorter than a day. A day or more is refused at load, pointing at
  `daily at 00:00`: counted from midnight it would be due at every midnight
  whatever its length, and `every 1d` would run twice on the 25-hour day
  (question 33, open: refusing is the interim).
- Slots are counted from local midnight: `every 15m` is due at :00, :15, :30
  and :45, and `every 6h` at 00:00, 06:00, 12:00 and 18:00, whenever the agent
  started. Restarting the agent doesn't move them.
- The count is in elapsed time from the instant of local midnight, so on a day
  the clocks change the slots stay evenly spaced. It starts again at the next
  midnight, so an interval that doesn't divide a day has a shorter last gap.

### 4.3 `cron` (ADR-029)

Five fields: minute, hour, day of month, month, day of week.

- Each field takes `*`, a number, a list (`1,15`), a range (`1-5`), a step
  (`*/10`, `0-30/5`), and names for months (`jan`–`dec`) and weekdays
  (`sun`–`sat`; `0` and `7` are both Sunday).
- When day of month and day of week are both restricted, a day matching
  **either** is due, as in standard cron.
- Not supported, and refused by name: a seconds field, `@daily`-style
  shortcuts, `L`, `W`, `#` and `?`.
- The expression may be written with or without its inner quotes:
  `schedule = 'cron "*/5 * * * *"'` or `schedule = "cron */5 * * * *"`.
- An expression that can never be due (`0 0 31 2 *`) is a load error.

### 4.4 Month ends (decided, question 28)

`monthly 31 at 06:00` is due only in months that have a 31st, and
`monthly 30` skips February, as cron does. `monthly last` is the last day of
every month. A day above 28 is not a load error; the `scheduler` log says
once, when the job is planned, which months it will skip.

### 4.5 Daylight saving time (decided, question 29)

Every form but `every` names clock times, and twice a year a clock time is
missing or happens twice.

- **A time that doesn't exist that day** (02:30 when the clocks go from 02:00
  to 03:00) is due at the moment the clocks go forward. Two such times on the
  same day are one run, not two.
- **A time that happens twice** (01:30 when the clocks go back) is due the
  first time only.

So a `daily` job runs exactly once every day of the year.

### 4.6 Time zone

Schedules use Windows' current time zone, read at start and again when
Windows reports a change (§6). A plan is never kept across a time-zone
change: it is rebuilt. The scheduler also compares the zone on every wake,
so a change Windows never announced is found within the hour.

The zone's name is logged at start. If Windows' zone can't be read, schedules
use UTC and the `scheduler` log says so as an error. **Known limit:** the
zone comes from Windows' zone name alone, so with "Adjust for daylight saving
time automatically" turned off in Windows, clock-time schedules still follow
the zone's daylight saving and run an hour off the PC's clock in summer.

## 5. Planning, missed times and conditions

### 5.1 The plan

For each enabled job with a `schedule` trigger, the scheduler keeps the next
due time of each trigger in a min-heap of `(next_due, job_id)`. When a time
arrives it fires the trigger, then plans that trigger's next time from the
clock as it reads **then** (DESIGN §4.2: "re-planning after each run").

A due time the scheduler reaches up to 60 seconds late is fired once, late,
and logged with the delay. Later than that, the PC slept over it or the clock
jumped, and it is a missed time (§5.2), whether or not Windows' resume notice
has arrived yet.

### 5.2 Missed times (decided, Q4 and question 30)

A time is **missed** when it passed while the agent wasn't running or the PC
was asleep.

- `catch_up = "once"` (the default): the job runs **once**, however many of
  its times were missed. Catch-up runs start after the startup sequence
  (DESIGN §12.1), or after a resume, 10 s apart in `jobs.toml` order.
- `catch_up = "skip"`: nothing runs until the next planned time. Logged.
- A job that has never been planned before (new in `jobs.toml`) has missed
  nothing.
- A catch-up run counts as a `schedule` trigger for retries (DESIGN §4.4).

To know what was missed across a restart, the scheduler needs each job's last
handled time from before the restart. That comes from the run history
(FEAT-0025): the start of the job's latest `schedule` run, or the time the
job was first seen ([history.md §6.2](history.md)).

### 5.3 Conditions

Checked when a trigger fires, all of them; the first false one records
`skipped` with its reason. Not an error, not retried, and no catch-up later.

| Condition | True when | Notes |
|---|---|---|
| `on_ac_power = true` / `false` | Windows reports mains power (or not) | An unknown power state counts as mains |
| `path_exists` | The path exists, after token expansion | |
| `host_reachable` | A TCP connection to port 445 opens within 2 s | A host name or address; a path (`\\nas`, `nas/share`) is refused at load. Looking the name up comes before the 2 s and can take longer when DNS is slow |
| `idle_for` | No keyboard or mouse input for at least that long | Windows' last-input time, as for auto-lock (Q21) |
| `network_name` | The PC is connected to a network of that name | The name Windows' network list shows (Settings › Network) for any connected network it lists, Wi-Fi or wired (a VPN counts when Windows lists it, as it did Tailscale in the app check); matched whole, whatever its case. With no network, or a list Windows didn't give, the run is `skipped`, saying which. An empty name is refused at load. The list is asked for on the runner thread, a COM call set up and taken down around it (FEAT-0035) |

`path_exists` on a dead share and `host_reachable` can each block for
seconds, so conditions are **never** checked on the scheduler thread. The
scheduler hands the fired trigger to a runner thread, which checks the
conditions and then runs the job or records `skipped`.

A `skipped` run is a line in the `scheduler` log and a row in the run
history ([history.md](history.md)).

## 6. Scheduling, threads and idle cost

- **One scheduler thread** (`scheduler`), in `launchdeck-core`, with no
  Windows code. It sleeps on a condition variable until the next due time or a
  message. Messages: stop, pause and resume (tray **Pause All**), and "the
  clock may have moved".
- **On every wake it reads the clock again** and fires only what is due by
  that reading. A wake that finds nothing due plans nothing and goes back to
  sleep.
- **The clock may have moved** when Windows says so, and the UI thread passes
  it on: resume from sleep (`WM_POWERBROADCAST`), a clock or time-zone change
  (`WM_TIMECHANGE`). The scheduler then rebuilds the whole plan, treats times
  that passed during a sleep as missed (§5.2), and logs why.
- **The wait is bounded** (decided, question 32): never longer than one
  hour, as a guard against a notification that didn't arrive. With no
  schedule at all, the thread waits for messages only.
- **Idle cost:** between due times, no wake-ups but that hourly one. Nothing
  ticks.
- **Paused:** triggers that come due while paused are dropped and logged, not
  queued; resuming plans from the clock, with no catch-up.
- **The clock is a parameter**, so tests drive the scheduler with a clock
  they control and never sleep.

## 7. Secrets and destructive operations

None. The scheduler sees job ids, schedules and conditions, never a vault
value. It deletes and writes nothing.

## 8. Failure and offline behaviour

- A bad schedule expression stops the load (§3); the agent doesn't start with
  a job it can't plan.
- A false condition is `skipped`, with the reason, in the `scheduler` log
  (and the run history from FEAT-0025). A share that is down therefore shows
  as "skipped: \\nas isn't reachable", not as a failure.
- A due job whose previous run is still going is dropped and logged
  ([runner.md §4.1](runner.md#41-one-run-of-a-job-at-a-time-decided-question-35)); the next time is planned regardless.
- The scheduler thread or the runner thread panicking ends the agent
  (exit code 101, after the crash report is written), so the supervisor
  restarts it (DESIGN §12); a scheduler that died quietly would be worse.
- On Exit every running child is stopped and the runners end
  ([runner.md §7](runner.md#7-scheduling-threads-and-idle-cost)); a condition check on a dead share can still
  hold a runner, and Exit with it, until that check gives up.

## 9. Implementation notes

- `launchdeck-core`:
  - `schedule.rs`: the expression types, the parser, and "the next due time
    after T in time zone Z". Pure functions.
  - `scheduler.rs`: the heap, the thread, the messages, missed-time rules.
  - `conditions.rs`: the rules of §5.3 over a `Probe` trait.
  - `jobs.rs`: `Trigger::Schedule` holds the parsed schedule, and a parse
    error is reported at the trigger's line and column.
- `launchdeck-platform-win`: the `Probe` (`GetSystemPowerStatus`,
  `GetLastInputInfo`, the TCP check), and the tray's hidden window passing on
  resume and clock changes.
- `apps/launchdeck`: starts the scheduler at start (nothing is due at the
  moment a plan is made), stops it on Exit, and hands what fires to the runner pool
  ([runner.md](runner.md)).
- New dependency: `jiff` 1.1 in `launchdeck-core` (ADR-029, accepted).

## 10. Open questions

ROADMAP questions 27–32, all answered by the owner on 2026-12-17: the
proposed answer each time.

27. `every`: counted from local midnight (proposed), or from when the agent
    started? And is one minute the right minimum?
28. `monthly 31` in a shorter month: skip that month (proposed), or run on
    its last day?
29. Daylight saving: a missing time runs when the clocks go forward, a
    repeated time runs once (proposed)?
30. Catch-up across a restart waits for the run history (proposed), or gets
    its own small state file now?
31. `network_name`: build it now (it needs Windows' network list, a COM
    interface), or refuse it at load until a later item (proposed)?
32. The scheduler's longest sleep: one hour (proposed), or no limit?
33. `every` with a day or more (`every 1d`, `every 2d`): refused at load for
    now. Open: keep refusing, or count whole days from a fixed date?

## What is implemented (2026-12-17)

Built in FEAT-0023 and covered by tests: every schedule form and the cron
parser, due times across daylight saving, month ends and time zones, the plan
and its heap, missed times after a sleep (`once`, 10 s apart, and `skip`),
pausing, re-planning on a clock notice, the scheduler thread, and the four
conditions. `network_name` was refused at load until FEAT-0035 built it
(2026-12-22).

Seen in the running agent on a scratch data folder: jobs due every minute
fired on the minute, 7 to 15 ms late, and a false `path_exists` was logged as
`skipped` with its reason.

Since FEAT-0024 a fired trigger becomes a run ([runner.md](runner.md)). Since FEAT-0025 `skipped` is a run record and catch-up works after the PC was off
([history.md](history.md)). Not checked in the running agent: Pause All, a real
sleep and resume, a real clock or time-zone change, `host_reachable` against
a real host, `idle_for`, and battery power.
