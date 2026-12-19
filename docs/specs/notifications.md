# Spec — The daily error digest, failure notices and the tray's error state

**Status:** Accepted (owner, 2026-12-19: questions 64–67) · **Milestone:** M1 · **Item:** FEAT-0031
**Design:** [DESIGN §13.3](../DESIGN.md#133-the-daily-error-digest) · [§5.5](../DESIGN.md#55-tray-notifications-and-session-events) · ADR-013 · ADR-028 · ADR-037

## 1. Purpose

Launch Deck runs unattended, so a failure must reach the user without
nagging. Once a day (and at start) one notification lists what failed today
and yesterday, by job type. A job that can't wait a day may ask for a notice
of its own. And because Windows may swallow a notification (Do not disturb,
or a click in the notification centre, which never reaches the app,
ADR-028), the tray icon itself keeps the news until the user has looked.

## 2. User stories

- My nightly backup script failed; in the morning a notification says
  "Yesterday: 1 script failed (Nightly backup ×3 attempts). Today: no
  errors."
- I was presenting with Do not disturb on: no notification, but the tray
  icon carries a red badge until I open Settings, which lists the failures.
- My mount job matters more than a day's wait: with `notify.on_failure`, it
  tells me right away, at most once an hour.

## 3. Surfaces

- `config.toml [notify]`: `digest`, `digest_time`, `on_each_failure`.
- `jobs.toml`: a job's `notify = { on_failure = true }` (exists since
  FEAT-0018).
- The tray: the error badge and tooltip, Open Settings, a click on a toast.
- `state\notify.toml` (ADR-037).

## 4. Behaviour

### 4.1 What counts as a failure

A **failed run** is a run whose last attempt ended `failure` or `stopped`
(a guard stopped it), with no retry still to come. A run that failed and
then succeeded on a retry is recovered and counted nowhere. Skipped,
blocked and cancelled runs are not failures (a blocked run's dependency
reports its own). A run cut off by a crash counts, as question 42 says.

Failures come from the run history at start (the last two days) and, while
the agent runs, from the scheduler as each run ends for good.

### 4.2 The digest

- **When** (`[notify] digest`):

| Value | At start | Daily at `digest_time` |
|---|---|---|
| `on_start_and_daily` (default) | yes | yes |
| `on_start` | yes | no |
| `daily` | no | yes |
| `off` | no | no |

  `digest_time` is a local time, `"HH:MM"`, default `"09:00"` (question 13).
  "At start" is once the tray icon is up; in safe mode too.
- **What:** the failed runs that ended after the last digest shown (none
  shown yet: the last two days) and today or yesterday, local time. They are
  grouped by day, then by job type (mount job, network share, script),
  with each type's job names, and "×N attempts" for a job whose failed runs
  took more than one attempt:
  "Yesterday: 2 scripts failed (Nightly backup ×3 attempts, Clean temp).
  Today: 1 mount job failed (Work volume)."
  A day with no failures reads "no errors"; a yesterday with none is left
  out. At most three names per type, each cut in the middle when long, then
  "and N more".
- **Nothing to report means no notification**, and the last-digest time is
  not moved.
- After it is shown, `state\notify.toml` records the time, so a restart
  doesn't repeat it.
- The daily time is a one-shot timer on the UI thread, armed for the next
  `digest_time`. It is armed again after it fires, after a resume and after
  a clock or time-zone change; when it fires early (the clock moved) it is
  armed for what is left. Nothing else wakes for it.

### 4.3 Per-job failure notices (question 66)

- A job with `notify = { on_failure = true }`, or every job when
  `[notify] on_each_failure = true`, shows a notice when a run fails for
  good: title "<job> failed", text its error (cut to fit), and "N attempts"
  when there were retries.
- **At most one per job per hour.** A failure of that job within the hour
  shows nothing; the next notice says how many more failures there were
  since the last one. Every failure is in the digest either way.
- Windows shows one balloon at a time: a new notice replaces the one that
  is up. Nothing is queued or repeated.

### 4.4 The tray's error state (questions 64, 67)

- Any failed run ending after the user last looked sets it; at start, so
  does any such run of the last 48 hours in the history (the runs the
  digest reads).
- **The look:** a small red badge with a white "×", drawn in code in the
  icon's upper-right corner (safe mode's amber badge is lower right, so both
  can show), and the tooltip adds " (errors since you last looked)".
- **Open Settings clears it.** Until the settings app (M3), Open Settings
  (the menu, a double-click on the icon, a second launch) shows the
  placeholder box with the failures since the user last looked, by day and
  type as in the digest (or "No failures since you last looked."), then
  "The settings app arrives in milestone M3." The time is saved in
  `state\notify.toml`.

### 4.5 Toasts (ADR-028, question 65)

- The icon registers `NOTIFYICON_VERSION_4`.
- **A click on a digest or failure toast** (`NIN_BALLOONUSERCLICK`) opens the
  same box as Open Settings, and so clears the error state. A click on a
  restart or safe-mode notice does nothing yet.
- **Suppressed:** `NIN_BALLOONTIMEOUT` within 0.5 s of `NIN_BALLOONSHOW`
  means Windows didn't show it (Do not disturb and the like). That is
  logged in `activity.log` and the notice is not repeated: the tray's error
  state carries the news.

## 5. Data

`config.toml`:

```toml
[notify]
digest = "on_start_and_daily"   # off | on_start | daily | on_start_and_daily
digest_time = "09:00"           # local time, HH:MM
on_each_failure = false         # a notice for every job's failure, not only those that ask
```

An unknown key, an unknown `digest` value or a time that isn't `HH:MM` is
refused, naming it.

`state\notify.toml` (ADR-037), written whole and atomically (temp file,
then rename) by the UI thread:

```toml
format = 1
last_digest = "2026-12-19T09:00:03Z"   # when a digest was last shown
looked_at = "2026-12-19T10:12:40Z"     # when the user last opened Settings
```

A missing file means neither has happened. A damaged one is logged, set
aside as `notify.toml.bad` and treated as missing; it never stops the agent.

## 6. Scheduling, threads and idle cost

- No new thread. The scheduler thread hands each failed run to the UI
  thread through a bounded list (256; beyond it the oldest are dropped and
  counted, which only shortens a name list) and one wake-up per batch.
- The digest timer fires once a day. The failures kept in memory are the
  last two days', pruned when the digest runs.

## 7. Secrets and destructive operations

Notification texts hold job names, types, counts and a run's error text,
which never holds a secret (DESIGN §13.4). Nothing is deleted.

## 8. Failure and offline behaviour

| Case | What happens |
|---|---|
| The history can't be read at start | Logged; the digest and error state start from the live failures only |
| `state\notify.toml` can't be written | Logged in `error.log`; the next start may repeat a digest |
| Windows suppresses the toast | Logged; the tray's error state stays |

## 9. Implementation notes

- `launchdeck-core::notify`: `FailedRun`, the digest text, the next digest
  time, the notice limit and `notify.toml`; `Db::failed_runs(since)`.
- `launchdeck-platform-win::tray`: `NOTIFYICON_VERSION_4`, the error badge,
  `Ui::set_errors`, `Ui::show_box`, a one-shot digest timer, and
  `UiEvent::{DigestDue, NoticeClicked, NoticeSuppressed}`, and the existing
  `UiEvent::Wake` for the feed.
- `apps/launchdeck/src/notices.rs` on the UI thread; the scheduler's
  `on_event` feeds it.

## 10. Open questions

- The History page (M3) replaces the box, and a click there will filter to
  the runs a toast was about.
- Windows 10 and Focus sessions weren't checked by spike 6.

## What is implemented (2026-12-19)

All of §4 and §5.
