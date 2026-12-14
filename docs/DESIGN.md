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
| Schedules | own schedule types plus `croner` for cron expressions | `cron`, `job_scheduler` | Simple types cover most needs; cron for the rest. No async. |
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
| `--autostart` | Started by Windows at logon: waits for the start delay, then runs the startup sequence (§12.1). |
| `--safe-mode` | Agent with every trigger off except manual; nothing runs by itself (§12.3). |
| `--run "<job name or id>"` | Ask the running agent to run a job now; exit 0 when it was queued. Starts nothing itself. |
| `--dismount-all` | Ask the running agent to dismount every container (the panic action). |
| `--mount-helper` | Only ever started by the elevated Task Scheduler task (§5.3): connects to the agent's pipe, performs one mount or dismount request, exits. Refuses to run without a verified agent on the other end. |
| `--self-test` | Headless smoke check for CI and the gate: resolve the data folder, start logging, load and validate `config.toml` and `jobs.toml`, open the state database, round-trip a vault in memory with a test password, plan a dry-run sync between two temporary folders, run a `cmd /c echo` macro, exit non-zero on any failure. No window, no tray icon, no real mount. One flushed line per check, named before its verdict. |
| `--version`, `--help` | Print and exit. |

M0 has `--data-dir`, `--agent`, `--version`, `--help` and `--self-test`; until the supervisor arrives (M1), a run with no flag is the agent. An unknown option, a mode given twice or a `--data-dir` without a folder exits 2 and names the mistake. A release build has no console of its own: `--version`, `--help` and `--self-test` attach to the console of whoever started them, and a usage or startup error with no console is shown in a message box (never by `--self-test`). At M0 the self-test runs data folder → `config.toml` → logging, since logging takes its settings from the config.

**Threads inside the agent**

| Thread | Responsibility |
|---|---|
| **UI thread** (main) | Win32 message loop: tray icon and menu, notifications, hotkeys (`RegisterHotKey`), session events (lock, logoff, sleep, resume). Never blocks. |
| **Scheduler thread** | A min-heap of `(next_due, job_id)`, the dependency graph, retry timers. Waits on a condition variable with a bounded timeout; re-plans after resume and clock changes. |
| **Runner pool** (2–4 threads) | Executes runs: mounts, sync passes, script processes. A sync job's copy work runs here. |
| **Watcher thread** | Owns the `notify` watchers; debounces events and turns them into run requests. |
| **Input thread** | Only while recording or playing an input macro: owns the low-level mouse hook (`WH_MOUSE_LL`), which needs its own message loop, and the `SendInput` playback. Exits when idle. |
| **IPC thread** | Named-pipe server for the settings process, `--run`, `--dismount-all` and the supervisor heartbeat. |
| **Log thread** | Writes log lines from a bounded channel (§13). |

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

Every job has: `id` (stable, generated), `name` (unique, user-chosen), `enabled`, `kind`, `triggers`, `conditions`, `depends_on`, `retry`, `notify`, and kind-specific settings. Jobs live in `jobs.toml` (§10.3).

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

**Missed schedules ✔ Decided (Q4).** If a `schedule` trigger's time passed while the PC was off or asleep, the job runs **once** after the startup sequence (not once per missed slot), staggered by 10 s per job. Per job: `catch_up = "once" | "skip"`.

### 4.3 Conditions and dependencies

- **Conditions** are checked when a trigger fires: `on_ac_power`, `path_exists`, `host_reachable` (TCP connect to port 445 with a 2 s timeout), `idle_for` (`GetLastInputInfo`), `network_name`. A failed condition records a `skipped` run with the reason — it is not an error and is not retried.
- **Dependencies** (`depends_on = ["j-7f3a", "j-2b19"]`) name jobs by their stable `id`, never by `name`, so renaming a job never breaks a chain; the settings app shows and picks them by name. They gate a run until each named job has succeeded **in this session** (for `mount`) or **in its latest run** (for others). If a dependency failed for good, the dependent run is recorded as `blocked`, with the dependency named.
- The dependency graph is checked for cycles when `jobs.toml` loads; a cycle is a load error naming the jobs.

### 4.4 Retry policy

From the idea, made explicit. "Retry only three times" is read as **three retries after the first attempt** (up to 4 attempts in all; 6 for real time) — if the owner meant three attempts in total, the numbers below drop by one.

| Trigger type | Attempts after the first failure | Delay between attempts |
|---|---|---|
| `schedule`, `at_startup`, `after`, `on_event` | **3** | user-set, default 60 s |
| `realtime` | **5** | user-set, default 15 s |
| `manual`, `hotkey` | 0 (the user is watching) | — |

- Both delays are global defaults in `config.toml` (`[retry]`) and can be overridden per job.
- "For that scheduled time": the retries belong to one scheduled slot. If the next slot arrives while retries are still pending, the pending retries are dropped and logged, and the new slot starts with a fresh count.
- Only **retryable** failures retry: I/O errors, a share or host unreachable, a locked file, a non-zero script exit (unless the job lists that exit code as final). A configuration error, a wrong password or a mass-deletion stop does **not** retry — retrying them only repeats the harm or the lock-out.

### 4.5 Runs and outcomes

A run record: `run_id`, `job_id`, `trigger`, `attempt` (1–6), `started_at`, `ended_at`, `outcome`, `summary` (for sync: files copied, updated, deleted, versioned, skipped, bytes; for scripts: exit code), and `error` (category + message).

Outcomes: `success` · `warning` (finished, with skipped items) · `failure` · `skipped` (condition false) · `blocked` (dependency) · `cancelled` (user or shutdown) · `stopped` (a guard stopped it: mass deletion, missing target marker).

---

## 5. Windows platform layer

All of it lives in `launchdeck-platform-win` (§17).

### 5.1 Start with Windows

- A value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` pointing at the exe with `--autostart`, written only while the option is on, deleted when it is turned off, and refreshed on every start if the portable folder moved.
- `...\Explorer\StartupApproved\Run` is read so the settings page can say "Disabled in Task Manager" instead of silently re-enabling.
- Start delay, default 10 s after logon.
- If mounting needs elevation (**⚗ SPIKE**, §5.6), the HKCU `Run` value cannot provide it. **✔ Decided (Q2, ADR-020):** elevated mounts run unattended through an on-demand Task Scheduler task that the user approves once (§5.3). That task is the second, opt-in write outside the data folder; the agent itself still starts unelevated from the `Run` value.

### 5.2 Network shares and Credential Manager

- Launch Deck **never stores network passwords**. The user saves them in Windows Credential Manager (or the settings app opens the Windows dialog for it).
- Connecting a share: `WNetAddConnection2W` with `NULL` user and password, so Windows uses the saved credential for that server, optionally mapping a drive letter. Always `CONNECT_TEMPORARY`: a persistent mapping would write `HKCU\Network\<letter>`, a second write outside the data folder, and the agent re-connects at every start anyway.
- **⚗ SPIKE:** domain-password credentials (`CRED_TYPE_DOMAIN_PASSWORD`) cannot be read back by user processes — `CredReadW` returns the entry but not the password. The design relies on Windows applying them itself; the spike proves this for a NAS share with a saved credential, and for a generic credential (`CRED_TYPE_GENERIC`, readable) passed explicitly as a fallback.
- Reachability check before any sync to a UNC path: TCP 445 with a timeout, then `GetFileAttributesW` on the share root.

### 5.3 Encrypted containers (VeraCrypt)

- Driven through `VeraCrypt.exe` command line (`/v <volume> /l <letter> /q /s /p <password> /pim /hash /k <keyfile> /m ro /m rm /a`), and `/d <letter>` to dismount. Located from the uninstall registry entry (read-only), `%ProgramFiles%\VeraCrypt`, or a path the user sets (for a portable VeraCrypt).
- Exit codes and the volume appearing (drive letter present and its volume serial matching the last mount) are both checked; a zero exit without the drive is a failure.
- **⚗ SPIKE:** whether mounting needs elevation on a normal VeraCrypt install; whether `/p` on the command line is readable by other processes of the same user (it is, through the process command line, for the life of the process — the spike measures how long that window is); whether VeraCrypt 1.26 still mounts TrueCrypt volumes (TrueCrypt mode is reported removed in 1.26; spike 1 confirms).
- **Elevation ✔ Decided (Q2, ADR-020): unattended, no prompt at mount time.** Only needed if spike 1 shows VeraCrypt mounting needs admin rights; if it doesn't, none of this exists.
  - **One-time setup, with consent.** Windows never grants admin rights without an administrator approving once — anything else would be a UAC bypass. So turning on **Mount without prompts** (Settings → Mounts & Shares, offered the first time a mount needs elevation) shows **one** UAC prompt, during which Launch Deck registers a Task Scheduler task `\LaunchDeck\MountHelper-<hash of exe path>`: principal the current user, interactive logon, **Run with highest privileges**, no trigger (on demand only), action `LaunchDeck.exe --mount-helper --data-dir <data folder>`. After that, mounts need no prompt, at logon or later.
  - **Only the mount runs elevated, not the agent.** The agent stays unelevated and starts the task on demand through the Task Scheduler API (a user may run their own task). Running the whole agent elevated was rejected: drives and shares mapped by an elevated process are invisible to the user's unelevated Explorer and apps (separate logon sessions), and every script macro would run as admin too.
  - **The helper is a narrow broker.** `--mount-helper` connects back to the agent's named pipe, checks the pipe server is `LaunchDeck.exe` at the registered path running as the same user (`GetNamedPipeServerProcessId`), accepts only `mount` and `dismount` requests with structured fields (volume path, letter, PIM, hash, keyfile paths, read-only, TrueCrypt flag), builds the VeraCrypt command line itself from those fields, returns the exit code and whether the volume appeared, and exits. It never runs anything else and never takes a raw command line. The password reaches it over the pipe only, never as a task argument.
  - **Portable folder moved or copied.** The task names the exe path it was registered for. If the agent finds no task for its own path, elevated mounts are `blocked` with "Mount without prompts isn't set up on this PC for this folder" and a one-click re-setup (one UAC prompt). Turning the option off, or **Remove Launch Deck from this PC**, deletes the task.
  - Without the option on, an elevated mount falls back to a UAC prompt per mount (`ShellExecuteExW` `runas`); a declined prompt is `cancelled`, not retried.
- **TrueCrypt ✔ Decided (Q3).** Supported only through an older VeraCrypt (1.25.9 or earlier, which still has TrueCrypt mode `/tc`) that the user points at, per mount job: `veracrypt_path` plus `truecrypt = true`. The agent reads the chosen exe's file version and refuses `truecrypt = true` with a VeraCrypt that lacks TrueCrypt mode, naming the version it found. The settings page warns that an older VeraCrypt lacks later security fixes and suggests converting the volume to VeraCrypt format. Spike 1 confirms the cut-off version.
- Keyfiles: paths to keyfiles are stored in the vault entry, not the password; a keyfile on a removable drive is resolved through path tokens (§10.4).

### 5.4 Input hooks and injection

- Recording: `SetWindowsHookExW(WH_MOUSE_LL)` on the input thread, which runs its own message loop while recording. Mouse buttons and positions only — **no keyboard hook** (PROPOSAL §4).
- Playback: `SendInput` with absolute coordinates normalised to the virtual desktop (`MOUSEEVENTF_VIRTUALDESK`), so multi-monitor and negative coordinates work.
- **UIPI:** injected input does not reach windows of higher integrity (an elevated app). The editor checks the window under each recorded point and warns.
- Coordinates are recorded in physical pixels with the monitor and its DPI; playback warns if the monitor layout changed since recording (§9.2).

### 5.5 Tray, notifications and session events

- Tray icon with state: idle, running, error since last look, vault locked, safe mode.
- **Notifications** use the tray icon's balloon (`NIF_INFO`), which Windows 10/11 shows as a toast without registering an AppUserModelID — registering one would be a registry write outside the data folder. Clicking it opens the relevant page of Settings.
- Session events (`WTSRegisterSessionNotification`, `WM_POWERBROADCAST`) on a hidden top-level window on the UI thread — not a message-only window, which never receives broadcasts.
- That window (class `LaunchDeckAgentWindow`, `WS_POPUP`, never shown) owns the icon as id 1. Its handle is written to `state\tray-window.txt` and deleted on a clean exit; the next start removes the icon of a handle that is no longer a window. A second launch finds the window by its class and posts it a hand-over message, which opens Settings. The icon is re-added when Explorer restarts (`TaskbarCreated`). Menu: **Open Settings**, **Pause All** (ticked while paused; the tooltip adds "(paused)"), **Exit**; a double-click opens Settings. The icon is the exe's own (resource id 1, from `assets/icon/LaunchDeck.ico`), loaded at the small-icon size for the DPI, so the tray gets the 16, 20, 24 or 32 px image; the state icons arrive with M3.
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

- One file, `LaunchDeckData\vault\vault.ldv`, plus `vault.ldv.bak` (the previous good version).
- Header (plain): magic `LDVAULT`, format version, KDF id and parameters (Argon2id, default **m = 64 MiB, t = 3, p = 1**, tuned in M1 to take ~0.5–1 s on the target machine), 16-byte salt, the **wrapped vault key** with its own 24-byte **wrap nonce**, and the 24-byte **body nonce**.
- Body: the entries as TOML, encrypted with **XChaCha20-Poly1305** under the vault key; the whole header is the body's associated data, so tampering with any header field (KDF parameters included) fails authentication.
- Key hierarchy: master password → Argon2id → **key-encryption key** → unwraps (XChaCha20-Poly1305, wrap nonce) a random 256-bit **vault key**. Changing the master password changes the salt and the wrapped key, so the header changes and the body is re-encrypted with a fresh body nonce in the same save — cheap at vault size. The optional DPAPI unlock (§6.2) is a second wrapping of the same vault key, stored outside the header so it can be added or removed per PC.
- Every save writes fresh nonces, writes `vault.ldv.tmp`, flushes, renames over `vault.ldv`, keeping the old file as `.bak`.

### 6.2 Unlocking ✔ Decided (Q1)

The owner chose **unlock without asking** as the default.

| Mode | How | Portable? | Default |
|---|---|---|---|
| **Unlock on this PC without asking** | The vault key is also wrapped with DPAPI (`CryptProtectData`, current Windows user) into `vault\dpapi-<machine-sid-hash>.bin`. At startup the agent unwraps it with no prompt. | Per PC: the DPAPI wrap only opens for that Windows user on that PC | **Yes** |
| **Ask at logon** | The agent shows a small unlock window before the startup sequence; jobs that need the vault wait. | Yes | Option |
| **Ask when needed** | Unlock only when a job that needs it runs. | Yes | Option |

- **First start on a PC** (no DPAPI file for this machine and user, for example right after copying the folder to another PC): the agent asks for the master password **once**, then writes this PC's DPAPI wrap so later logons unlock without asking. The unlock window says it will do this, with a "Don't remember on this PC" box.
- The master password is still the root: it creates the vault, opens it on any new PC, and changes the per-PC wraps. Changing the master password keeps every DPAPI wrap valid (they wrap the vault key, not the password).
- **Settings → Vault** lists the PCs this vault is remembered on (machine name and date, stored inside the encrypted vault) and can forget the current one. A wrap left on a PC the user no longer has only opens for that Windows account on that machine.
- The trade-off is stated on the Vault page: anyone who can sign in as this Windows user on this PC can use the vault without the master password.

- Wrong password: three tries, then a 30 s wait, doubling. Never a lock-out that deletes anything.
- **Auto-lock:** after N minutes idle (default off), on Windows lock (default off), on sleep (default on). Locking zeroizes the key; mounted volumes stay mounted unless "dismount on lock" is set.
- A forgotten master password is unrecoverable, and the vault-creation screen says so. An optional **recovery key** (random, shown once, to print) wraps the vault key too.

### 6.3 Contents

| Entry type | Fields |
|---|---|
| `container` | volume path, password, PIM, hash, keyfile paths, notes |
| `generic_secret` | name, value — for scripts that need a token; passed to the script as an environment variable it names, never as an argument |

The vault holds **no** network passwords (§5.2).

### 6.4 Secrets in memory

- Secrets are `secrecy::SecretString`/`SecretBox` (zeroized on drop, no `Display`/`Debug` that prints them).
- The unlocked vault key lives only in the agent. The settings process asks the agent over IPC for a vault *operation* (add, change, delete an entry); it never receives the vault key, and receives an entry's secret only when the user clicks "Show" on it.
- A secret handed to a child process is the weakest point (§5.3, §9.1). It goes through stdin or an environment variable where the program allows; VeraCrypt's `/p` is the documented exception.

---

## 7. Secure mounts

- A `mount` job has `target = "veracrypt"` (volume) or `target = "share"` (network share), an `action = "mount" | "dismount"` and settings from §5.2/§5.3.
- **Idempotent.** Before mounting, the runner checks whether the volume is already mounted at the chosen letter (volume serial recorded at the last successful mount). Already mounted → `success` with "already mounted", no second mount. A letter taken by something else → `failure` naming what holds it.
- **The startup journal.** Each `at_startup` run writes its state (`pending`, `running`, `done`, `failed`) to `state\startup-journal.toml` before and after. After a crash, the restarted agent reads the journal and resumes from the first job not `done` (§12.3) — the "if the secured folder script is not done, run it again" requirement.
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

1. **Metadata** — size and last-write time (with a 2 s tolerance for FAT/exFAT and some NAS file systems). Fast; the default.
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
- **Network shares (⚗ SPIKE 4):** until the spike shows the watcher is reliable on SMB, a real-time job whose watched side is a UNC path also runs a **periodic verification scan** (default every 5 minutes, metadata only). The settings app labels such jobs "real time (verified every 5 min)".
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
| Batch | `.bat`, `.cmd` | `%ComSpec% /c` |
| PowerShell 5.1 | `.ps1` | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File` (Bypass for this process only, stated in the UI) |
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
- stdout and stderr are captured (UTF-8, falling back to the console code page), kept as the run's last 64 KiB in the history, and written line by line to the `macro` log category.
- Optional **run as admin** per job: launched through `ShellExecuteExW` with `runas`, which shows a UAC prompt every time. Output capture is not available for elevated runs, and the UI says so.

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

[vault]
unlock = "this_pc"             # this_pc (DPAPI, asks once per new PC) | ask_at_logon | ask_when_needed
auto_lock_idle = "0m"          # 0 = never
lock_on_windows_lock = false
lock_on_sleep = true

[retry]
scheduled_attempts = 3
scheduled_delay = "60s"
realtime_attempts = 5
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
| **Mounts & Shares** | Containers and shares, mount/dismount now, VeraCrypt location, Credential Manager status per share, **Mount without prompts** (set up, re-set up after a move, remove — §5.3) |
| **History** | Run history with filters (job, kind, outcome, date), output of a script run, export CSV |
| **Logs** | Live tail by category and level, per-category level, Open folder, Export (redacted) |
| **Startup & Recovery** | Start with Windows, start delay, startup sequence order (from dependencies), crash history, safe mode state |
| **Notifications** | Digest mode and time, per-job notify on failure |
| **About** | Version, data folder, update check (M5), licences |

Rules: every list has empty, loading and error states; every destructive action (delete a job, delete a vault entry, restore versions over current files, force dismount) has a confirmation that says what will happen and whether it can be undone.

---

## 12. Startup, supervisor and recovery

### 12.1 Startup sequence

1. Supervisor starts (at logon with `--autostart`, after the start delay), takes the mutex, spawns the agent.
2. Agent resolves the data folder, starts logging, loads config and jobs (falling back to `state\last-good\` on a parse error, logged).
3. Tray icon appears; the digest is shown if due (§13.3).
4. Vault unlock per §6.2 — jobs that don't need the vault start right away; the rest wait.
5. `at_startup` jobs run in dependency order, each journalled (§7).
6. Catch-up runs for missed schedules (§4.2), then real-time watchers start.

### 12.2 Supervisor

As in the owner's sibling projects:

- Watches the agent's process handle and a heartbeat over the pipe every 5 s (sent by the UI thread, so a frozen message loop counts as a hang).
- Crash (non-zero exit without the clean-exit message) → backoff 1 s, 2 s, 5 s, 10 s, 30 s → respawn.
- Hang (no heartbeat for 30 s) → terminate, crash report, respawn.
- Clean exit (tray **Exit**, logoff, shutdown) → the supervisor exits too.
- The user is told with one balloon per 10 minutes at most: "Launch Deck restarted after a problem — View report".

### 12.3 Resuming and safe mode

- **Resume.** A restarted agent reads `startup-journal.toml`: jobs `done` are skipped; jobs `running` or `pending` run again (mount jobs are idempotent by §7, so a mount that actually completed is detected rather than repeated). Sync runs interrupted mid-pass are re-planned from the state DB; leftover `.ldtmp` files are removed.
- **Safe mode.** `max_restarts` crashes within `crash_window` (3 in 2 min) → the agent restarts with `--safe-mode`: only manual triggers, real-time watchers off, input macros off. A notice names the job running in the crashing span (from the crash report's `tracing` span) with **Disable that job** / **Try again**.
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

Every run (§4.5) is a row in `state\launchdeck.db`, kept 90 days (configurable). The History page and the digest both read from it — logs are for diagnosis, history is the record.

### 13.3 The daily error digest

The idea: "User will be notified if there is an error of each item type for that day or previous day."

- **When:** at agent start (covering since the last digest shown) and daily at `digest_time` (default 09:00), per `config.toml [notify]`.
- **What:** failures grouped by **job type** (mount, sync, script macro, input macro, keep-awake, vault) for **today** and **yesterday**: "Yesterday: 2 sync jobs failed (Work → NAS ×3 attempts), 1 script failed. Today: no errors." Runs that failed and later succeeded on retry are counted as recovered, not failed.
- **How:** one tray balloon; clicking opens History filtered to those runs. Nothing to report → no notification.
- Optional per-job **notify on failure** for jobs where a day is too long to wait.

### 13.4 Privacy

No secret ever reaches a log: vault values are `secrecy` types; mount command lines are redacted (`/p ***`); environment variables injected from the vault are never logged; a test asserts that the test passwords appear in no log or crash report written during the test run. With `redact = true`, user profile paths become `<home>`. Nothing is uploaded; **Export logs** builds a redacted zip for the user.

---

## 14. Security model

| Asset | Threat | Defence |
|---|---|---|
| Container passwords | Disk theft or copy of the data folder | Vault: Argon2id + XChaCha20-Poly1305; nothing in plain text on disk |
| Container passwords | Another process of the same user | Short-lived exposure in VeraCrypt's command line (measured in spike 2, documented); key never leaves the agent; vault auto-lock |
| Network passwords | Launch Deck storing them | It doesn't: Credential Manager does (§5.2) |
| Vault key in memory | Swap, crash dumps | `zeroize` on lock; no minidumps by default; crash reports contain no secrets |
| Mirror target | Wrong disk, unmounted volume, empty source | Identity marker, empty-source and mass-deletion guards, versions (§8.4) |
| User's input | A recorded macro capturing typed passwords | Mouse only; no keyboard hook (PROPOSAL §4) |
| Scripts | Running something the user didn't intend | Only scripts the user configured; no remote job sources; imports of settings show every job and command before enabling, all imported jobs disabled until reviewed |
| Container passwords | Someone using this Windows account on a PC where the vault is remembered | Accepted trade-off of the default unlock mode (§6.2, Q1): stated on the Vault page; the PC can be forgotten; auto-lock still applies |
| Elevation | Admin rights used for more than intended | Admin rights only after the user approves the mount-helper task once (ADR-020); the helper accepts only structured mount/dismount requests from a verified agent and builds VeraCrypt's arguments itself; the agent and every script stay unelevated; a script's own "run as admin" always shows UAC |
| Updates (M5) | Tampered download | SHA-256 + minisign verified before the supervisor swaps the exe |

**Settings export/import:** `.ldpack` (zip) with `config.toml`, `jobs.toml`, `macros\` and optionally `vault.ldv` (still encrypted, only with the user's explicit tick). Import shows the full job list with commands and paths, imports everything **disabled**, and rejects zip-slip paths.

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

A `perf-smoke` test (from M1) runs the agent with a fixed `jobs.toml` for 60 s and samples `GetProcessMemoryInfo` and CPU time; CI fails above budget + 20 %.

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
- **Secret-leak test:** a full self-test run with known test passwords, then grep every file under the data folder and the captured output for them.
- **Platform integration (Windows CI):** autostart on/off/moved against a test registry key path (never the developer's real `Run` value); Job Object kills a process tree; a test VeraCrypt container mount/dismount where VeraCrypt is installed (skipped otherwise, and reported as not run); `SetThreadExecutionState` set and cleared.
- **Supervisor tests:** a test agent that panics, hangs or exits on command — restart, backoff, hang detection, safe mode, startup-journal resume without a double mount.
- **No test opens a window or sends real input to the desktop**; input playback is tested against a recorded `SendInput` call list.
- **Perf smoke:** §15.
- **Mount helper (ADR-020):** refuses a pipe server that isn't the registered `LaunchDeck.exe`; refuses any request but structured mount/dismount; never puts a field into VeraCrypt's arguments unescaped. Tests run the helper unelevated against a fake VeraCrypt exe; the real task is checked by hand.
- **Fuzzing (`cargo fuzz`):** the TOML loaders, the vault parser, the `.ldpack` importer, the mount helper's request parser.
