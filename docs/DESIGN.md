# Launch Deck — Design

> Status: Draft v0.1 · 2026-12-13
> Read [PROPOSAL.md](PROPOSAL.md) first for goals and scope.
> Items marked **⚗ SPIKE** are assumptions. They must be proven in a prototype (milestone M0) before anything is built on them.
> The owner answered every open question on 2026-12-13 ([ROADMAP.md](ROADMAP.md#open-questions)); the answers are written into the sections below, marked **✔ Decided (Q<n>)**.

---

## 1. Architecture at a glance

```
┌──────────── LaunchDeck.exe (supervisor, ~2 MB; started at Windows logon if enabled) ───────────┐
│ single-instance mutex · spawns/watches agent · heartbeat · restart with backoff · safe mode    │
└───────────────┬────────────────────────────────────────────────────────────────────────────────┘
                │ spawns `LaunchDeck.exe --agent`, waits on process handle + heartbeat pipe
                ▼
┌──────────────────────────── LaunchDeck.exe --agent (tray-resident) ────────────────────────────┐
│                                                                                                │
│  ┌──────────────┐  due / event  ┌──────────────┐   run request   ┌──────────────────────────┐  │
│  │  Triggers    │ ────────────► │  Scheduler   │ ──────────────► │  Runner                  │  │
│  │ time · file  │               │ timer heap · │                 │ dependency gate → kind:  │  │
│  │ watch · hot- │               │ dependency   │ ◄── result ──── │  mount · sync · macro    │  │
│  │ key · logon  │               │ graph · retry│                 │ (worker threads)         │  │
│  └──────────────┘               └──────┬───────┘                 └────────────┬─────────────┘  │
│                                        │ run records                          │ secrets on     │
│  ┌──────────────┐               ┌──────▼───────┐                 ┌────────────▼─────────────┐  │
│  │ Tray + notif.│ ◄── digest ── │ Run history  │                 │ Vault (unlocked key in   │  │
│  │ (UI thread)  │               │ + state DB   │                 │ memory, zeroized on lock)│  │
│  └──────────────┘               └──────────────┘                 └──────────────────────────┘  │
│         ▲                                                                                      │
│         └──────────── IPC (named pipe) ──────────────────────────────┐                         │
└──────────────────────────────────────────────────────────────────────┼─────────────────────────┘
                                                                       │
                                    ┌──────────────────────────────────┴───────┐
                                    │ LaunchDeck.exe --settings (on demand,    │
                                    │ exits when closed → zero cost when idle) │
                                    └──────────────────────────────────────────┘
```

**Key decisions**

1. **Everything is a job.** A *job* has a *kind* (mount, sync, macro), one or more *triggers*, optional *conditions* and *dependencies*, and a *retry policy*. The startup sequence is just jobs with the `at_startup` trigger and dependencies between them (§4).
2. **Nothing polls when nothing is due.** The scheduler sleeps on a condition variable until the next due time or an event. File watching uses Windows notifications; polling is a named fallback, never the default (§8.6).
3. **The vault is the only place a secret lives at rest**, encrypted under the master password. Network passwords stay in Windows Credential Manager (§5.2, §6).
4. **One exe in three roles**, as in the owner's sibling projects: **supervisor** (default), **agent** (`--agent`), **settings** (`--settings`). The heavy settings UI runs only while it is open (§3).
5. **Sync is safe before it is clever.** Identity markers on targets, a mass-deletion guard, versioned deletes and dry runs come before delta transfer (§8.4).
6. **Portable.** All data under `LaunchDeckData\` beside the exe; no fallback location (§10).

---

## 2. Technology stack (recommendation)

| Concern | Recommendation | Alternatives considered | Why |
|---|---|---|---|
| Win32 / WinRT | `windows` crate | `winapi` (unmaintained) | Credential Manager, `WNetAddConnection2W`, low-level hooks, `SendInput`, `SetThreadExecutionState`, Job Objects, DPAPI. |
| Tray icon and menus | `Shell_NotifyIconW` and a popup menu, through the `windows` crate | `tray-icon` + `muda` | M0 needs the icon's own window (to clean up a dead run's icon without a GUID tied to the exe's path), a hidden top-level window for session and power broadcasts, and balloons (`NIF_INFO`); the raw API gives all three with no extra crate. |
| Settings UI | `egui` / `eframe` (`default-features = false`) in a separate process | Slint, WinUI | Fast to build; its cost only exists while settings are open. |
| Config | `serde` + `toml` | JSON | Readable, comments allowed. |
| Vault crypto | `argon2` (Argon2id), `chacha20poly1305` (XChaCha20-Poly1305), `rand_core`/`getrandom`, `zeroize`, `secrecy` | `age`, `ring`, `sodiumoxide` | Pure-Rust RustCrypto crates, audited primitives, no C toolchain. |
| State and history store | `rusqlite` with the `bundled` feature | `redb`, `sled`, flat files | Run history and the digest are queries (by day, by job type); per-job sync state is a table. SQLite is one file, transactional and crash-safe. **Decision in ADR-007.** |
| Hashing | `blake3` | SHA-256 | Fast content hash for change detection; SHA-256 only for update verification. |
| File watching | `notify` (ReadDirectoryChangesW backend) with debouncing | raw `ReadDirectoryChangesW` | Handles buffer overflow and renames; **⚗ SPIKE** for SMB shares (§5.6). |
| Globs and filters | `globset` | `glob` | Compiled include/exclude sets. |
| Schedules | own schedule types and an own five-field cron parser, both on `jiff` for time zones and DST (ADR-029) | `croner`, `cron`, `saffron` (all built on `chrono`, which RustSec marks unmaintained); `jiff-cron` (a second copy of `jiff`); `job_scheduler` | Simple types cover most needs; cron for the rest. No async. |
| Logging | `tracing` + `tracing-subscriber`, with size-based rotation in `launchdeck-log` | `log` + `flexi_logger`; `tracing-appender` (rotates by time only) | Category files, per-job spans. |
| Concurrency | `std::thread` + `crossbeam-channel` | `tokio` | No async runtime in the agent; `deny.toml` bans tokio (ADR-003). |
| Update verification | `minisign-verify`, `sha2` | — | Verify-only, small. |
| Errors | `thiserror` in libraries, `anyhow` only in `apps/launchdeck` | — | Typed errors where callers match on them. |

> Crate choices are a starting point. Before M1, confirm each crate's current version, maintenance status and licence with `cargo deny check`.

---

## 3. Process, threads and command line

**Processes**

| Process | Role | Lifetime |
|---|---|---|
| **Supervisor** (`LaunchDeck.exe`) | Holds the single-instance mutex `Local\LaunchDeck`, starts and watches the agent, restarts it after a crash or hang. No UI, no jobs, no vault. | From launch (or logon) until the user chooses **Exit**. |
| **Agent** (`LaunchDeck.exe --agent`) | Tray, scheduler, triggers, runner, vault, history. | Restarted by the supervisor if it crashes. |
| **Settings** (`LaunchDeck.exe --settings`) | The settings window, the macro recorder's review table, the log viewer. | Only while open. |
| **Children** | Script interpreters, `VeraCrypt.exe`, `cmd.exe`. | Per run, inside a Job Object so they die with the agent if it is killed (§9.1). |

**Command line**

| Flag | Does |
|---|---|
| *(none)* | Supervisor: starts and watches the agent. A second launch tells the running agent to open Settings. |
| `--agent` | The agent on its own, without a supervisor. Use while debugging so a panic isn't swallowed by a restart. |
| `--settings` | The settings window. |
| `--data-dir <path>` | Use this data folder instead of `LaunchDeckData\` beside the exe. |
| `--autostart` | Started by Windows at logon: the supervisor, after the start delay (§12.1). |
| `--safe-mode` | The supervisor (or, with `--agent`, the agent alone) in safe mode: every trigger off except manual; nothing runs by itself (§12.3). |
| `--run "<job name or id>"` | Ask the running agent to run a job now; exit 0 when it was queued. Starts nothing itself. |
| `--dismount-all` | Ask the running agent to dismount every container (the panic action). |
| `--vault-add` | Ask the running agent to open its **Add a Vault Entry** window (a hand-over message with no payload, so no secret crosses processes); unlocks or creates the vault first when needed. With no agent running, says so and exits 1. Refuses `--data-dir`. Replaced by the Vault page in M3 (Q19, FEAT-0033). |
| `--self-test` | Headless smoke check for CI and the gate: resolve the data folder, start logging, load and validate `config.toml` and `jobs.toml`, open the state database, round-trip a vault in memory with a test password, plan a dry-run sync between two temporary folders, run a `cmd /c echo` macro, exit non-zero on any failure. No window, no tray icon, no real mount. One flushed line per check, named before its verdict. |
| `--version`, `--help` | Print and exit. |

M0 has `--data-dir`, `--agent`, `--version`, `--help` and `--self-test`; M1 adds the supervisor (a run with no flag), `--autostart` and `--safe-mode`, and the two options the supervisor gives the agent, `--heartbeat <pipe>` and `--restarted` ([specs/supervisor.md §4.1](specs/supervisor.md)). An unknown option, a mode given twice or a `--data-dir` without a folder exits 2 and names the mistake. A release build has no console of its own: `--version`, `--help` and `--self-test` attach to the console of whoever started them, and a usage or startup error with no console is shown in a message box (never by `--self-test`). The self-test runs data folder → `config.toml` → logging → `jobs.toml` → vault → a `cmd /c echo` macro through the child-process helper (FEAT-0022), since logging takes its settings from the config and must be up before any secret is handled (FEAT-0021).

**Threads inside the agent**

| Thread | Responsibility |
|---|---|
| **UI thread** (main) | Win32 message loop: tray icon and menu, notifications, hotkeys (`RegisterHotKey`), session events (lock, logoff, sleep, resume). Never blocks. |
| **Scheduler thread** | A min-heap of `(next_due, job_id)`, the dependency graph, retry timers. Waits on a condition variable with a bounded timeout; re-plans after resume and clock changes. |
| **Runner pool** (2–4 threads, `runner-1` on, by the PC's processors) | Executes runs: mounts, sync passes, script processes. A sync job's copy work runs here. Checks a run's conditions first. |
| **Watcher thread** | Owns the `notify` watchers; debounces events and turns them into run requests. |
| **Input thread** | Only while recording or playing an input macro: owns the low-level mouse hook (`WH_MOUSE_LL`), which needs its own message loop, and the `SendInput` playback. Exits when idle. |
| **IPC thread** | Named-pipe server for the settings process, `--run` and `--dismount-all`. The supervisor's heartbeat has its own pipe, written by the UI thread (ADR-036). |
| **Log thread** | Writes log lines from a bounded channel (§13). |
| **Keyfile pipe** (`keyfile-pipe`) | Only while a keyfile container's VeraCrypt runs: serves the key once over the one-time pipe and ends (ADR-024, [specs/mounts.md §4.6](specs/mounts.md)). |
| **History thread** | Owns `state\launchdeck.db`: writes run records from a bounded channel, everything waiting in one transaction (ADR-033). Asleep unless a run starts or ends. |
| **Vault worker** | Only while an unlock or a vault create runs (about 0.5 s): the KDF, DPAPI and the save, off the UI thread; the result comes back over a bounded channel and a wake-up message (ADR-031). |

**Data flow.** A trigger fires → the scheduler checks conditions and dependencies → it queues a run on the runner pool → the runner executes the job kind and reports a `RunOutcome` → the scheduler writes the run record, schedules a retry if the outcome is a retryable failure, and releases dependants. The UI thread hears about outcomes only through one `PostMessage(WM_APP_EVENT)` per batch.

---

## 4. Core model: jobs, triggers, runs

### 4.1 Job kinds

| Kind | What a run does | Spec |
|---|---|---|
| `mount` | Mount (or dismount) one VeraCrypt volume; or connect (or disconnect) one network share. | §7 |
| `sync` | One sync pass from one source to each of its targets. | §8 |
| `macro.script` | Start one script or command and wait for it (with a timeout). | §9.1 |
| `macro.input` | Play one recorded mouse macro. | §9.2 |
| `macro.keepawake` | Keep the PC awake (with or without input) while active. | §9.3 |

Every job has: `id` (stable, generated), `name` (unique, user-chosen), `enabled`, `kind`, `triggers`, `conditions`, `depends_on`, `retry`, `notify`, and kind-specific settings. Jobs live in `jobs.toml` (§10.3). Every M1 field, its default and its checks are pinned in [docs/specs/jobs.md](specs/jobs.md).

### 4.2 Triggers

| Trigger | Fires | Notes |
|---|---|---|
| `at_startup` | Once per agent start, after the vault is unlocked (if the job needs it) | The startup sequence. A supervisor restart re-runs only what had not finished (§12.3). |
| `schedule` | At planned times: `every <duration>`, `daily at HH:MM[, HH:MM...]`, `weekly <days> at HH:MM`, `monthly <day> at HH:MM`, or `cron "<expr>"` | Local time; DST handled by re-planning after each run. |
| `realtime` | A watched path changed (sync jobs, and script macros that watch a folder) | Debounced (default 2 s quiet period); polling fallback (§8.6). |
| `hotkey` | A global hotkey (`RegisterHotKey`) | Conflicts with another app's hotkey are reported, not ignored. |
| `after` | Another job's run ended with a chosen outcome (`success`, `failure`, `any`) | Chains without a schedule. |
| `on_event` | Session lock/unlock, resume from sleep, network change, a drive letter appearing | Windows notifications only, no polling. |
| `manual` | Tray menu, settings app, `--run` | Always available, even in safe mode. |

The schedule forms, daylight saving, month ends, missed times and the scheduler thread are pinned in [docs/specs/scheduler.md](specs/scheduler.md) (accepted; questions 27–32).

**Missed schedules ✔ Decided (Q4).** If a `schedule` trigger's time passed while the PC was off or asleep, the job runs **once** after the startup sequence (not once per missed slot), staggered by 10 s per job. Per job: `catch_up = "once" | "skip"`.

### 4.3 Conditions and dependencies

- **Conditions** are checked when a trigger fires: `on_ac_power`, `path_exists`, `host_reachable` (TCP connect to port 445 with a 2 s timeout), `idle_for` (`GetLastInputInfo`), and `network_name` (a connected network's name as Windows' network list shows it, matched whatever its case; FEAT-0035, question 31). A failed condition records a `skipped` run with the reason — it is not an error and is not retried.
- **Dependencies** (`depends_on = ["j-7f3a", "j-2b19"]`) name jobs by their stable `id`, never by `name`, so renaming a job never breaks a chain; the settings app shows and picks them by name. They gate a run until each named job has succeeded **in this session** (for `mount`) or **in its latest run** (for others). If a dependency failed for good, the dependent run is recorded as `blocked`, with the dependency named. A dependency that is running or waiting to retry is waited for; one that hasn't run in this session blocks at once (question 34). `warning` counts as success here and for `after`, a guard stop as failure (question 38).
- The dependency graph is checked for cycles when `jobs.toml` loads; a cycle is a load error naming the jobs.

### 4.4 Retry policy

From the idea, made explicit. "Retry only three times" is read as **three retries after the first attempt** (up to 4 attempts in all; 6 for real time) — if the owner meant three attempts in total, the numbers below drop by one.

| Trigger type | Attempts after the first failure | Delay between attempts |
|---|---|---|
| `schedule`, `at_startup`, `after`, `on_event` | **3** | user-set, default 60 s |
| `realtime` | **5** | user-set, default 15 s |
| `manual`, `hotkey` | 0 (the user is watching) | — |

- Both delays are global defaults in `config.toml` (`[retry]`) and can be overridden per job. The counts are fixed, not settings (question 36).
- "For that scheduled time": the retries belong to one scheduled slot. If the next slot arrives while retries are still pending, the pending retries are dropped and logged, and the new slot starts with a fresh count.
- Only **retryable** failures retry: I/O errors, a share or host unreachable, a locked file, a non-zero script exit (unless the job lists that exit code as final). A script's timeout retries too (question 37). A configuration error, a wrong password or a mass-deletion stop does **not** retry — retrying them only repeats the harm or the lock-out.
- A job never runs twice at once: a trigger that fires while its run is still going is dropped and logged (question 35).
- The gate, the retry timers, what a finished run sets off, Pause All and Exit are pinned in [docs/specs/runner.md](specs/runner.md) (accepted; questions 34–39).

### 4.5 Runs and outcomes

A run record: `run_id`, `job_id`, `trigger`, `attempt` (1–6), `started_at`, `ended_at`, `outcome`, `summary` (for sync: files copied, updated, deleted, versioned, skipped, bytes; for scripts: exit code), and `error` (the message; no job kind reports a category). Each attempt is its own row ([docs/specs/history.md](specs/history.md)).

Outcomes: `success` · `warning` (finished, with skipped items) · `failure` · `skipped` (condition false) · `blocked` (dependency) · `cancelled` (user or shutdown) · `stopped` (a guard stopped it: mass deletion, missing target marker).

---

## 5. Windows platform layer

All of it lives in `launchdeck-platform-win` (§17).

### 5.1 Start with Windows

- A value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` pointing at the exe with `--autostart`, written only while the option is on, deleted when it is turned off, and refreshed on every start if the portable folder moved.
- `...\Explorer\StartupApproved\Run` is read so the settings page can say "Disabled in Task Manager" instead of silently re-enabling. Until the settings app, a warning is logged at each start.
- The value carries `--data-dir` when the copy was started with one. With the option off, only a value that starts this copy, or an exe that is gone, is deleted; another copy's is left (**✔ Decided, Q58**). The rules are in [specs/startup.md](specs/startup.md).
- Start delay, default 10 s after logon.
- Mounting needs no elevation with **installed** VeraCrypt (spike 1, ADR-023): its driver is a boot-start service, and an unelevated agent started from the HKCU `Run` value mounts with no prompt. Portable VeraCrypt prompts for every mount (§5.3).

### 5.2 Network shares and Credential Manager

- Launch Deck **never stores network passwords**. The user saves them in Windows Credential Manager (or the settings app opens the Windows dialog for it).
- Connecting a share: `WNetAddConnection2W` with `NULL` user and password, so Windows uses the saved credential for that server, optionally mapping a drive letter. Always `CONNECT_TEMPORARY`: a persistent mapping would write `HKCU\Network\<letter>`, a second write outside the data folder, and the agent re-connects at every start anyway.
- **✔ Spike 3 (ADR-025):** `WNetAddConnection2W` with `NULL` user and password connected a real share through its saved domain credential in 0.04 s, and `CredReadW` returns that credential with 0 password bytes, so Launch Deck never sees it. NULL means a null pointer: an empty string is an explicit empty credential and is denied (5). Launch Deck never passes a user name of its own, because a user name with a NULL password makes a failed logon (1326). Codes seen: 1219 for another account already connected to the server, 1326 for a rejected credential, and 67 after 42 s for an unreachable server, which is why the reachability check below comes first. The generic-credential fallback isn't needed and isn't built.
- **Built (FEAT-0027):** [specs/shares.md](specs/shares.md) has the steps and texts. A share that is already connected is success; Exit disconnects only what the share jobs connected (question 50), never by force; with no saved credential Windows tries the user's own logon and a rejection isn't retried (question 51).
- Reachability check before any sync to a UNC path: TCP 445 with a timeout, then `GetFileAttributesW` on the share root.

### 5.3 Encrypted containers (VeraCrypt)

- Driven through `VeraCrypt.exe` command line (`/v <volume> /l <letter> /q /s /p <password> /pim /hash /k <keyfile> /m ro /m rm /a`), and `/d <letter>` to dismount. Located from the uninstall registry entry (read-only), `%ProgramFiles%\VeraCrypt`, or a path the user sets (for a portable VeraCrypt).
- Exit codes and the volume appearing (drive letter present and its volume serial matching the last mount) are both checked; a zero exit without the drive is a failure. VeraCrypt answers "already mounted" (the same file at another letter) with exit 0 and mounts nothing new, so the agent first checks whether the container is already mounted and where, and whether the letter is free. Exit 1 carries no reason: a taken letter or a missing file is told apart by those checks beforehand, which leaves a wrong password (slow, because of the key derivation) or a VeraCrypt error.
- **✔ Spike 1 (ADR-023):** installed VeraCrypt 1.26.31 mounts and dismounts from an unelevated process with no prompt; portable VeraCrypt asks for UAC on every call, even with its driver loaded. **Spike 2 (ADR-024, Proposed):** `/p` is readable by any process of the same user for the whole VeraCrypt run (1.5 s for a mount, 12.8 s for a wrong password); a keyfile-only volume mounts with no secret on the command line, and VeraCrypt accepts a named pipe as the keyfile path, so the key can be served from memory to the one `VeraCrypt.exe` Launch Deck started.
- **Elevation ✔ Decided (ADR-023, superseding ADR-020): use installed VeraCrypt.** Its installer sets the driver up once (one UAC prompt, at install), and every mount after that runs unelevated with no prompt, at logon or later. Launch Deck registers no task and never elevates for a mount.
  - **Portable VeraCrypt** (a `veracrypt_path` to a copy whose driver isn't installed as a service) still works, but asks for UAC on every mount and dismount, and its unelevated exit code is always 0. Launch Deck then judges the outcome only by the volume appearing, and a declined prompt shows as a mount that didn't happen (`failed`, "the volume didn't appear; was the UAC prompt declined?"). The Mounts page names the mode it found (installed, or portable with prompts) and suggests installing VeraCrypt for unattended mounts.
  - Rejected (spike 1): an elevated Task Scheduler helper task. It worked, but it runs an exe from the portable folder, which any program running as the user can overwrite, so it would hand out admin rights with no prompt.
- **TrueCrypt ✔ Decided (Q3, Q15).** A mount job with `truecrypt = true` passes `/tc`, which works only with a VeraCrypt below 1.26 (1.26 removed TrueCrypt mode). The owner's PC runs **installed VeraCrypt 1.25.9** for this reason (ADR-023). Only one VeraCrypt version can run on a PC: an installed one blocks every other version's driver ("An incompatible version of the VeraCrypt driver is currently running"), so there is no per-job older VeraCrypt beside an installed newer one. Before passing `/tc`, the agent reads the exe's numeric `VS_FIXEDFILEINFO` version (the version string of 1.25.9 is only `1.25`) and refuses a version of 1.26 or later, naming it; passing `/tc` anyway would hang the run on 1.26's modal "Error while parsing command line" dialog. The settings page warns that 1.25.9 lacks later security fixes, and suggests converting the volumes to VeraCrypt format and then moving to the current version.
- **Secret delivery ✔ Decided (ADR-024).** A container whose vault entry holds keyfile bytes and no password is mounted with `/k \\.\pipe\LaunchDeck-<random> /tryemptypass y` and no `/p`. A one-time pipe (first instance only, current-user DACL) serves the bytes to the `VeraCrypt.exe` Launch Deck started, checked by client PID, and to nothing else. A container with a password falls back to `/p` (redacted, waited on), and the Mounts page marks it and explains how to switch it to a keyfile.
- **Built (FEAT-0026):** [specs/mounts.md](specs/mounts.md) has the steps, the texts and what was measured with installed 1.25.9. A `veracrypt_path` whose version differs from the installed driver's is refused before it starts, and a VeraCrypt volume at the letter that Launch Deck has no record of is refused rather than taken for the job's container.
- Keyfiles: a keyfile used for the pipe route is stored *in* the vault entry (its bytes, as a secret). Other keyfiles are stored as paths in the entry; a keyfile on a removable drive is resolved through path tokens (§10.4).

### 5.4 Input hooks and injection

- Recording: `SetWindowsHookExW(WH_MOUSE_LL)` on the input thread, which runs its own message loop while recording. Mouse buttons and positions only — **no keyboard hook** (PROPOSAL §4).
- Playback: `SendInput` with absolute coordinates normalised to the virtual desktop (`MOUSEEVENTF_VIRTUALDESK`), so multi-monitor and negative coordinates work.
- **UIPI:** injected input does not reach windows of higher integrity (an elevated app). Spike 5 (ADR-027) found worse: while an elevated window is in the **foreground**, every injected event is dropped, even moves, and `SendInput` still reports success. So the editor checks the window under each recorded point, playback checks the foreground window before it starts, and after each injected move playback checks that `GetCursorPos` reached the point, failing the step as "input was blocked" if not. An unelevated process can read another window's integrity level (`TokenIntegrityLevel`), even an elevated one's.
- **The agent is per-monitor-aware v2** (manifest or `SetProcessDpiAwarenessContext` before any window). Spike 5 replayed 5 of 5 points exactly at 100 % and 150 % that way, and 0 of 5 as a DPI-unaware process, whose hook sees physical pixels while everything else is scaled.
- Coordinates are recorded in physical pixels with the monitor and its DPI; playback warns if the monitor layout (each monitor's rectangle and DPI) changed since recording (§9.2). The recorder ignores events flagged `LLMHF_INJECTED`.

### 5.5 Tray, notifications and session events

- Tray icon with state: idle, running, error since last look, vault locked, safe mode. Until the state icons of M3, safe mode is an amber badge in the lower right and "error since last look" a red one in the upper right (§13.3).
- **Run Job ▸** in the tray menu lists the enabled jobs by name, in `jobs.toml` order, and starts a manual run of the one chosen: one attempt, never retried, gated by its dependencies like any run ([docs/specs/runner.md](specs/runner.md)). With no enabled job the item is disabled, not hidden. A name over 48 characters is cut in the middle (FEAT-0036).
- **Notifications** use the tray icon's balloon (`NIF_INFO`), which Windows 10/11 shows as a toast without registering an AppUserModelID — registering one would be a registry write outside the data folder. Clicking it opens the relevant page of Settings. **✔ Spike 6 (ADR-028), Windows 11:**
  - The toast shows with the app icon for about 6.5 s and stays in the notification centre.
  - A click on the toast reaches the agent (`NIN_BALLOONUSERCLICK`, which needs `NOTIFYICON_VERSION_4`). A click on the entry in the notification centre **never does**, so the tray state and the History page always carry the same news.
  - Under Do not disturb the balloon is closed within 0.1 s of showing and isn't kept. The agent treats a timeout within 0.5 s as suppressed and logs it.
  - Windows itself keeps a `NotifyIconGeneratedAumid_<hash>` key per exe path; Launch Deck writes nothing.
  - Windows 10 isn't checked yet.
- Session events (`WTSRegisterSessionNotification`, `WM_POWERBROADCAST`) on a hidden top-level window on the UI thread — not a message-only window, which never receives broadcasts.
- That window (class `LaunchDeckAgentWindow`, `WS_POPUP`, never shown) owns the icon as id 1. Its handle is written to `state\tray-window.txt` and deleted on a clean exit; the next start removes the icon of a handle that is no longer a window. A second launch finds the window by its class and posts it a hand-over message, which opens Settings. The icon is re-added when Explorer restarts (`TaskbarCreated`). Menu: **Open Settings**, **Pause All** (ticked while paused; the tooltip adds "(paused)"), **Create Vault…** or **Unlock Vault…** and **Lock Vault** (§6.2; each disabled when it can't act, and the tooltip adds "(vault locked)"), **Exit**; a double-click opens Settings. The icon is the exe's own (resource id 1, from `assets/icon/LaunchDeck.ico`), loaded at the small-icon size for the DPI, so the tray gets the 16, 20, 24 or 32 px image; the state icons arrive with M3.
- **Theme** (Q25, ADR-032): `[ui] theme` is **dark** by default, or `light` or `system`. Dark gives the vault windows a dark title bar (`DWMWA_USE_IMMERSIVE_DARK_MODE`), colours the window, labels, fields and checkbox text through `WM_CTLCOLOR*`, and owner-draws their buttons and the tray menu's items. Light keeps Windows' own look. System reads Windows' app mode (`AppsUseLightTheme` under HKCU, read only) at start and again on `WM_SETTINGCHANGE`, and open windows follow. High Contrast always keeps Windows' colours. The tray icon itself follows the taskbar, and the Open Settings placeholder box stays Windows' own.
- **Icon assets** live in `assets/icon/`: `launchdeck.png` (the 512 px source), `LaunchDeck.ico` (16–256 px), `launchdeck-128.png` (the README) and `LaunchDeck.res`, the compiled resource that `apps/launchdeck/build.rs` links into the exe on Windows MSVC targets. `scripts/make-icons.py` rebuilds them all from the source (Pillow, plus `rc.exe` from the Windows SDK); the `.res` is committed so a build needs no resource compiler.

### 5.6 Prototype spikes (M0), all **⚗ SPIKE**

| # | Question | Measured by | Outcome recorded in |
|---|---|---|---|
| 1 | Does VeraCrypt mounting work from a non-elevated process on a standard install? | Mount and dismount a test container from a medium-integrity process | ADR |
| 2 | How exposed is the password passed with `/p`? | Read the VeraCrypt process command line from a second, same-user process; time the window | ADR + PROPOSAL risk row |
| 3 | Does `WNetAddConnection2W` with `NULL` credentials pick up a saved credential for a NAS? | A share with a saved domain credential, and one with a generic credential | ADR |
| 4 | Are `notify` events reliable on an SMB share? | Create, modify, rename and delete 1,000 files on a share from another machine; count missed events, including after a network drop | ADR (sets the polling fallback default) |
| 5 | Low-level mouse hook and `SendInput` at 100 %/150 %, two monitors, and against an elevated window | Record and replay a fixed path | ADR |
| 6 | Does the tray balloon show as a toast on Windows 11 and 10 without an AUMID? | Show one on each | ADR |

---

## 6. Vault

### 6.1 Format and crypto

The byte layout, the seals, save and recovery, and the tests are in [docs/specs/vault.md](specs/vault.md).

- One file, `LaunchDeckData\vault\vault.ldv`, plus `vault.ldv.bak` (the previous good version).
- Header (plain): magic `LDVAULT`, format version, KDF id and parameters (Argon2id; for new vaults **m = 256 MiB, t = 4, p = 1**, 0.49 s on the owner's PC, ADR-030; 64 MiB with 3 passes was the starting point and took 0.1 s), 16-byte salt, the **wrapped vault key** with its own 24-byte **wrap nonce**, and the 24-byte **body nonce**.
- Body: the entries as TOML, encrypted with **XChaCha20-Poly1305** under the vault key; the whole header is the body's associated data, so tampering with any header field (KDF parameters included) fails authentication.
- Key hierarchy: master password → Argon2id → **key-encryption key** → unwraps (XChaCha20-Poly1305, wrap nonce) a random 256-bit **vault key**. Changing the master password changes the salt and the wrapped key, so the header changes and the body is re-encrypted with a fresh body nonce in the same save — cheap at vault size. The optional DPAPI unlock (§6.2) is a second wrapping of the same vault key, stored outside the header so it can be added or removed per PC.
- Every save seals the body under a fresh nonce, writes `vault.ldv.tmp`, flushes, renames over `vault.ldv`, keeping the old file as `.bak`; a key wrap gets a fresh nonce whenever it is re-sealed and is otherwise copied unchanged ([docs/specs/vault.md §4.2](specs/vault.md)).

### 6.2 Unlocking ✔ Decided (Q1)

The owner chose **unlock without asking** as the default.

| Mode | How | Portable? | Default |
|---|---|---|---|
| **Unlock on this PC without asking** | The vault key is also wrapped with DPAPI (`CryptProtectData`, current Windows user) into `vault\dpapi-<hash>.bin`, where the hash is of this PC's `MachineGuid` and the user's SID (one file per PC and user), with optional entropy that includes the `MachineGuid` so a copied or roaming profile can't open it on another PC. At startup the agent unwraps it with no prompt. | Per PC: the DPAPI wrap only opens for that Windows user on that PC | **Yes** |
| **Ask at logon** | The agent shows a small unlock window before the startup sequence; jobs that need the vault wait. | Yes | Option |
| **Ask when needed** | Unlock only when a job that needs it runs. | Yes | Option |

- **First start on a PC** (no DPAPI file for this machine and user, for example right after copying the folder to another PC): the agent asks for the master password **once**, then writes this PC's DPAPI wrap so later logons unlock without asking. The unlock window says it will do this, with a "Don't remember on this PC" box.
- The master password is still the root: it creates the vault, opens it on any new PC, and changes the per-PC wraps. Changing the master password keeps every DPAPI wrap valid (they wrap the vault key, not the password).
- **Settings → Vault** lists the PCs this vault is remembered on (machine name and date, stored inside the encrypted vault) and can forget the current one. A wrap left on a PC the user no longer has only opens for that Windows account on that machine.
- The trade-off is stated on the Vault page: anyone who can sign in as this Windows user on this PC can use the vault without the master password.

- Wrong password: three tries, then a 30 s wait, doubling. Never a lock-out that deletes anything.
- **Auto-lock:** after N minutes with no keyboard or mouse input (default off; Q21), on Windows lock (default off), on sleep (default on). Locking zeroizes the key; mounted volumes stay mounted unless "dismount on lock" is set.
- **Unlocking again ✔ Decided (Q20).** In `this_pc` mode, a lock the agent made by itself (sleep, Windows lock, idle) re-unlocks silently with this PC's saved key on resume or sign-in. **Lock Vault** from the tray stays locked until the user chooses **Unlock Vault…** and types the master password. The other modes always ask.
- **When the window appears ✔ Decided (Q22).** At start, the unlock or create window shows only when a job uses a vault entry (`vault_entry` or `secret_env`). Otherwise the tray offers **Create Vault…** (no vault yet) or **Unlock Vault…** (locked). The tray's **Lock Vault** is disabled while the vault is locked. `ask_at_logon` is the exception: it asks at every start, needed or not (Q23).
- **Switching to an ask mode ✔ Decided (Q24).** This PC's saved key stays on disk, unused while an `ask_*` mode is set; switching back to `this_pc` unlocks without asking again. Unticking **Remember on This PC** while unlocking in `this_pc` mode is what deletes it.
- A forgotten master password is unrecoverable, and the vault-creation screen says so. An optional **recovery key** (random, shown once, to print) wraps the vault key too.

### 6.3 Contents

| Entry type | Fields |
|---|---|
| `container` | volume path, password and/or keyfile bytes (ADR-024), PIM, hash, keyfile paths, notes |
| `generic_secret` | name, value — for scripts that need a token; passed to the script as an environment variable it names, never as an argument |

The vault holds **no** network passwords (§5.2).

### 6.4 Secrets in memory

- Secrets are `secrecy::SecretString`/`SecretBox` (zeroized on drop, no `Display`/`Debug` that prints them).
- The unlocked vault key lives only in the agent. The settings process asks the agent over IPC for a vault *operation* (add, change, delete an entry); it never receives the vault key, and receives an entry's secret only when the user clicks "Show" on it.
- A secret handed to a child process is the weakest point (§5.3, §9.1). It goes through stdin, an environment variable or a one-time pipe where the program allows; VeraCrypt's `/p`, for containers that keep a password, is the documented exception (ADR-024).

---

## 7. Secure mounts

- A `mount` job has `target = "veracrypt"` (volume) or `target = "share"` (network share), an `action = "mount" | "dismount"` and settings from §5.2/§5.3.
- **Idempotent.** Before mounting, the runner checks whether the volume is already mounted at the chosen letter (volume serial recorded at the last successful mount). Already mounted → `success` with "already mounted", no second mount. A letter taken by something else → `failure` naming what holds it.
- **The startup journal.** Each `at_startup` run writes its state (`pending`, `running`, `done`, `failed`) to `state\startup-journal.toml` before and after. After a crash, the restarted agent reads the journal and resumes from the first job not `done` (§12.3) — the "if the secured folder script is not done, run it again" requirement. The journal names the Windows logon it belongs to and is closed on Exit and at the end of the session, so only a restart after a crash in the same logon goes on from it (ADR-035, [specs/startup.md](specs/startup.md)).
- **Dismount on Exit (question 48):** every VeraCrypt volume on the PC, including ones mounted by hand, unless `[general] dismount_on_exit = false`; never by force, and a volume with open files stays mounted and is written to the error log ([specs/mounts.md §4.7](specs/mounts.md)). Logoff and shutdown do the same (question 57, [specs/startup.md §4.4](specs/startup.md)).
- **A locked vault (question 47):** a due mount asks for the vault once and waits while it is being unlocked; if it stays locked the run is `blocked` and not retried.
- **Dismount:** on Exit (option, default on), on panic hotkey, on lock (option), and before sleep (option). A volume busy with open files is reported with the option to force (`/f`), which is never the default.
- **Who depends on a mount** is visible: the settings page lists the sync and macro jobs whose `depends_on` names it.

---

## 8. Sync engine

### 8.1 Modes

| Mode | Direction | Deletes on target | Overwrites on target | Use |
|---|---|---|---|---|
| **Mirror** | source → targets | yes (versioned) | yes (versioned) | Make a target an exact copy |
| **Contribute** | source → targets | **never** | yes (versioned) | Collect files without losing any on the target |
| **Backup** | source → targets | never | yes, keeping the old version | Contribute + keep history of every overwritten file |
| **Two-way** | both | yes (versioned) | yes (versioned) | Keep two places in step |

Two-way is limited to **one source and one target** per job; one-to-many is offered for the three one-way modes.

### 8.2 Selection and filters

- Scope: a folder (recursive or top level), a list of individual files, or a folder plus filters.
- Filters: include and exclude globs (`*.docx`, `photos/**/*.raw`), file types by extension group ("Documents", "Images", "Video" presets), min/max size, modified within/older than, and "skip hidden/system files".
- Built-in excludes that cannot be turned off: `LaunchDeckData\` itself, `$RECYCLE.BIN`, `System Volume Information`, `desktop.ini` and `Thumbs.db` (option), and the target's `.launchdeck\` folder.

### 8.3 Change detection and state

Three levels, chosen per job (`detect = "metadata" | "metadata+hash" | "hash"`):

1. **Metadata** — size and last-write time (with a 2 s tolerance for FAT/exFAT and some NAS file systems). Fast; the default. With `ignore_time_shift = true`, a time that differs by exactly one hour (±2 s) also counts as unchanged, for daylight-saving shifts on FAT and some NAS file systems.
2. **Metadata, then hash** — when size matches but time differs (or the reverse), hash both with BLAKE3 before copying. Avoids recopying files a tool merely touched.
3. **Hash always** — for paranoid jobs; costs a full read of both sides.

**State database** (per job, in `state\launchdeck.db`): for every path seen at the last successful pass, per side — size, mtime, hash (if computed), file id where the file system has one. This is what makes two-way sync possible (it tells "deleted here" from "new there") and what lets one-way modes detect renames by file id or hash instead of copy + delete.

### 8.4 Transfer and safety

- **Plan, then apply.** Every pass first builds a plan (copy, update, delete, rename, version, conflict) and only then applies it. A **dry run** shows the plan in the settings app and stops.
- **Target identity marker.** On the first run each target gets `.launchdeck\target.toml` with the job id and a random target id. A later run whose target lacks the marker (a different disk at the same letter, an unmounted container, a share pointing at an empty folder) **stops** with `stopped: target identity` instead of syncing.
- **Empty-source guard.** A source that is empty or missing when the state DB says it had files stops the job (`stopped: source vanished`). A missing source is never "everything was deleted".
- **Mass-deletion guard.** A plan that would delete or overwrite more than `max_delete_percent` (default 25 %) or `max_delete_count` (default 500) of the target's files stops and asks in the settings app. Real-time runs never bypass it.
- **Versions, not destruction.** Deleted and overwritten files on a target move to `<target>\.launchdeck\versions\<yyyy-mm-dd>\<relative path>` (same volume, so a rename, not a copy). Retention: 30 days by default, cleaned by a daily housekeeping job. **✔ Decided (Q6):** the versions folder is used on every kind of target, local ones included — never the Recycle Bin.
- **Atomic writes.** Copy to `<name>.ldtmp` in the target folder, flush, preserve timestamps and attributes, then rename over the old file. An interrupted pass leaves `.ldtmp` files that the next pass deletes.
- **Locked files** (`ERROR_SHARING_VIOLATION`) are skipped and reported as `warning`, and retried under the retry policy. No Volume Shadow Copy in v1 (needs elevation).
- Long paths (`\\?\`), case-only renames, and names illegal on the target (a NAS with a stricter charset) are handled and reported, not crashed on.
- **Bandwidth limit** per job (optional), and **pause on battery** (global option).

### 8.5 Two-way conflicts

A **conflict** is a path changed on both sides since the last successful pass (by the state DB), or deleted on one side and changed on the other.

| Policy | Result |
|---|---|
| **Keep both** (default, ✔ Decided Q5) | The older version is renamed `name (conflict <host> <yyyy-mm-dd hhmm>).ext` on both sides |
| Newer wins | Higher mtime wins; the loser goes to versions |
| Source wins / target wins | Fixed side wins; the loser goes to versions |
| Ask | The path is left untouched and listed in the settings app until resolved |

A change on one side and deletion on the other always **keeps the changed file**, whatever the policy.

### 8.6 Real-time sync

- `notify` watchers on the source (and on the target, for two-way), debounced: a burst of events becomes one pass over the affected paths after a quiet period (default 2 s, max wait 30 s).
- **Buffer overflow** or a watcher error means "something changed, I don't know what" → one full pass of that job.
- **Network shares (✔ spike 4, ADR-026):** while connected, SMB notifications were complete: 1,000 of 1,000 creates, modifies, renames and deletes, whether made through the share or on the serving PC itself. **After a network drop, the watcher goes silent for good with no error**, so a real-time job whose watched side is a UNC path runs a **periodic verification scan** (default every 5 minutes, metadata only; the settings app labels it "real time (verified every 5 min)"). Its watcher is re-created on every verification scan, on network-change events and after resume. A scan that finds changes the watcher didn't report is logged as a watcher fault and shown on the job's status line.
- A real-time job also runs once at startup to catch changes made while the agent was stopped.

### 8.7 Delta transfer (M5, opt-in)

Not in the first sync release (PROPOSAL §4). When it comes:

- Only for files above a threshold (default 64 MiB) and only for **Mirror/Contribute/Backup** updates.
- Uses block signatures (rolling Adler-style checksum + BLAKE3 per block) of the target file **stored in the state DB from the previous pass**, so the remote file isn't read again; changed blocks are written in place into a copy of the target file on the target volume, then renamed.
- Falls back to a whole-file copy whenever the stored signature doesn't match the target's current metadata.

### 8.8 Not in the sync engine

CRDT and OT (PROPOSAL §4), cloud APIs, Volume Shadow Copy, ACL/ownership copying (v1 copies data, timestamps and basic attributes only), and sync of open database files (they are skipped while locked, which is correct behaviour).

---

## 9. Macros

### 9.1 Script macros

**Runtimes**

| Runtime | Files / command | Interpreter found by |
|---|---|---|
| cmd | inline command | `%ComSpec%` |
| Batch | `.bat`, `.cmd` | the file itself; Windows runs it with `cmd.exe`, and an argument is escaped so it can't run as a command |
| PowerShell 5.1 | `.ps1` | `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File` (Bypass for this process only, stated in the UI) |
| PowerShell 7 | `.ps1` | `pwsh.exe` on `PATH` or set path |
| Python | `.py`, `.pyw` | `py.exe` launcher, then `python.exe` on `PATH`, or set path / portable runtime |
| Node.js | `.js`, `.mjs`, `.cjs` | `node.exe` |
| Java | `.java` (single-file source), `.jar` | `java.exe` (`java -jar` for jars) |
| cargo | a project folder or a `.rs` script | `cargo.exe` (`cargo run --release`, or `cargo +nightly -Zscript` where available) |
| Executable | `.exe` with arguments | the path itself |
| Custom | any extension | user-registered interpreter with an argument template (`{interpreter} {args} {file}`) |

- Interpreters are resolved when the job is saved and again at run time; a missing one is a configuration error (not retried) with a message naming what was looked for. **✔ Decided (Q9):** the lookup order is the path set on the job, then `LaunchDeckData\runtimes\` (portable interpreters the user copied there, for example `runtimes\python\python.exe`), then `PATH`. The runtimes folder is only read: Launch Deck never downloads or installs a runtime.
- Each run: working folder, arguments, environment additions (including vault `generic_secret`s by name, §6.3), window mode (`hidden` = `CREATE_NO_WINDOW`, the default; `visible`; `minimized`), timeout (default 10 min, `0` = none), and success exit codes (default `[0]`).
- Every child is assigned to a **Job Object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so a timeout, a cancel or an agent crash kills the whole process tree.
  - One helper starts every child (`launchdeck_platform_win::child::run`, FEAT-0022); a test fails on a `Command::new` anywhere else. The child starts suspended, joins the job, and only then runs, so nothing it starts is outside the job.
  - The job is ended when the child exits, so a program the script left running is stopped with it. Those programs hold the output pipes, and a run would otherwise not end until they did.
  - **✔ Decided (Q26, ADR-034):** a job with `detach = true` is the one exception. Its program is started in no Job Object and left running: no output, no timeout, no exit code, and it outlives the agent.
  - Children start one at a time: pipe handles are inheritable while a child is being created, and two starts at once would hand each child the other's pipes.
  - An error from the helper names the program only, never an argument or the environment.
  - A run can be cancelled: the helper waits on a cancel event beside the process and stops the tree when it is set. Exit sets it, so the agent never waits for a script's timeout (FEAT-0024).
- stdout and stderr are captured (UTF-8, falling back to the OEM code page, which console programs write by default; the agent has no console to ask), each read on its own thread and kept as the run's last 64 KiB in the history, and written line by line to the `macro` log category.
- Optional **run as admin** per job: launched through `ShellExecuteExW` with `runas`, which shows a UAC prompt every time. Launch Deck stays unelevated, so an elevated run has no output capture, takes no `env` or `secret_env` (refused in `jobs.toml`, Q54), is in no Job Object, and can't be stopped: at its timeout the run is recorded as failed and the program is left running. The UI says so.
- A value from the vault given to a script is replaced by `***` wherever its output is kept (the history and `macro.log`). A locked vault is handled as for a mount (Q53).
- The details are in [specs/scripts.md](specs/scripts.md).

### 9.2 Input macros

**Recording**

1. The user clicks **Record** in Settings (or presses the record hotkey). A small overlay shows "Recording — press Esc twice or the stop hotkey to finish".
2. The input thread records each mouse button event: button (left, right, middle, X1, X2), down/up (merged into click or double-click when the timing matches the system double-click time), screen position, monitor and DPI, and the delay since the previous step. Mouse **moves** are not recorded unless "record movement path" is on (then sampled at 20 Hz).
3. Recording stops on the stop hotkey; the final click on the overlay's Stop is removed.

**Review before saving** (the idea's "show the process before user can save")

A table: step · action (click/double/right/middle/move/wait) · X · Y · monitor · delay before · repeat. Every cell editable; steps can be added, deleted, reordered; a **Test** button plays it once; a **Pick** button sets a coordinate by clicking on screen. Nothing is saved until **Save**.

**Playback options:** once · N times · every <interval> for <duration> or until stopped · on a schedule (it is a job). Speed multiplier (0.5×–4×) and a random jitter (± px, ± ms) option. The **stop hotkey** (default `Ctrl+Alt+Pause`) always stops playback; moving the mouse a long way during playback (> 100 px from the expected point, option on by default) also stops it.

**Monitor layout check:** before playing, the current monitor layout is compared with the recorded one; a mismatch asks before playing (or fails, for unattended runs).

### 9.3 Keep-awake and anti-idle

| Mode | Mechanism | Resets "idle" for apps that watch input? |
|---|---|---|
| **Keep awake** (default) | `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED \| ES_DISPLAY_REQUIRED)` | No — screen stays on and PC doesn't sleep or lock |
| **Jiggle** | `SendInput` of a 1 px move and back, every N seconds | Yes |
| **Auto-click** | A recorded or simple click macro on an interval | Yes |

Active "while on AC", "between HH:MM and HH:MM", "while a process is running", or "until stopped". The tray icon shows when one is active. **✔ Decided (Q7):** Keep awake is the default; Jiggle and Auto-click are options.

**Keyboard ✔ Decided (Q8):** no keyboard input in v1. A later version may add "send keys" steps typed into the review table by the user; there will never be a keyboard recorder or keyboard hook.

### 9.4 Hotkeys

Global hotkeys for: run a job, start/stop a keep-awake, stop all input macros, panic dismount, pause all. Registered with `RegisterHotKey`; a hotkey already taken by another app is shown as a conflict when saved.

---

## 10. Data folder and configuration

### 10.1 Location resolution (at startup)

1. `--data-dir <path>` if given.
2. Otherwise `LaunchDeckData\` beside the exe.
3. Prove it writable with a uniquely named probe file (`.ld-write-probe-<pid>-<counter>`), deleted on success.
4. Not writable → a message box naming the folder and why (for example "under Program Files"), exit non-zero, nothing created. **No fallback location** — portability never breaks silently.
5. Once it is proven writable, `logs\`, `crash\` and `state\` are made. The other folders of §10.2 are made by the milestone that first writes to them.

### 10.2 Layout

```
LaunchDeckData\
├── config.toml            # app settings (§10.3)
├── jobs.toml              # every job (§4)
├── macros\                # recorded input macros, one TOML per macro
├── vault\
│   ├── vault.ldv          # encrypted vault (§6)
│   ├── vault.ldv.bak
│   └── dpapi-<hash>.bin   # per-PC unlock without asking, one per PC and user (§6.2)
├── state\
│   ├── launchdeck.db      # run history + sync state (SQLite)
│   ├── startup-journal.toml
│   ├── notify.toml        # last digest shown, last look at the failures (ADR-037)
│   └── last-good\         # config.toml + jobs.toml after 5 min crash-free
├── logs\                  # one rolling file per category (§13)
├── crash\                 # crash reports (§12.3)
└── runtimes\              # optional portable interpreters, read-only lookup (§9.1)
```

### 10.3 `config.toml` (excerpt)

```toml
format = 1

[general]
start_with_windows = false
start_delay = "10s"
dismount_on_exit = true

[ui]
theme = "dark"                 # dark | light | system (Q25): the vault windows and the tray menu

[vault]
unlock = "this_pc"             # this_pc (DPAPI, asks once per new PC) | ask_at_logon | ask_when_needed
auto_lock_idle = "0m"          # 0 = never
lock_on_windows_lock = false
lock_on_sleep = true

[retry]                     # delays only: the counts are fixed (§4.4, question 36)
scheduled_delay = "60s"
realtime_delay = "15s"

[sync]
max_delete_percent = 25
max_delete_count = 500
versions_keep_days = 30
pause_on_battery = false

[notify]
digest = "on_start_and_daily"  # off | on_start | daily | on_start_and_daily
digest_time = "09:00"
on_each_failure = false

[history]
keep_days = 90                 # run history rows; 1 to 3650

[recovery]
max_restarts = 3
crash_window = "2m"
hang_timeout = "30s"

[log]
redact = true
keep_days = 14

[log.levels]                   # optional; per category (§13.1)
scheduler = "debug"            # off | error | warn | info | debug | trace
```

`jobs.toml` example:

```toml
[[job]]
id = "j-7f3a"
name = "Mount work vault"
kind = "mount"
target = "veracrypt"
volume = '{LD_DRIVE}\vaults\work.hc'   # literal string: Windows paths
letter = "W"
vault_entry = "work-container"
triggers = [{ at_startup = true }]

[[job]]
id = "j-91c0"
name = "Work → NAS nightly"
kind = "sync"
mode = "mirror"
source = 'W:\Projects'
targets = ['\\nas\backup\projects']
include = ["**/*"]
exclude = ["**/node_modules/**", "**/target/**"]
detect = "metadata+hash"
depends_on = ["j-7f3a"]                 # by id: "Mount work vault"
triggers = [{ schedule = "daily at 23:30" }]
```

The full M1 schema, field by field, is in [docs/specs/jobs.md](specs/jobs.md).

### 10.4 Paths and portability

- Paths inside the data folder are stored **relative** to it.
- Paths on the same removable drive as the exe use `{LD_DRIVE}`; `{LD_DATA}`, `{LD_EXE_DIR}`, `{USERPROFILE}` and `{DESKTOP}` are also expanded. The settings app offers the token when a chosen path is on the exe's drive.
- All TOML examples and the settings app write Windows paths as TOML **literal strings** (single quotes); a parse error names the file, line and column.

### 10.5 Migrations

`format` in each file. A newer agent migrates forward (keeping the old file as `<name>.v<n>.bak`); an older agent refuses a newer format with a message rather than dropping fields.

---

## 11. Settings application

`LaunchDeck.exe --settings`, egui, one window, talks to the agent over the named pipe.

| Page | What it does |
|---|---|
| **Dashboard** | Next runs, running jobs (with Cancel), last failures, vault state, mounted volumes, active keep-awake |
| **Jobs** | List with filters by kind/state; add from template; edit triggers, conditions, dependencies, retry; Run now; Dry run (sync) |
| **Sync** | Per-job plan preview, conflicts awaiting a decision, versions browser with Restore |
| **Macros** | Script macro editor with **Test run** and live output; input macro recorder and the review table (§9.2); keep-awake |
| **Vault** | Create, unlock, lock, change master password, recovery key, entries (add/edit/delete/show), per-PC unlock toggle |
| **Mounts & Shares** | Containers and shares, mount/dismount now, VeraCrypt location and mode (installed, or portable with a UAC prompt per mount — §5.3), Credential Manager status per share |
| **History** | Run history with filters (job, kind, outcome, date), output of a script run, export CSV |
| **Logs** | Live tail by category and level, per-category level, Open folder, Export (redacted) |
| **Startup & Recovery** | Start with Windows, start delay, startup sequence order (from dependencies), crash history, safe mode state |
| **Notifications** | Digest mode and time, per-job notify on failure |
| **About** | Version, data folder, update check (M5), licences |

Rules: every list has empty, loading and error states; every destructive action (delete a job, delete a vault entry, restore versions over current files, force dismount) has a confirmation that says what will happen and whether it can be undone.

---

## 12. Startup, supervisor and recovery

### 12.1 Startup sequence

1. Supervisor starts (at logon with `--autostart`, after the start delay), takes the mutex, spawns the agent. In safe mode steps 5 and 6 don't happen.
2. Agent resolves the data folder, starts logging, loads config and jobs (falling back to `state\last-good\` on a parse error, logged).
3. Tray icon appears; the digest is shown if due (§13.3).
4. Vault unlock per §6.2 — jobs that don't need the vault start right away; the rest wait.
5. `at_startup` jobs run in dependency order, each journalled (§7). **✔ Decided (Q56):** at every start, by Windows or by hand.
6. Catch-up runs for missed schedules (§4.2), once every startup job has ended for good, then real-time watchers start.

**The end (✔ Decided, Q57).** Exit and the end of the Windows session (logoff, shutdown) do the same: stop every run, dismount and disconnect if `dismount_on_exit` is on, close the journal ([specs/startup.md §4.4](specs/startup.md)).

### 12.2 Supervisor

As in the owner's sibling projects:

- Watches the agent's process handle and a heartbeat over its own pipe every 5 s (sent by the UI thread, so a frozen message loop counts as a hang; **✔ Decided, Q60, ADR-036**). The rules are in [specs/supervisor.md](specs/supervisor.md).
- Crash (non-zero exit without the clean-exit message) → backoff 1 s, 2 s, 5 s, 10 s, 30 s → respawn.
- Hang (no heartbeat for 30 s) → terminate, crash report, respawn.
- Clean exit (tray **Exit**, logoff, shutdown) → the supervisor exits too.
- The user is told with one balloon per 10 minutes at most: "Launch Deck restarted", naming the jobs that were running. Clicking it does nothing until the settings app.

### 12.3 Resuming and safe mode

- **Resume.** A restarted agent reads `startup-journal.toml`: jobs `done` are skipped; jobs `running` or `pending` run again (mount jobs are idempotent by §7, so a mount that actually completed is detected rather than repeated). Sync runs interrupted mid-pass are re-planned from the state DB; leftover `.ldtmp` files are removed.
- **Safe mode.** `max_restarts` crashes within `crash_window` (3 in 2 min) → the agent restarts with `--safe-mode`: only manual triggers, real-time watchers off, input macros off. A notice names the jobs that were running at the last crash (from the run history). **✔ Decided (Q61–Q63):** in M1 the tray menu offers **Leave Safe Mode**, the icon carries a badge, and safe mode ends only when the user leaves it or starts Launch Deck again; disabling the job waits for the settings app.
- **Crash reports** (`crash\<date>-<time>Z.txt`, UTC): version, Windows build, panic message and backtrace or "hang"/exit code, the job and run in progress, the last 200 log lines — with the data folder, exe folder and user profile replaced by `<data>`, `<app>`, `<home>`, and **no secret ever** (§14). Newest 20 kept.

---

## 13. Logging, run history and the error digest

### 13.1 Log categories

| Category | File | Records | Default |
|---|---|---|---|
| **activity** | `activity.log` | Start/stop, vault locked/unlocked (never the password), jobs added/changed/removed, settings changed | info |
| **error** | `error.log` | Every warning and error from all categories | warn |
| **scheduler** | `scheduler.log` | Triggers fired, plans, skips (condition), blocks (dependency), retries scheduled/dropped | info |
| **sync** | `sync.log` | Pass start/end, plan summary, each file action at debug, guards that stopped a pass | info |
| **macro** | `macro.log` | Script start/exit/timeout, captured output lines, input macro start/stop | info |
| **mount** | `mount.log` | Mount/dismount/connect/disconnect, exit codes — **with command lines redacted** | info |
| **vault** | `vault.log` | Unlock attempts (success/failure count only), saves, format migrations | info |
| **supervisor** | `supervisor.log` | Agent spawned/exited, heartbeat misses, restarts, safe mode | info |
| **ipc** | `ipc.log` | Settings ↔ agent messages (no payloads that carry secrets) | warn |
| **perf** | `perf.log` | Every 15 min: agent RAM, CPU %, handles, threads | info |

Format, rotation and the background log thread follow the sibling projects: one plain-text line per event with `[job=<name> run=<id>]` from `tracing` spans, 2 MB × 5 files per category, 14 days, lines dropped with a note rather than blocking.

An event's category is its `tracing` target (`info!(target: "scheduler", …)`); any other target goes to **activity**. Every warning and error is also written to `error.log`. A category's file is made on its first line. Timestamps are UTC, written with a trailing `Z` (`2026-12-14T09:05:07.123Z`), by the one formatter in `launchdeck-log`. M0 has activity, error, scheduler, supervisor and perf; the others join with the milestone that writes to them.

### 13.2 Run history

Every attempt of every run (§4.5) is a row in `state\launchdeck.db`, kept 90 days (`[history] keep_days`); the output of a run that succeeded is emptied after 7 days. The rows, the database's versions and what happens to a damaged one are pinned in [docs/specs/history.md](specs/history.md). The History page and the digest both read from it — logs are for diagnosis, history is the record.

### 13.3 The daily error digest

The idea: "User will be notified if there is an error of each item type for that day or previous day."

- **When:** at agent start (covering since the last digest shown) and daily at `digest_time` (default 09:00), per `config.toml [notify]`.
- **What:** failures grouped by **job type** (mount, sync, script macro, input macro, keep-awake, vault) for **today** and **yesterday**: "Yesterday: 2 sync jobs failed (Work → NAS ×3 attempts), 1 script failed. Today: no errors." Runs that failed and later succeeded on retry are counted as recovered, not failed.
- **How:** one tray balloon; clicking opens History filtered to those runs. Nothing to report → no notification.
- Optional per-job **notify on failure** for jobs where a day is too long to wait, at most **one per job per hour**; failures held back are counted into that job's next notice and into the digest (Q66).
- **The tray keeps the news** (Q67): after a failure the icon carries a red badge with a white × in its upper right, and the tooltip adds "(errors since you last looked)". Open Settings, or a click on a failure toast, shows the failures since the user last looked and clears it (Q64, Q65).
- **Until M3** the History page is a box listing the failures since the user last looked. The two times the digest needs, the last digest shown and the last look, are kept in `state\notify.toml` (ADR-037). The rules in full: [specs/notifications.md](specs/notifications.md).

### 13.4 Privacy

No secret ever reaches a log: vault values are `secrecy` types; mount command lines are redacted (`/p ***`); environment variables injected from the vault are never logged; a test asserts that the test passwords appear in no log or crash report written during the test run. With `redact = true`, user profile paths become `<home>`. Nothing is uploaded; **Export logs** builds a redacted zip for the user.

---

## 14. Security model

| Asset | Threat | Defence |
|---|---|---|
| Container passwords | Disk theft or copy of the data folder | Vault: Argon2id + XChaCha20-Poly1305; nothing in plain text on disk |
| Container passwords | Another process of the same user | `/p` is readable for the whole VeraCrypt run, 1.5 s for a mount and 12.8 s for a wrong password (spike 2), and is logged permanently where command-line auditing is on. So a keyfile volume is mounted through a one-time pipe that serves only the started `VeraCrypt.exe`, and `/p` remains only for volumes that keep a password (ADR-024); key never leaves the agent; vault auto-lock |
| Network passwords | Launch Deck storing them | It doesn't: Credential Manager does (§5.2) |
| Vault key in memory | Swap, crash dumps | `zeroize` on lock; no minidumps by default; crash reports contain no secrets |
| Mirror target | Wrong disk, unmounted volume, empty source | Identity marker, empty-source and mass-deletion guards, versions (§8.4) |
| User's input | A recorded macro capturing typed passwords | Mouse only; no keyboard hook (PROPOSAL §4) |
| Scripts | Running something the user didn't intend | Only scripts the user configured; no remote job sources; imports of settings show every job and command before enabling, all imported jobs disabled until reviewed |
| Container passwords | Someone using this Windows account on a PC where the vault is remembered | Accepted trade-off of the default unlock mode (§6.2, Q1): stated on the Vault page; the PC can be forgotten; auto-lock still applies |
| Elevation | Admin rights used for more than intended | Launch Deck never elevates for a mount: installed VeraCrypt mounts unelevated (ADR-023); a portable VeraCrypt elevates itself with a UAC prompt each time; the agent and every script stay unelevated; a script's own "run as admin" always shows UAC |
| Updates (M5) | Tampered download | SHA-256 + minisign verified before the supervisor swaps the exe |

**Settings export/import:** `.ldpack` (zip) with `config.toml`, `jobs.toml`, `macros\` and optionally `vault.ldv` (still encrypted, only with the user's explicit tick). Import shows the full job list with commands and paths, imports everything **disabled**, and rejects zip-slip paths.

**Import from FreeFileSync** (FEAT-0016): `.ffs_batch` files become sync jobs. Batch files with the same source and filters are grouped into one job with several targets. Recycle Bin and permanent deletion both become versions. Anything that can't be mapped is listed rather than dropped, and the jobs go through the same review as an `.ldpack`, all disabled.

---

## 15. Performance budget

| Item | Budget |
|---|---|
| Agent idle RAM (10 jobs, vault unlocked) | < 20 MB private working set |
| Agent idle CPU | < 0.2 % on 4 cores; zero wake-ups between due times except the 5 s heartbeat |
| Supervisor RAM | < 3 MB, ~0 % CPU |
| Settings process RAM (while open) | < 120 MB; 0 when closed |
| Startup to tray icon | < 300 ms |
| Vault unlock | 0.5–1 s (Argon2id cost, deliberately) |
| Sync plan for 100,000 unchanged files (metadata, local SSD) | < 5 s, < 80 MB peak |
| Real-time pass latency after the quiet period | < 1 s to start copying |
| Binary size | < 12 MB release (LTO, `strip = true`) |

The `perf-smoke` tool (`tools/perf-smoke`, FEAT-0032) checks the agent's idle rows on a release build, in CI on both forges. It fills a new data folder with ten script jobs (eight scheduled six hours away, so nothing falls due while measured, and two manual) and a vault that this PC unlocks without asking (ADR-016), starts `LaunchDeck.exe` through its supervisor, so the 5 s heartbeat is included, waits for the agent to log that it unlocked the vault on this PC (at most 60 s), then lets it settle for 15 s. It then samples the agent's private working set (`GetProcessMemoryInfo`) once a second and its CPU time (`GetProcessTimes`) over 60 s, and fails when the peak is over 20 MB + 20 % or the CPU share over 0.2 % + 20 %, or when the HKCU `Run` value changed. CPU is counted as a share of four cores' time whatever the machine has, and MB are MiB, as Task Manager counts them. The supervisor's numbers are printed but not judged. A restarted agent fails the run.

---

## 16. Updater (M5)

As in the owner's sibling projects: an update manifest on the release forge, SHA-256 and minisign (`keys/minisign.pub`, the only key ever committed) verified before the supervisor replaces the exe; the old exe kept as `launchdeck.old.exe` and restored if the new one crash-loops. Check on demand from About, and optionally weekly. **✔ Decided (Q11):** the same setup as the sibling projects — Forgejo as `origin` with version authority, a GitHub mirror, CI on this machine, releases published from `main`, each forge's build updating from its own forge. No Authenticode certificate for now; SHA-256 and minisign are published instead, and the SmartScreen warning is an accepted risk (ADR-018).

**Release assets** (ADR-021, a contract the updater reads by name): `LaunchDeck.exe`; `launchdeck-<version>-windows-x64.zip` (exe, `README.txt`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, notes); `manifest.json` (schema 1: product, version, channel, tag, `notes_url`, `min_supported_version`, `data_schema`, and each asset's name, URL, size and SHA-256); `manifest.json.minisig`; `SHA256SUMS.txt`; `CHANGELOG-<version>.md`. The release build sets `LAUNCHDECK_RELEASE_REPO` to the forge it publishes to; the updater bakes it in as `[launchdeck-update-source=<url>]`, which release verification checks (FEAT-0013). Pipelines: [CI-CD.md](CI-CD.md).

---

## 17. Cargo workspace layout (proposed)

```
launch-deck/
├── Cargo.toml                    # [workspace]
├── crates/
│   ├── launchdeck-core/          # jobs, triggers, schedules, retry policy, dependency graph, config model, run history (no Windows deps)
│   ├── launchdeck-vault/         # vault format, Argon2id/XChaCha20-Poly1305, secrets (no Windows deps; DPAPI wrapping via platform-win)
│   ├── launchdeck-sync/          # planner, change detection, state DB, guards, apply, versions, conflicts (no Windows deps)
│   ├── launchdeck-macro/         # runtimes and interpreter resolution, input-macro model and timing (no Windows deps)
│   ├── launchdeck-platform-win/  # ALL Windows code: Run key, Credential Manager, WNet, VeraCrypt process, Job Objects, hooks, SendInput, tray, notifications, DPAPI, session events, IPC pipe
│   ├── launchdeck-supervisor/    # watchdog, heartbeat, backoff, safe mode, crash reports, updater apply
│   ├── launchdeck-log/           # tracing setup: category files, rotation, redaction
│   └── launchdeck-settings/      # egui settings app (library)
├── apps/
│   └── launchdeck/               # the single binary: supervisor by default, --agent, --settings
├── assets/                       # icon, tray state icons
├── docs/
└── tools/                        # perf-smoke, sync test-matrix runner
```

`launchdeck-core`, `-vault`, `-sync` and `-macro` stay platform-agnostic, so they test anywhere and clippy on Linux catches Windows code that wandered out of `launchdeck-platform-win`.

A crate joins the workspace in the milestone that first needs it. M0 has `apps/launchdeck`, `launchdeck-core`, `launchdeck-platform-win` and `launchdeck-log`.

---

## 18. Testing strategy

- **Unit tests:** schedule planning (DST, month ends, cron), retry counting per slot, dependency graph and cycle detection, condition evaluation, vault round trip, wrong-password rejection, header tampering detected, KDF parameter change re-wrap, interpreter resolution, input-macro timing and coordinate normalisation.
- **Sync test matrix** (`launchdeck-sync`, against temp folders): every mode × {new, changed, deleted, renamed, case-rename, conflict, delete-vs-change} × {metadata, hash}; target missing its marker; source vanished; mass-deletion guard; interrupted pass resumed; FAT 2 s timestamps; long paths; illegal names on target. Every test asserts the **final tree on both sides and the versions folder**, not just the outcome.
- **Property tests** (`proptest`): random operation sequences on two trees, two-way sync converges and no file content is lost (every version exists either live or in versions).
- **Secret-leak test** (`apps/launchdeck/tests/secret_leak.rs`, inside `cargo test`, so on both forges): a full self-test run with every log category at `trace`, plus a `--debug-panic` crash report in the same folder, then a search of every file under the data folder and the captured stdout and stderr for the `test-password-` prefix every fixture starts with, as UTF-8 and UTF-16LE. A hit names the place, offset and encoding, never the text; a second test proves the search finds planted leaks.
- **Platform integration (Windows CI):** autostart on/off/moved against a test registry key path (never the developer's real `Run` value); Job Object kills a process tree; a test VeraCrypt container mount/dismount where VeraCrypt is installed (skipped otherwise, and reported as not run); `SetThreadExecutionState` set and cleared.
- **Supervisor tests:** a test agent that panics, hangs or exits on command — restart, backoff, hang detection, safe mode, startup-journal resume without a double mount.
- **No test opens a window or sends real input to the desktop**; input playback is tested against a recorded `SendInput` call list.
- **Perf smoke:** §15.
- **Fuzzing (`cargo fuzz`):** the TOML loaders, the vault parser, the `.ldpack` importer.
