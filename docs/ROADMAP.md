# Launch Deck — Roadmap & Plan

> Status: Draft v0.1 · 2026-12-13 · See [PROPOSAL.md](PROPOSAL.md) and [DESIGN.md](DESIGN.md)
> Durations assume one developer working part-time. They are rough estimates, not commitments.

## Milestones

### M0 — Foundation and platform spikes (≈ 1–2 weeks)
*Goal: a portable exe with a tray icon, and the risky Windows questions answered before anything is built on them.*

- [ ] Cargo workspace skeleton (`launchdeck-core`, `launchdeck-platform-win`, `launchdeck-log` and `apps/launchdeck`).
- [ ] Portable data-folder resolution with the writability probe; a clear error and exit when it isn't writable (no fallback).
- [ ] Logging by category, and a crash report on panic, with redaction.
- [ ] Command line: `--data-dir`, `--agent`, `--version`, `--help`, and `--self-test`.
- [ ] Tray icon with Open Settings (placeholder), Pause all, Exit; single instance.
- [ ] Spike 1: VeraCrypt mount/dismount from a non-elevated process ([DESIGN §5.6](DESIGN.md#56-prototype-spikes-m0-all--spike)).
- [ ] Spike 2: exposure of the `/p` password in VeraCrypt's command line.
- [ ] Spike 3: `WNetAddConnection2W` with saved Credential Manager credentials.
- [ ] Spike 4: `notify` reliability on an SMB share.
- [ ] Spike 5: low-level mouse hook and `SendInput` across DPI and monitors, and against an elevated window.
- [ ] Spike 6: tray-balloon notifications without an AppUserModelID on Windows 11 and 10.

**Exit criteria:** the agent idles in the tray at < 15 MB and ~0 % CPU; `--self-test` passes; the gate is green; every spike's finding is recorded as an ADR in [DECISIONS.md](DECISIONS.md), and spike 1 has settled whether mounts need admin rights (and, if so, proven the mount-helper task) and which VeraCrypt versions still mount TrueCrypt volumes (decided Q2, Q3).

### M1 — Job engine, vault, secure mounts, script macros, supervisor (≈ 4–5 weeks)
- [ ] Job model, `jobs.toml` loading with validation and helpful errors; dependency graph with cycle detection.
- [ ] Scheduler: timer heap, schedule types and cron, conditions, missed-schedule catch-up, re-plan after resume and clock changes.
- [ ] Runner pool and the retry policy (3 scheduled / 5 real-time, per-slot counting, retryable vs final failures).
- [ ] Run history in `state\launchdeck.db`.
- [ ] Vault: format, Argon2id + XChaCha20-Poly1305, create/unlock/lock/change password, recovery key, `.bak`, auto-lock; a minimal unlock window.
- [ ] Mount jobs: VeraCrypt mount/dismount (idempotent), network share connect/disconnect; dismount on exit.
- [ ] Script macros: every runtime in DESIGN §9.1, interpreter resolution, Job Objects, timeouts, captured output.
- [ ] Startup sequence with the startup journal; **Start with Windows**.
- [ ] Supervisor: heartbeat, crash and hang restart with backoff, resume from the journal, safe mode.
- [ ] Daily error digest and per-job failure notifications.
- [ ] Secret-leak test; perf-smoke tool and budgets in CI.

**Exit criteria** (proposed and approved by the owner on 2026-12-15):
1. A `jobs.toml` with a mount, a share, a script and dependencies between them loads; a broken one fails with an error naming the file, line and column.
2. Retries follow DESIGN §4.4 (3 scheduled and startup, 5 real time, 0 manual and hotkey, counted per slot), and every run is recorded in run history.
3. The vault can be created, unlocked, locked and given a new password (the password change is met by the `launchdeck-vault` test in M1 and exercised in the app in M3, question 68); a wrong password gets a backoff; an interrupted save recovers from `.bak`; "unlock on this PC" works.
4. The secret-leak test passes in CI: no test password appears in any file, log, crash report or output.
5. At startup a test container mounts through installed VeraCrypt 1.25.9 with no prompt, on T: or U: only; a share connects through its saved credential; both are undone on exit.
6. Killing the agent mid-startup makes the supervisor restart it and resume without mounting anything twice; three crashes in two minutes give safe mode.
7. **Start with Windows** writes the Run value and removes it when switched off.
8. Idle with 10 jobs and the vault unlocked, the agent stays under 20 MB and 0.2 % CPU with no wake-ups except the 5 s heartbeat, checked by the perf-smoke tool in CI.
9. The gate is green, and each item has been exercised in the running app on a scratch data folder.

### M2 — Sync engine (≈ 4–6 weeks)
- [ ] Planner: scan, filters, change detection (metadata, metadata+hash, hash), rename detection.
- [ ] State database per job.
- [ ] Mirror, Contribute and Backup modes; one source to many targets.
- [ ] Safety: target identity marker, empty-source guard, mass-deletion guard, versions folder with retention, atomic writes, `.ldtmp` clean-up, dry run.
- [ ] Locked files, long paths, illegal names, FAT timestamp tolerance.
- [ ] Real-time trigger: `notify` watchers, debouncing, overflow → full pass, polling verification for shares (per spike 4).
- [ ] Bandwidth limit, pause on battery.
- [ ] Sync test matrix and property tests (DESIGN §18).

### M3 — Settings app (≈ 3–4 weeks)
- [ ] `LaunchDeck.exe --settings` (egui) and the named-pipe IPC.
- [ ] Dashboard, Jobs (with templates), Sync (plan preview, versions browser, restore), Vault, Mounts & Shares pages.
- [ ] Script macro editor with Test run and live output.
- [ ] History and Logs pages; Startup & Recovery; Notifications.
- [ ] Confirmations for every destructive action.
- [ ] Import from FreeFileSync: `.ffs_batch` files become sync jobs, reviewed and disabled (FEAT-0016).

### M4 — Two-way sync, input macros, keep-awake (≈ 3–4 weeks)
- [ ] Two-way sync with the state DB, conflict detection and every conflict policy; conflicts page.
- [ ] Input macro recorder, review table, Test, Pick; playback options, stop hotkey, monitor-layout check, UIPI warning.
- [ ] Keep-awake, jiggle and auto-click modes with their schedules.
- [ ] Global hotkeys (run job, stop macros, panic dismount, pause all).
- [ ] `--run` and `--dismount-all` command-line control.

### M5 — Polish → v1.0 (≈ 3 weeks)
- [ ] Opt-in block-level delta for large files (DESIGN §8.7), with its own test matrix.
- [ ] Settings export/import (`.ldpack`), imported jobs disabled until reviewed.
- [ ] Updater: manifest, SHA-256 + minisign, apply through the supervisor, rollback.
- [ ] Suggested extras, top priority first: conditions UI, portable path tokens UI, panic dismount, history CSV export, job templates.
- [ ] Docs: user guide with recipes ("mount and back up", "mirror to NAS nightly"), third-party notices.
- [ ] Signed release build and update manifest.

### Later (post-1.0, unordered)
- A Windows service companion for jobs that must run before logon.
- Volume Shadow Copy for locked files (needs elevation).
- Per-format merge for two-way text conflicts.
- Typed "send keys" steps in input macros (Q8) — never a keyboard recorder.
- A cloud-API target (only if a real need appears).

## Suggested build order inside M1

```
jobs.toml ─► Job model ─► Scheduler (one `schedule` trigger) ─► Runner ─► `macro.script` (cmd /c echo) ─► Run history
                                                                              │
                                    Vault ─► mount job (VeraCrypt) ◄──────────┘  then dependencies, retries, startup journal, supervisor
```

Get **one** scheduled `cmd /c echo` job running end to end, with its run recorded in history, before adding any other job kind.

## Open questions

Questions 1–13 are answered (owner, 2026-12-13); each answer is written into
the document it changes. Question 14 is open. A new question goes
at the end of this list, numbered on, and is never answered in code.

1. ~~**Unattended unlock vs portability.**~~ Answered: **unlock without asking** is the default — the vault key is wrapped with DPAPI per PC and Windows user; the master password is asked once on each new PC ([DESIGN §6.2](DESIGN.md#62-unlocking--decided-q1), ADR-016).
2. ~~**Elevation for mounting.**~~ Answered: if spike 1 shows VeraCrypt needs admin rights, mounts run **elevated without user intervention** — the user approves an on-demand Task Scheduler task once, and an elevated helper performs each mount with no prompt ([DESIGN §5.3](DESIGN.md#53-encrypted-containers-veracrypt), ADR-020, superseding ADR-017). **Changed 2026-12-15 (owner, ADR-023):** spike 1 showed installed VeraCrypt mounts unelevated with no prompt, and the helper task to be a silent elevation route, so mounts use installed VeraCrypt and no task exists.
3. ~~**TrueCrypt.**~~ Answered: supported **only through an older VeraCrypt the user points at** (one that still has TrueCrypt mode), checked by version, with a warning about missing security fixes ([DESIGN §5.3](DESIGN.md#53-encrypted-containers-veracrypt), ADR-008 amended).
4. ~~**Missed schedules.**~~ Answered: run **once** after the startup sequence, staggered, configurable per job (`catch_up = "once" | "skip"`) ([DESIGN §4.2](DESIGN.md#42-triggers)).
5. ~~**Two-way conflict default.**~~ Answered: **keep both** ([DESIGN §8.5](DESIGN.md#85-two-way-conflicts)).
6. ~~**Where deleted files go.**~~ Answered: the **versions folder on every target**, kept 30 days; never the Recycle Bin ([DESIGN §8.4](DESIGN.md#84-transfer-and-safety)).
7. ~~**Anti-idle default.**~~ Answered: **keep-awake** by default; jiggle and auto-click as options ([DESIGN §9.3](DESIGN.md#93-keep-awake-and-anti-idle)).
8. ~~**Keyboard macros.**~~ Answered: **out of v1**; later, typed "send keys" steps only, never a keyboard recorder ([PROPOSAL §4](PROPOSAL.md#4-non-goals-v1), ADR-014).
9. ~~**Portable runtimes.**~~ Answered: **yes** — `LaunchDeckData\runtimes\` is searched after the job's own path and before `PATH`; read-only, nothing downloaded ([DESIGN §9.1](DESIGN.md#91-script-macros)).
10. ~~**Windows 10.**~~ Answered: **Windows 10 22H2 and Windows 11** are both supported in v1 ([PROPOSAL §5](PROPOSAL.md#5-target-platform), ADR-019).
11. ~~**Distribution and hosting.**~~ Answered: **the same setup as the sibling projects** — Forgejo `origin` with version authority, a GitHub mirror, CI on this machine, releases from `main`, SHA-256 + minisign, no code-signing certificate for now ([DESIGN §16](DESIGN.md#16-updater-m5), ADR-018).
12. ~~**Language.**~~ Answered: **English only**; no locale files or translation keys.
13. ~~**Digest timing.**~~ Answered: **at start and daily at 09:00**, as designed ([DESIGN §13.3](DESIGN.md#133-the-daily-error-digest)).
14. **When do releases start?** The pipelines can publish from the first `feat:` on `main` once M0's workspace exists (the sibling projects released 0.1.0 at the end of their first phase), or only from M5, when the updater exists to use them (the plan so far). Until the owner decides, publishing stays off: the Forgejo repository variable `LD_RELEASES` turns it on ([CI-CD.md](CI-CD.md#releases), ADR-021).
15. ~~**Installed VeraCrypt vs. TrueCrypt volumes and portable VeraCrypt.**~~ Answered 2026-12-15 (owner): **install VeraCrypt 1.25.9**, the last version with TrueCrypt mode, and point every mount at it: unattended mounts and `/tc` volumes both work, at the cost of the security fixes after 1.25.9. Portable copies of other versions can't run beside it. Converting the TrueCrypt volumes later and moving to the current VeraCrypt stays the recommended path ([DESIGN §5.3](DESIGN.md#53-encrypted-containers-veracrypt), ADR-023).
16. ~~**Wrong-password backoff: cap and restarts.**~~ Answered 2026-12-16 (owner): as proposed. DESIGN §6.2 says three tries, then 30 s, doubling. Proposed: cap the wait at 15 minutes; keep the count in the agent's memory, so a restart resets it. An offline attacker isn't slowed by the backoff anyway, only by Argon2id ([docs/specs/vault.md §4.7](specs/vault.md#47-wrong-passwords)).
17. ~~**How the recovery key is shown.**~~ Answered 2026-12-16 (owner): as proposed. Proposed: offered when the vault is created and on the Vault page; shown once as 52 characters in groups of four (Crockford base32, 32 random bytes), with "print or write this down; it won't be shown again" and a box to tick before continuing; never copied to the clipboard automatically.
18. ~~**Recovery unlock forces a new master password.**~~ Answered 2026-12-16 (owner): as proposed. Proposed: yes. Using the recovery key means the master password is lost, so the same unlock sets a new one before anything else works. The recovery key keeps working afterwards until it's replaced.
19. ~~**Creating a vault and adding a container entry in M1, before the settings app.**~~ Answered 2026-12-16 (owner): as proposed. A secret can't go on a command line. Proposed: the agent's unlock window (FEAT-0020) also creates a vault when there's none, and `LaunchDeck.exe --vault-add` opens a small window that adds one entry (container or generic secret) through the agent. Both are replaced by the Vault page in M3. Alternative: a console prompt behind a flag, which hides typing less reliably and needs a console.
20. ~~**What unlocks the vault again after it locks, on a PC that unlocks without asking.**~~ Answered 2026-12-16 (owner): a lock the agent made by itself (sleep, Windows lock, idle) re-unlocks silently with this PC's saved key on resume or sign-in; a **Lock Vault** from the tray stays locked until the user chooses **Unlock Vault** and types the master password ([DESIGN §6.2](DESIGN.md#62-unlocking--decided-q1)).
21. ~~**What "idle" means for auto-lock.**~~ Answered 2026-12-16 (owner): no keyboard or mouse input (Windows' last-input time), checked by one timer set for the due time, never by polling.
22. ~~**When the unlock or create-vault window appears.**~~ Answered 2026-12-16 (owner): at start only when a job in `jobs.toml` uses a vault entry (`vault_entry` or `secret_env`); otherwise the tray offers **Create Vault…** or **Unlock Vault…**. `--vault-add` becomes its own item (FEAT-0033), reached by a hand-over to the running agent, so no secret crosses processes.
23. ~~**Whether `ask_at_logon` asks at start when no job uses the vault.**~~ Answered 2026-12-16 (owner): yes, it always asks at start; Q22's "only when needed" applies to `this_pc` and `ask_when_needed`.
24. ~~**What happens to this PC's saved key after switching to an ask mode.**~~ Answered 2026-12-16 (owner): it stays on disk, unused while an ask mode is set.
25. ~~**How the user picks a theme for the vault windows and the tray menu, and how the menu goes dark.**~~ Answered 2026-12-16 (owner): Dark, Light or System, **dark by default**, set as `[ui] theme` in `config.toml` (the agent never writes the file; the settings app gets a dropdown in M3). The menu is owner-drawn with documented calls only, not the undocumented `uxtheme` exports (ADR-032, FEAT-0034).
26. **May a program a script leaves running outlive the script?** **Answered 2026-12-18 (owner): yes, with `detach = true` on the job**; the default stays that it is stopped with the script (docs/specs/scripts.md §4.7, ADR-034). For mounts the rider is answered too: VeraCrypt leaves no process behind (docs/specs/mounts.md). As asked: A script macro that starts an app and returns (`start notepad`, a launcher batch file) is an obvious use. Today every child runs in a Job Object that is ended when the script exits, so whatever it left running is stopped with it ([DESIGN §9.1](DESIGN.md#91-script-macros), FEAT-0022). Proposed: keep that as the default, and add a per-job `detach = true` that starts the program outside the run (no output capture, no timeout, and it survives the agent), in FEAT-0028. Alternative: keep each run's job open until the agent exits, so left-over programs live as long as the agent; they would still die with it, and their output pipes would have to be abandoned. The same applies to mounts: if the user's VeraCrypt starts its background task from the mount call, ending the job would stop it (to check in FEAT-0026).
27. ~~**`every <duration>`: counted from what?**~~ Answered 2026-12-17 (owner): as proposed. Proposed: from local midnight, so `every 15m` is due at :00, :15, :30 and :45 whenever the agent started, and a restart doesn't move it; the minimum is one minute. Alternative: from the agent's start, which drifts with every restart ([docs/specs/scheduler.md §4.2](specs/scheduler.md#42-every-decided-question-27), FEAT-0023).
28. ~~**`monthly 31` in a shorter month.**~~ Answered 2026-12-17 (owner): as proposed. Proposed: that month is skipped, as cron does, and `monthly last` means the last day of every month. Alternative: run on the month's last day instead ([§4.4](specs/scheduler.md#44-month-ends-decided-question-28)).
29. ~~**Schedules across daylight saving.**~~ Answered 2026-12-17 (owner): as proposed. Proposed: a clock time that doesn't exist that day is due at the moment the clocks go forward, and one that happens twice is due the first time only, so a `daily` job runs exactly once every day ([§4.5](specs/scheduler.md#45-daylight-saving-time-decided-question-29)).
30. ~~**Catch-up across a restart needs each job's last run time.**~~ Answered 2026-12-17 (owner): as proposed. Proposed: take it from the run history, so catch-up after the PC was *off* arrives with FEAT-0025, and until then only a sleep is caught up. Alternative: a small state file of its own now, replaced later ([§5.2](specs/scheduler.md#52-missed-times-decided-q4-and-question-30)).
31. ~~**The `network_name` condition.**~~ Answered 2026-12-17 (owner): as proposed. `jobs.toml` accepts it today, and nothing checks it. Building it needs Windows' network list (a COM interface). Proposed: refuse it at load, naming FEAT-0035, until it is built, as the later triggers are refused. Alternative: build it in FEAT-0023 ([§5.3](specs/scheduler.md#53-conditions)).
32. ~~**The scheduler's longest sleep.**~~ Answered 2026-12-17 (owner): as proposed. It wakes for the next due time, and for resume and clock-change notices from Windows. Proposed: also at least once an hour, as a guard against a notice that never came; that is the only wake-up when nothing is due. Alternative: no limit ([§6](specs/scheduler.md#6-scheduling-threads-and-idle-cost)).
33. **`every` with a day or more.** `every` counts from local midnight (question 27), so `every 2d` would be due at every midnight, and `every 1d` twice on the 25-hour day. For now such an interval is **refused at load**, with a message pointing at `daily at 00:00`. Open: keep refusing it (proposed), or count whole days from a fixed date so `every 2d` means every second day ([docs/specs/scheduler.md §4.2](specs/scheduler.md#42-every-decided-question-27), FEAT-0023).
34. **A dependency that hasn't run in this session.** **Answered 2026-12-18 (owner): as proposed.** The dependent run is recorded as `blocked` at once, naming the dependency; a dependency that is running, queued or waiting to retry is waited for. Launch Deck never starts a dependency itself. Until the run history exists (FEAT-0025), "latest run" means since Launch Deck started ([docs/specs/runner.md §4.2](specs/runner.md#42-the-dependency-gate-decided-question-34)).
35. **A trigger fires while the job's earlier run is still going.** **Answered 2026-12-18 (owner): as proposed.** The new trigger is dropped and logged; a job never runs twice at once. Pending retries, which aren't running, are still replaced by a newer trigger (DESIGN §4.4).
36. **Are the retry counts settings?** DESIGN §10.3 showed `scheduled_attempts` and `realtime_attempts` in `config.toml`, against the jobs spec and the rules. **Answered 2026-12-18 (owner): fixed counts.** `[retry]` holds only the two delays; DESIGN §10.3 is corrected.
37. **Is a script's timeout retried?** **Answered 2026-12-18 (owner): yes**, like a non-zero exit.
38. **Which outcomes count as success and failure for a dependency and an `after` trigger?** **Answered 2026-12-18 (owner): as proposed.** `success` and `warning` satisfy a dependency and fire `after = success`; a failure for good and a guard stop fire `after = failure`; skipped, blocked and cancelled runs fire no `after` trigger, not even `any`.
39. **How is a manual run started in M1?** `--run` needs the IPC pipe, which comes later. **Answered 2026-12-18 (owner): the tray's Run Job menu, as its own item** (FEAT-0036), right after FEAT-0024.
40. **After a restart, does a dependency's run from before it count?** **Answered 2026-12-18 (owner): no.** The dependency gate looks only at runs since Launch Deck started; a mount that succeeded before a restart may be gone. The run history serves catch-up and the record ([specs/history.md §6.3](specs/history.md)).
41. **How long is a script's output kept in the history?** A job run every minute could store 8 GB in 90 days. **Answered 2026-12-18 (owner):** with its row for a failure, a warning or a guard stop; 7 days for the rest, after which the output is emptied and the row stays.
42. **A run cut off by a crash or a kill.** **Answered 2026-12-18 (owner):** at the next start it is recorded as a `failure`, "Launch Deck stopped before this run ended", so the digest shows it. It is not retried.
43. **A damaged database, or one from a newer Launch Deck.** **Answered 2026-12-18 (owner):** a damaged one is renamed `launchdeck.db.damaged-<date>` and a new one started, said in the error log; a newer one is never touched, and the agent says so and exits.
44. **Who writes the run records?** **Answered 2026-12-18 (owner): a `history` thread** fed over a bounded channel (ADR-033), so a slow disk never delays a schedule.
45. **Which events are rows in the history?** **Answered 2026-12-18 (owner): only runs** — every attempt, and skipped, blocked and cancelled runs. A trigger dropped because the job was still running, and retries dropped by a newer trigger, stay log lines.
46. **Catch-up after the PC was off** (question 30): **Answered 2026-12-18 (owner): built in FEAT-0025**, not as its own item.
47. **A mount job is due and the vault is locked.** **Answered 2026-12-18 (owner):** the job waits while Launch Deck is unlocking the vault or its unlock window is open, and runs when it is unlocked. Launch Deck asks for the unlock itself, unless the vault was locked from the tray. If the vault stays locked, the run is `blocked`, "the vault is locked", and is not retried ([specs/mounts.md §4.3](specs/mounts.md)).
48. **Which volumes does Exit dismount?** **Answered 2026-12-18 (owner): every VeraCrypt volume on the PC**, including ones mounted by hand, when `dismount_on_exit` is on. Never forced: a volume with open files stays mounted and is named in the error log ([specs/mounts.md §4.7](specs/mounts.md)).
49. **The container password's copies in Launch Deck's own memory.** `/p` puts the password on VeraCrypt's command line for the whole run (ADR-024, accepted). To get it there, the child-process helper hands it to Rust's `std::process::Command`, which keeps one plain copy and builds a second as the command line; both are freed, not wiped, when VeraCrypt has started. The same holds for a vault value a script gets in its environment. So after a mount the password can linger in the agent's freed memory, where a memory dump could find it (nothing else reads it; a same-user process can read VeraCrypt's command line anyway while it runs). **Options:** (a) the helper builds the command line and the environment block itself in buffers it wipes, and calls `CreateProcessW` directly: about a day's work in the one place every child starts from, so it needs its own item and tests; (b) accept it and write it into ADR-024, since keyfile containers aren't affected. **Open** (raised 2026-12-18 by FEAT-0026's review); until answered the copies exist and ADR-024 says so.
50. **Which share connections does Exit disconnect?** **Answered 2026-12-18 (owner): only the ones Launch Deck's share jobs connected since it started**, under the same switch as the volumes (`[general] dismount_on_exit`). A share that was already connected, or that the user connected by hand, stays; nothing is forced (docs/specs/shares.md §4.6). Unlike question 48, where every VeraCrypt volume goes.
51. **A share job runs and Windows has no saved credential for the server.** **Answered 2026-12-18 (owner): connect anyway** and let Windows decide (ADR-006); it tries the user's own Windows logon. A rejection is not retried, so a run makes at most one failed logon on the server, and the message says to save a credential for it (docs/specs/shares.md §4.4). Checking Credential Manager first was turned down: it would refuse servers that accept the Windows account.
52. **A share job whose credential keeps being rejected.** A rejection isn't retried within a run (question 51), but a share job on a schedule makes one refused logon at every scheduled time: every minute at worst, which is enough to lock the account on a NAS or a domain. **Options:** (a) after a rejection, hold that job (`blocked`, "the credential was rejected at …") until Launch Deck restarts, `jobs.toml` changes, or the job is run by hand; (b) leave it: one attempt per scheduled time, as now. **Open** (raised 2026-12-18 by FEAT-0027's review); until answered it is (b).
53. **A script needs vault values and the vault is locked.** **Answered 2026-12-18 (owner): as for mounts (question 47).** The run waits while the vault is being unlocked, asks once itself unless it was locked from the tray, and is `blocked`, not retried, if it stays locked (docs/specs/scripts.md §4.5).
54. **`run_as_admin` together with `env` or `secret_env`.** Windows starts an elevated program with no way to add to its environment or read its output, and Launch Deck can't stop it. **Answered 2026-12-18 (owner): refuse the combination in `jobs.toml`.** An elevated run has no output capture, and at its timeout it is recorded as failed and left running (docs/specs/scripts.md §4.6).
55. **Exit while a run-as-admin job's UAC prompt is open.** Windows doesn't return from the call until the prompt is answered and gives no way to withdraw it, so today Exit waits for the answer, and a Yes still starts the program (docs/specs/scripts.md §4.6). The alternative is to make the call on a thread of its own and let Exit abandon it: Launch Deck would exit at once, the prompt would stay on screen, and a Yes would start the program with nobody recording it. Which is wanted? Open.
56. **Do `at_startup` jobs run at every start, or only when Windows starts Launch Deck at logon?** **Answered 2026-12-19 (owner): every start.** A start by hand runs them too; after a crash only the jobs not yet done run again (docs/specs/startup.md §4.3).
57. **Logoff and shutdown.** **Answered 2026-12-19 (owner): they do what Exit does**: every VeraCrypt volume is dismounted, never forced, and Launch Deck's own shares disconnected, under the same `[general] dismount_on_exit` switch (docs/specs/startup.md §4.4).
58. **Which `Run` value may a copy with Start with Windows off delete?** **Answered 2026-12-19 (owner): only its own**: one that starts this copy's exe, or an exe that no longer exists. Another copy's value is left alone (docs/specs/startup.md §4.1).
59. **A startup job waiting for the vault holds back every catch-up run.** The catch-up runs for missed schedules begin when the last startup job has ended (DESIGN §12.1). A startup mount that waits because the vault's window is open keeps them all waiting, including those of jobs that need no vault. Should catch-up runs of jobs that don't depend on a waiting startup job begin anyway, or after a time limit? Open.
60. **How does the supervisor hear the agent before the IPC pipe exists?** **Answered 2026-12-19 (owner): its own small pipe.** The supervisor makes a private one-time pipe and hands its name to the agent; it carries only "alive", "stopping on purpose" and "leave safe mode". The later IPC pipe stays separate (docs/specs/supervisor.md §4.2, ADR-036).
61. **What does safe mode offer before the settings app?** **Answered 2026-12-19 (owner): a notice and Leave Safe Mode.** A balloon names the jobs that were running; the tray menu has Leave Safe Mode. Disabling a job is done in `jobs.toml` until the settings app (docs/specs/supervisor.md §4.4).
62. **When does safe mode end by itself?** **Answered 2026-12-19 (owner): only when told.** It lasts until Leave Safe Mode, or an Exit and a new start, a logon included; nothing ends it on its own (docs/specs/supervisor.md §4.4).
63. **How does safe mode show in the tray?** **Answered 2026-12-19 (owner): a badge drawn in code** on the app icon, plus the tooltip and a disabled first menu line (docs/specs/supervisor.md §4.5).
64. **What clears the tray's "error since you last looked" state before the settings app?** **Answered 2026-12-19 (owner): Open Settings.** Its placeholder box lists the failures since the user last looked, then clears the state (docs/specs/notifications.md §4.4).
65. **What does a click on a digest or failure toast open before the settings app?** **Answered 2026-12-19 (owner): the same failures box** as Open Settings, which clears the error state too (docs/specs/notifications.md §4.5).
66. **How are per-job failure notices limited?** **Answered 2026-12-19 (owner): one per job per hour.** Failures within the hour are counted into that job's next notice and the digest (docs/specs/notifications.md §4.3).
67. **How does the tray show "error since you last looked"?** **Answered 2026-12-19 (owner): a red badge drawn in code in the upper-right corner**, beside safe mode's, and the tooltip names it (docs/specs/notifications.md §4.4).
68. ~~**Changing the master password before the settings app.**~~ Answered 2026-12-22 (owner): **(a)**, the library test counts for M1, and the change is exercised in the app with the Vault page (M3). M1's exit criterion 3 says the vault can be "given a new password", and criterion 9 asks for each item to be exercised in the running app. The change (with the re-wrap) exists and is tested in `launchdeck-vault`, but nothing in the app can do it until the Vault page (M3). Open since the M1 exit review of 2026-12-22. The choices: (a) count the library test for M1 and exercise it in the app in M3; (b) add a small **Change Master Password…** window in M1, like the unlock and add windows; (c) reword the criterion. Not answered in code.
