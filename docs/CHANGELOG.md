# Changelog

All notable changes to Launch Deck are recorded here. Once releases exist,
the release workflow will prepend a section for every version it publishes,
generated from the Conventional Commit subjects since the previous tag. Do not
edit released sections by hand.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) · Versioning:
[Semantic Versioning](https://semver.org/).

## Unreleased

- The `network_name` condition (FEAT-0035): a job runs only while the PC is connected to a network of that name, as Windows shows it and whatever its case; `jobs.toml` accepts the key again and refuses an empty name
- The drive-letter share test checks its outcome before its time and prints the time when it's over, so a slow run on a busy runner says which case it was (BUG-0003)
- The activity log records every tray-menu close (an item chosen or not, and whether the window came forward) and a shell that refuses the tray icon's version 4, so a lost Open Settings click can be traced (BUG-0002)
- `--vault-add`: asks the running agent to open its Add a Vault Entry window (container or generic secret; keyfile read by the agent, at most 1 MiB; an id already used is refused), after unlocking or creating the vault when needed; with no agent running it says so and exits 1. The UI thread now initialises COM for the window's file dialog (FEAT-0033)
- `tools/perf-smoke`: starts a release `LaunchDeck.exe` with ten jobs and the vault unlocked, measures the agent's private working set and CPU for 60 s, and fails above DESIGN §15's budget + 20 %; it runs in CI on both forges (FEAT-0032)
- The daily error digest: at start and daily at `digest_time`, failures of today and yesterday grouped by job type, as one tray notification; nothing to report shows nothing (FEAT-0031)
- Per-job failure notices (`notify = { on_failure = true }`, or `[notify] on_each_failure`), at most one per job per hour, counting the failures held back; the error is shown redacted, as the history keeps it (FEAT-0031)
- The tray icon shows a red badge and says "(errors since you last looked)" after a failure; Open Settings or a click on the toast lists the failures and clears it (FEAT-0031)
- `config.toml [notify]`: `digest`, `digest_time`, `on_each_failure`; `state\notify.toml` keeps the last digest and the last look (FEAT-0031, ADR-037)
- The tray uses `NOTIFYICON_VERSION_4`: the menu opens on `WM_CONTEXTMENU`, and toast clicks and suppressed balloons reach the agent (FEAT-0031)
- The scheduler no longer wakes with nothing to do after a spurious wake-up of its condition variable (BUG-0001)
- **The supervisor** (FEAT-0030): `LaunchDeck.exe` with no option now starts the agent and watches it. After a crash, or 30 s without a heartbeat, it writes a crash report and starts the agent again after 1, 2, 5, 10, then 30 s, and the startup sequence goes on where it stopped. `--agent` is the agent alone, for debugging (ADR-036, question 60)
- **Safe mode** (FEAT-0030): three crashes within two minutes start Launch Deck in safe mode, where nothing runs unless you start it. The tray icon carries a badge, a notice names the jobs that were running, and **Leave Safe Mode** in the tray menu starts it normally. `--safe-mode` starts in it (questions 61–63)
- A balloon says when Launch Deck was restarted after a problem, at most once in 10 minutes (FEAT-0030)
- `[recovery]` in `config.toml`: `max_restarts`, `crash_window`, `hang_timeout`, checked and named when wrong (FEAT-0030)
- The start delay at logon is now waited by the supervisor, before the agent starts (FEAT-0030)
- **The startup sequence** (FEAT-0029): jobs with `at_startup` now run when Launch Deck starts, in the order their dependencies need, before the catch-up runs for missed schedules. Every start runs them, by Windows or by hand (question 56)
- **Start with Windows** (FEAT-0029): `[general] start_with_windows = true` keeps one `Run` value that starts Launch Deck at logon after `start_delay` (10 s). It is fixed when the folder moves and removed when the option is turned off; another copy's value is left alone (question 58). A warning is logged while the entry is disabled in Task Manager
- After a crash, the next start in the same Windows logon goes on with the startup jobs that weren't done, from `state\startup-journal.toml`, and doesn't run the finished ones again (FEAT-0029, ADR-035)
- **Logoff and shutdown now do what Exit does**: VeraCrypt volumes are dismounted, never forced, and Launch Deck's shares disconnected, unless `dismount_on_exit = false` (FEAT-0029, question 57)
- `[general]` in `config.toml` now refuses a key it doesn't know, naming it (FEAT-0029)
- **Script jobs run every runtime** (FEAT-0028): batch files, Windows PowerShell, PowerShell 7, Python, Node.js, Java (`.java` and `.jar`), cargo projects and scripts, executables and custom interpreters, beside the inline `cmd` command. An interpreter is looked for in the job, then `LaunchDeckData\runtimes\`, then `PATH`; a missing one is reported when Launch Deck starts and fails the run once, without retries
- A script gets vault values through `secret_env`; whatever it prints of them is kept as `***` in the run history and the log. A locked vault is asked for once, and the run is `blocked` if it stays locked (FEAT-0028, question 53)
- **`detach = true`** on a script job starts a program and leaves it running after the run, Exit or a crash (FEAT-0028, question 26, ADR-034)
- **Run as admin** for a script job, through Windows' own prompt every time. It can't be combined with `env` or `secret_env`, its output isn't captured, and a program still running at its timeout is reported and left running (FEAT-0028, question 54)
- New log file `macro.log`: each script's start, exit code and time, timeouts, and its output line by line (FEAT-0028)
- **Network share jobs** (FEAT-0027): a `mount` job with `target = "share"` connects a share, at a drive letter if the job has one, with the credential Windows has saved for the server; Launch Deck sends no user name or password and maps nothing persistently. A share already connected is success; `action = "dismount"` disconnects, never by force
- A server that is off is reported after 2 s and retried, instead of holding a run for 42 s; a rejected credential or account is reported once and not retried (FEAT-0027)
- Exit disconnects the shares Launch Deck connected, after the VeraCrypt volumes, and leaves the ones you connected yourself (FEAT-0027, question 50)
- **VeraCrypt mount jobs** (FEAT-0026): a `mount` job with `target = "veracrypt"` mounts a container at its letter with the password or keyfile from the vault, unelevated and with no prompt; a container already at its letter is success; `action = "dismount"` dismounts, never by force
- A keyfile kept in the vault reaches VeraCrypt over a one-time pipe and is never written to disk; a password goes on VeraCrypt's command line, which is logged only as `/p ***` (FEAT-0026, ADR-024)
- A mount due while the vault is locked asks for the vault once and waits; if it stays locked the run is `blocked` and not retried (FEAT-0026, question 47)
- **Exit dismounts every VeraCrypt volume** on the PC unless `[general] dismount_on_exit = false`; a volume with open files stays mounted and is reported (FEAT-0026, question 48)
- New log file `mount.log`; the state database is now version 2 (it remembers the volume each job mounted) and a version 1 one is upgraded at start (FEAT-0026)
- **Run history** (FEAT-0025): every attempt of every run is a row in `state\launchdeck.db`, with a script's output; kept 90 days (`[history] keep_days`), output of successful runs 7 days
- A job that missed a scheduled time while Launch Deck was off now runs once at start (FEAT-0025)
- A run cut off by a crash is recorded as failed at the next start; a damaged history database is set aside and a new one started; one from a newer Launch Deck is refused (FEAT-0025)
- `--self-test` checks the state database without changing it (FEAT-0025)
- `rusqlite` 0.44 (bundled SQLite) added, the last of ADR-029's crates; the release exe is 5.28 MB (FEAT-0017)
- Spec for the run history (`docs/specs/history.md`), ADR-033 (the history thread) and ROADMAP questions 40–46, answered by the owner (FEAT-0025)
- Fixed a test that failed on Forgejo CI, where the service account has no Desktop folder (FEAT-0023)
- **Run Job** in the tray menu (FEAT-0036): lists the enabled jobs and runs the one chosen once, without retries
- The runner pool and the retry policy (FEAT-0024): fired triggers now run, on two to four runner threads. A failed run is retried 3 times (5 for real time, never for a manual run), a delay apart; the next trigger drops pending retries. A job waits for a dependency that is running and is `blocked`, naming it, when the dependency failed or hasn't run. `after` triggers fire when a job ends. A job never runs twice at once. Exit stops running scripts at once. Only inline `cmd` commands run so far
- `config.toml` gains `[retry]` with `scheduled_delay` and `realtime_delay`; the retry counts are fixed (ROADMAP question 36)
- The scheduler (FEAT-0023): `every`, `daily`, `weekly`, `monthly` and cron schedules on the local clock, right across daylight saving and month ends; one thread that sleeps until the next due time; one catch-up run for times missed during a sleep, or none with `catch_up = "skip"`; conditions (`on_ac_power`, `path_exists`, `host_reachable`, `idle_for`) that skip a run with the reason; re-planning after a resume or a clock change. A fired trigger is logged until the runner exists. `every` takes one minute up to 23 hours; a day or more is refused (ROADMAP question 33, open)
- Changed: a mistyped schedule in `jobs.toml` now stops the load at its line and column, and the `network_name` condition is refused until it is built (FEAT-0035)
- The scheduler spec (`docs/specs/scheduler.md`, FEAT-0023) accepted by the owner, with ROADMAP questions 27–32 answered as proposed; FEAT-0035 filed for the `network_name` condition
- The child-process helper (FEAT-0022): every child starts in a Job Object that stops its whole tree on a timeout or when the agent dies, hidden unless asked otherwise, with the last 64 KiB of stdout and stderr captured; `--self-test` now runs `cmd /c echo` through it; a test fails on any other `Command::new`; ROADMAP question 26 added (programs a script leaves running)
- The secret-leak test (FEAT-0021): the real exe's self-test and a crash report, with every log category at `trace`, searched for any `test-password-` fixture as UTF-8 and UTF-16LE; the self-test now starts logging before its vault check
- Dark, Light and System themes for the vault windows and the tray menu, dark by default (FEAT-0034): `[ui] theme` in `config.toml`; ROADMAP question 25 answered by the owner; ADR-032 accepted by the owner (documented Win32 calls only)
- FEAT-0020's running-app check made with the owner (create, silent re-unlock, tray Lock Vault, Exit); FEAT-0019 completed
- ROADMAP question 68 filed from the M1 exit review (2026-12-22) and answered by the owner: changing the master password counts by its library test in M1 and is exercised in the app in M3
- FEAT-0020's remaining app checks made with the owner (2026-12-22): a PC with no saved key asks once, Unlock Vault… after a tray lock, and forgetting this PC; FEAT-0034's unlock window seen in light
- Unlock on this PC and the vault windows (FEAT-0020): DPAPI wraps the vault key per PC and user; the agent asks to create or unlock only when a job uses a vault entry, otherwise the tray offers Create Vault… / Unlock Vault…; Lock Vault in the tray; auto-lock on idle input, Windows lock and sleep, with a silent re-unlock only after a lock the agent made; a `[vault]` section in `config.toml`; the vault body lists remembered PCs; a `vault` log; the agent is per-monitor DPI aware
- ADR-031 accepted by the owner: the short-lived `vault-worker` thread for unlocking
- ROADMAP questions 20–24 answered by the owner (re-unlock after a lock, idle means no input, when the vault window appears, `ask_at_logon` always asks, a saved key stays after switching to an ask mode); FEAT-0033 filed for `--vault-add`
- The vault crate (FEAT-0019): format 1 with Argon2id and XChaCha20-Poly1305, password and recovery-key wraps, `.tmp`/`.bak` saves with crash recovery, container and generic-secret entries, the wrong-password backoff; `--self-test` round-trips a vault in memory; Argon2 is optimised in dev builds
- Vault spec, ADR-030 and the answers to ROADMAP questions 16–19 approved by the owner
- Vault spec drafted for review (FEAT-0019): `docs/specs/vault.md`, ADR-030 (Proposed: format 1, Argon2id 256 MiB × 4 passes) and ROADMAP questions 16–19
- `jobs.toml` loads (FEAT-0018): mount, share and script jobs with triggers, conditions, retry and `depends_on`; every error names the file, line and column, including a cycle, a missing dependency and a misspelt path token; `--self-test` checks it and the agent refuses a broken one. Schema in `docs/specs/jobs.md`
- ADR-029 (M1's dependencies, an own cron parser on `jiff`) accepted by the owner
- ADR-029 drafted (Proposed, FEAT-0017): M1's dependencies with versions and licences; cron expressions get an own parser on `jiff` instead of `croner`, which pulls in the unmaintained `chrono`
- M1 started: exit criteria approved by the owner and recorded in the roadmap; FEAT-0017 to FEAT-0032 filed under task version v0.0.2, with FEAT-0015 moved in from the backlog
- The remaining design ADRs (ADR-002 to ADR-005, ADR-007 to ADR-011, ADR-014, ADR-015) accepted by the owner; ADR-008 and ADR-014 gain dated amendments pointing at ADR-023, ADR-024 and ADR-027
- ADR-006 (shares use the credential Windows saved) and ADR-013 (notifications as tray balloons) accepted by the owner
- ADR-025 to ADR-028 (spikes 3–6) accepted by the owner
- Ledger: the CI/CD checklist row and FEAT-0012's smoke-test and Gate boxes now match what CI runs
- Spike 6 (FEAT-0011) recorded in ADR-028: on Windows 11 tray balloons show as toasts without an AppUserModelID, only a click on the toast itself reaches the app, and Do not disturb drops them; Windows 10 isn't checked yet
- Spike 5 (FEAT-0010) recorded in ADR-027: mouse recording and playback are exact at 100 % and 150 % for a per-monitor-aware process, and an elevated foreground window silently drops injected input, so playback will verify each move
- Filed FEAT-0016 (M3): import FreeFileSync batch jobs as Launch Deck sync jobs; the design gains `ignore_time_shift` for one-hour time shifts
- Spike 4 (FEAT-0009) recorded in ADR-026: change notifications on a share are complete while connected but stop silently after a network drop, so real-time jobs on shares keep a verification scan and re-create their watcher
- Spike 3 (FEAT-0008) recorded in ADR-025: a share connects through the credential Windows has saved, with Launch Deck never seeing the password; the error codes and two calling traps are recorded
- Decided: a container switched to a keyfile gets its key over a one-time named pipe, so no secret is on VeraCrypt's command line; `/p` stays only for containers that keep a password (ADR-024, FEAT-0007)
- Spike 2 (FEAT-0007) recorded in ADR-024: VeraCrypt's `/p` password is readable by any same-user process for the whole run; a keyfile served over a named pipe avoids the command line
- Spike 1 (FEAT-0006) closed by the owner; mounting a real TrueCrypt volume with `/tc` is deferred to FEAT-0015 (M1)
- Decided: TrueCrypt volumes work through installed VeraCrypt 1.25.9; only one VeraCrypt version can run on a PC, and the version is read from the exe's numeric version fields (ROADMAP question 15, ADR-023)
- Changed: mounts use installed VeraCrypt, which mounts unelevated with no prompt (but blocks any other VeraCrypt version on the PC: ROADMAP question 15); the elevated mount-helper task (ADR-020) is dropped as a silent elevation route, so the HKCU `Run` value is again the only write outside the data folder (ADR-023, FEAT-0006)
- Spike 1 (FEAT-0006) recorded in ADR-023: portable VeraCrypt needs admin for every mount and its unelevated exit code is always 0; the owner chose installed VeraCrypt over the helper task (ADR-020), pending a no-prompt check
- The Launch Deck icon on `LaunchDeck.exe`, in the tray and atop the README, with every size built from one source by `scripts/make-icons.py` (FEAT-0014)
- Fixed: log and crash-report redaction now matches folders regardless of letter case, as Windows does (FEAT-0003)
- ADR-022 proposes M0's dependencies and the tray on the raw Windows API; ADR-001 and ADR-012 are back to Proposed until the owner approves them
- The tray icon with Open Settings (a placeholder until M3), Pause All and Exit; one copy per Windows session, with a second launch handing over to the first; a dead run's icon removed on the next start; session lock and unlock logged (FEAT-0005)
- The command line: `--data-dir`, `--agent`, `--version`, `--help` and `--self-test` (data folder, `config.toml`, logging); mistakes are named and exit 2; the release exe prints to the console that started it, or shows a message box when there is none (FEAT-0004)
- `config.toml` is read at start: `format` and `[log]` (`redact`, `keep_days`, `[log.levels]`), with errors that name the file and line (FEAT-0004)
- Logging by category (activity, error, scheduler, supervisor, perf) on a background thread, with size-based rotation, dropped-line notes, redaction of the data, exe and profile folders and of fields marked secret, and a crash report on panic that keeps the newest 20 (FEAT-0003)
- The data folder: `LaunchDeckData` beside the exe or `--data-dir`, proven writable with a unique probe file, refused with a message naming the folder (and no fallback) when it isn't, and `logs`, `crash`, `state` made inside it (FEAT-0002)
- The executable is named `LaunchDeck.exe`, in the build, the release assets, the scripts and the docs (CR-0001, ADR-021 amended)
- The Cargo workspace: `apps/launchdeck` and the `launchdeck-core`, `-platform-win` and `-log` crates, with a release exe that is GUI-subsystem and statically linked, and placeholder `--version`/`--self-test` (FEAT-0001)
- CI/CD for Forgejo and the GitHub mirror: gate workflows on both (plus a Linux clippy and test job on GitHub), release workflows that plan, bump, build, sign, publish, verify and mirror, and the release scripts behind them; publishing stays off until the owner turns it on (ADR-021, `docs/CI-CD.md`, FEAT-0012)
- Fixed: the CI/CD guide said Forgejo shows notices and warnings on the run; it shows them only in the step's log, and the guide now names the step to open (`docs/CI-CD.md`, FEAT-0012)
- Setup guide for the release-signing key and the GitHub mirror token on both forges (`docs/CI-CD.md`, `keys/README.md`)
- Open question 14 added to the roadmap: when releases start
- Proposal, design and roadmap written from `Ideas.md` (`docs/PROPOSAL.md`, `docs/DESIGN.md`, `docs/ROADMAP.md`)
- Design: jobs (mount, sync, macro) with triggers, conditions, dependencies and a retry policy of 3 attempts per scheduled run and 5 per real-time run
- Design: an encrypted vault (Argon2id + XChaCha20-Poly1305) for container passwords; network passwords stay in Windows Credential Manager
- Design: VeraCrypt mounting at startup with a startup journal, so a supervisor restart resumes an unfinished mount without mounting twice
- Design: sync with Mirror, Contribute, Backup and Two-way modes, metadata/hash/state change detection, one source to many targets, real time with a polling fallback for shares, and safety guards (target identity marker, empty-source and mass-deletion guards, versions folder, dry run)
- Design: script macros for cmd, batch, PowerShell, Python, Node.js, Java, cargo and custom interpreters; mouse-only input macros with a review table before saving; keep-awake and anti-idle modes
- Design: logs by category, run history, and a daily error digest by job type for today and yesterday
- Design decision: CRDT and Operational Transformation are non-goals for folder sync, and rolling-checksum delta moves to M5 (PROPOSAL §4, ADR-010)
- Agent scaffolding adapted from Zenith Desklet: `CLAUDE.md` project section, `.claude/` rules, commands, agents and templates
- Ledger files: `docs/TASKS.md` (M0 filed as FEAT-0001–FEAT-0011), `docs/CHECKLIST.md`, `docs/GOTCHAS.md`, `docs/DECISIONS.md` (ADR-001–ADR-015)
- Repository config: `.gitattributes`, `rust-toolchain.toml`, `.cargo/config.toml`, `deny.toml`
- Open questions answered by the owner: the vault unlocks without asking through a per-PC DPAPI wrap (ADR-016); mounts that need admin rights run unattended through an on-demand Task Scheduler task approved once, with only a narrow mount helper elevated (ADR-020, superseding ADR-017, which had misread the answer); TrueCrypt only through an older VeraCrypt the user points at (ADR-008 amended); missed schedules run once, staggered; two-way conflicts keep both; deleted files go to the versions folder on every target for 30 days; keep-awake is the default anti-idle mode; no keyboard input in v1 and never a keyboard recorder (ADR-014 amended); portable runtimes looked up read-only in `LaunchDeckData\runtimes\`; Windows 10 22H2 and Windows 11 supported (ADR-019); hosting as the sibling projects (ADR-018); English only; the digest at start and daily at 09:00
