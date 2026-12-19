# Spec — The supervisor, the heartbeat and safe mode

**Status:** Accepted (owner, 2026-12-19: questions 60–63) · **Milestone:** M1 · **Item:** FEAT-0030
**Design:** [DESIGN §3](../DESIGN.md#3-process-threads-and-command-line) · [§12.2](../DESIGN.md#122-supervisor) · [§12.3](../DESIGN.md#123-resuming-and-safe-mode) · ADR-002 · ADR-011 · ADR-036

## 1. Purpose

Launch Deck holds the user's containers open and runs their jobs, so it
must not quietly disappear. `LaunchDeck.exe` with no mode is a small
supervisor: it starts the agent, hears a heartbeat from its UI thread, and
starts it again after a crash or a hang. A crash loop ends in safe mode,
where nothing runs unless the user starts it, instead of in more restarts.

## 2. User stories

- Launch Deck crashes in the middle of my startup sequence; a second later
  it is back, and it finishes the sequence without mounting anything twice.
- Its tray froze; half a minute later it is back, with a crash report.
- A job makes it crash every time; after the third crash it stays up in
  safe mode, tells me which job was running, and runs nothing by itself
  until I choose **Leave Safe Mode**.
- I exit from the tray and Launch Deck stays gone.

## 3. Surfaces

- The command line: no mode (the supervisor), `--autostart`, `--safe-mode`,
  and two options only the supervisor gives the agent, `--heartbeat <pipe>`
  and `--restarted`.
- `config.toml`: `[recovery] max_restarts`, `crash_window`, `hang_timeout`.
- The tray: safe mode's badge, tooltip, menu lines, and two balloons.
- `logs\supervisor.log`, `crash\`.

## 4. Behaviour

### 4.1 Roles

| Run | What it is |
|---|---|
| `LaunchDeck.exe` | The supervisor. It holds the single-instance mutex, so a second launch hands over to the agent and exits. |
| `LaunchDeck.exe --autostart` | The supervisor, after the start delay ([startup.md §4.2](startup.md)). |
| `LaunchDeck.exe --safe-mode` | The supervisor, whose first agent starts in safe mode. |
| `LaunchDeck.exe --agent` | The agent alone, with nothing to restart it: for debugging, so a panic or a debugger isn't cut short by a restart. It claims the mutex itself. |
| `--agent --heartbeat <pipe> [--safe-mode] [--restarted]` | The agent as the supervisor starts it. It doesn't claim the mutex. |

The supervisor does nothing else: no tray icon, no window (but the message
box of §4.6), no job, no vault, no network. It writes `supervisor.log`, and
crash reports for crashes the agent couldn't report itself.

### 4.2 Starting and hearing the agent

1. The supervisor makes a pipe with a random name, current-user-only access,
   local clients only and one instance (`\\.\pipe\LaunchDeck-heartbeat-<32 hex>`),
   whose handle no child inherits.
2. It starts `LaunchDeck.exe --agent --heartbeat <pipe>` (and `--data-dir`
   with the whole path, when it was given one). The agent is in no Job
   Object: if the supervisor is ended, the agent runs on, unsupervised, and
   says so in its log (§4.4).
3. The agent opens the pipe first of all. Its UI thread writes one byte
   every 5 s from a timer, including while its menu or a message box is
   open. Only the process the supervisor started is read; any other client
   is disconnected.
4. What the agent writes:

| Byte | Meaning |
|---|---|
| `.` | Alive. Any byte this version doesn't know counts as this. |
| `S` | Ending on purpose: Exit, the end of the Windows session, or a start that failed with an error the agent showed. However long it then takes (dismounting) and whatever its exit code, it isn't a crash. |
| `R` | Leave Safe Mode: start a normal agent in its place, now. |

### 4.3 Crashes, hangs and restarts (ADR-011)

| What the supervisor sees | It is |
|---|---|
| `S`, then the process ends | a clean end: the supervisor ends too, with the agent's exit code |
| the process ends with code 0 | a clean end |
| the process ends with any other code, without `S` | a crash |
| no byte for `hang_timeout` (30 s), the process still there | a hang: the supervisor ends the process |

After a crash or a hang:

1. A crash report is written, unless the exit code is 101: that is a panic,
   and the agent wrote its own, with the backtrace. The supervisor's report
   names the exit code or the hang and holds the agent's last 200 log lines
   (activity and scheduler, merged by time, already redacted). No minidump.
2. If this is the `max_restarts`th crash (3) within `crash_window` (2 min),
   the next agent starts in safe mode. Otherwise a normal one.
3. The start waits 1 s, 2 s, 5 s, 10 s, then 30 s for each crash in a row
   after that. An agent that ran for a whole crash window resets the row.
4. The new agent is a normal start in the same logon, so it goes on with
   the startup sequence from the journal: done jobs aren't run again, and a
   mount that was in progress finds its volume mounted
   ([startup.md §4.3](startup.md)).
5. If safe mode itself crashes `max_restarts` times within the window, the
   supervisor stops starting it (§4.6).

### 4.4 Safe mode (questions 61, 62)

- No trigger fires: no startup sequence, no schedule, no `after`, no
  catch-up runs. Every enabled job is still in **Run Job** and runs when
  chosen. (Real-time watchers and input macros arrive later and are off in
  safe mode too.)
- The startup journal is left as it is, so the normal agent that follows
  goes on from where the crashing one stopped.
- The scheduled jobs' missed times are still counted while in safe mode,
  and caught up by the normal agent as their `catch_up` says.
- It lasts until the user chooses **Leave Safe Mode**, or exits and starts
  Launch Deck again (a logon starts it again too). Nothing ends it by
  itself. Leave Safe Mode stops the runs, dismounts nothing, and the
  supervisor starts a normal agent at once with a clean crash count.
  Without a supervisor (`--agent --safe-mode`) it simply ends the agent.
- Exit in safe mode is an ordinary Exit.
- Choosing which job to disable waits for the settings app (M3); until then
  the user sets `enabled = false` in `jobs.toml`.

### 4.5 What the user sees

- **The tray in safe mode (question 63):** the app icon with an amber
  badge drawn on it at the small-icon size, the tooltip
  "Launch Deck (safe mode)", and at the top of the menu a disabled line
  **Safe Mode: Only Manual Runs**, then **Leave Safe Mode**. Colour is never
  the only signal.
- **A restart notice**, a tray balloon, at most once in 10 minutes: "Launch
  Deck restarted — It stopped after a problem and was started again.
  Running when it stopped: <jobs>. The crash report is in its crash
  folder."
- **The safe-mode notice**, every time safe mode starts after crashes:
  "Launch Deck is in safe mode — It stopped 3 times within 2m, so nothing
  runs unless you start it. Running when it stopped: <jobs>. Choose Leave
  Safe Mode in the tray menu to start normally."
- The jobs named are those whose runs the last stop cut off, from the run
  history: at most three, each cut in the middle when long, then "and N
  more", so the instructions always fit the balloon.
- A start with `--safe-mode` by hand shows no notice, and neither does a
  restart while in safe mode: the user was told already.
- Clicking a balloon does nothing yet (there is no settings page to open).

### 4.6 Failures of the supervisor itself

| Case | What happens |
|---|---|
| The data folder, `config.toml` or logging fails | The message, as the agent would show it; the supervisor exits |
| The agent can't be started | A message box naming why; the supervisor exits |
| Safe mode keeps crashing | A message box: it isn't started again, and the crash reports are in `<data>\crash`; the supervisor exits |
| The agent can't open the pipe | It shows why and exits; that counts as a crash |
| The supervisor is ended (Task Manager) | The agent's next heartbeat fails; it logs a warning, takes the single-instance mutex the supervisor held (so a new start hands over to it instead of starting a second agent), and runs on without a supervisor |
| The supervisor can't wait on the agent any more | It ends the agent and counts a crash, so no second agent runs beside it |

## 5. Data

`config.toml`:

```toml
[recovery]
max_restarts = 3       # 1 to 100
crash_window = "2m"    # 10 seconds to a day
hang_timeout = "30s"   # 15 seconds to an hour (at least three heartbeats)
```

`[recovery]` refuses a key it doesn't know and a value out of range, naming
it. Crash reports: `crash\<date>-<time>.txt`, UTC, the newest 20 kept
(DESIGN §12.3).

## 6. Scheduling, threads and idle cost

- The supervisor is one thread waiting in `WaitForMultipleObjects` on the
  pipe's read and the agent's process, so it wakes once per heartbeat and
  otherwise not at all.
- Until its icon is up, the agent beats once between the slow steps of its
  start (the run history, the scheduler), so a slow start isn't a hang.
- The agent's heartbeat is a `WM_TIMER` on its UI thread every 5 s: the one
  wake-up the budget allows between due times (DESIGN §15). It writes one
  byte to a pipe the supervisor always reads, so it doesn't block.
- No new thread in the agent.

## 7. Secrets and destructive operations

- The pipe carries the three bytes of §4.2 and nothing else.
- The crash report the supervisor writes holds the agent's log lines, which
  were redacted when written and never held a secret (DESIGN §13.4).
- Killing a hung agent leaves its volumes mounted; the next agent finds
  them mounted ([mounts.md](mounts.md)). Nothing is dismounted by force.

## 8. Failure and offline behaviour

See §4.6.

## 9. Implementation notes

- `launchdeck-supervisor` (no Windows code): `supervise`, `Policy`,
  `Signal`, `wire`, and the `Host`/`Agent` traits; its tests script every
  path with a pretend agent and clock.
- `launchdeck-platform-win::watch`: `Watched` (the pipe and the process),
  `Heartbeat` (the agent's end); `child::start_watched`; `tray`'s heartbeat
  timer, safe mode, `Ui::notify`, `end_heartbeat`.
- `apps/launchdeck/src/supervising.rs`, and `agent` in `main.rs`.

## 10. Open questions

- Two processes write `error.log`: the supervisor's warnings and the
  agent's. Lines don't mix, but a rotation by one leaves the other writing
  to the renamed file until it reopens it.
- A balloon click opening the crash report or the right settings page waits
  for the settings app.
- An agent that can't open the pipe shows why in a message box; with nobody
  there to close it (at logon) the supervisor sees a hang after
  `hang_timeout`, not a crash with its own reason.
- After **Leave Safe Mode** (or Exit) the supervisor waits for the agent to
  end however long it takes; an agent that froze while stopping would keep
  it waiting, holding the mutex.
- A second launch while the supervisor waits to start the agent again finds
  no agent window to bring forward, and exits without a word.

## What is implemented (2026-12-19)

All of §4 and §5.
