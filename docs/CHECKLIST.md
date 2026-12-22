# Launch Deck — implementation checklist

States: `Completed` · `In-Progress` · `Pending`. Update a line only after the
work is verified (checks pass and the feature was exercised in the running
app).

The rows come from the milestones in [ROADMAP.md](ROADMAP.md); the exit
criteria under each heading are that milestone's own, and no row in a
milestone may read `Completed` until they all hold. The work itself, by id, is
in [TASKS.md](TASKS.md).

Last updated: 2026-12-13

## Planning
> **Done when:** the proposal, design and roadmap are written and reviewed by the owner, the open questions are answered, and the scaffolding points only at files that exist.

| Item | State | Notes |
|---|---|---|
| Proposal | Completed | `docs/PROPOSAL.md`, from `Ideas.md` |
| Design | Completed | `docs/DESIGN.md` §1–§18: jobs and triggers (§4), platform layer and spikes (§5), vault (§6), mounts (§7), sync (§8), macros (§9), supervisor (§12), logging and digest (§13), security model (§14) |
| Roadmap and open questions | Completed | `docs/ROADMAP.md`, M0–M5, thirteen open questions |
| Owner review of proposal and design | Pending | |
| Open questions answered | Completed | All thirteen, 2026-12-13 — `docs/ROADMAP.md` → Open questions; ADR-016–020 added (ADR-017 superseded by ADR-020), ADR-004, -008 and -014 amended |
| Agent scaffolding adapted from Zenith Desklet | Completed | `CLAUDE.md`, `.claude/` (rules, commands, agents, templates) |
| Ledger files | Completed | `docs/TASKS.md` (M0 filed as FEAT-0001–0011), this file, `docs/CHANGELOG.md`, `docs/GOTCHAS.md`, `docs/DECISIONS.md` (ADR-001–015 Proposed, ADR-016, -018–020 Accepted, ADR-017 Superseded) |
| Repository config | Completed | `.gitignore`, `.gitattributes`, `rust-toolchain.toml`, `.cargo/config.toml`, `deny.toml`, `LICENSE` (MIT). Not a git repository yet |

## M0 — Foundation and platform spikes
> **Exit criteria:** the agent idles in the tray at < 15 MB and ~0 % CPU; `--self-test` passes; the gate is green; every spike's finding is recorded as an ADR in DECISIONS.md, and spike 1 has settled whether mounts need admin rights (and, if so, proven the mount-helper task) and which VeraCrypt versions still mount TrueCrypt volumes (decided Q2, Q3).

| Item | State | Notes |
|---|---|---|
| Cargo workspace skeleton | In-Progress | FEAT-0001: gate green; release exe passes the smoke test and imports no VC++ runtime DLL; **not made:** a run on a machine without the VC++ redistributable |
| Executable named `LaunchDeck.exe` | Completed | CR-0001: binary, scripts, workflows, ADR-021 assets, docs and rules renamed; smoke test passes on `LaunchDeck.exe` |
| Portable data folder | Completed | FEAT-0002: tests (incl. eight threads at once); `--self-test --data-dir ./tmp-data` made the subtree; an ACL-denied folder was refused and left empty |
| Logging, crash report, redaction | Completed | FEAT-0003: 14 tests (routing, levels, spans, rotation, drops, secret fields, path redaction, crash report); self-test logs and verifies a line; a debug-only panic wrote a redacted crash report |
| Command line and `--self-test` | Completed | FEAT-0004: parser tests and six tests through the real exe; release exe checked in a PowerShell tab (`--version`, `--self-test`, an unknown option) |
| Tray icon and single instance | In-Progress | FEAT-0005: menu, Pause All, Open Settings and Exit checked by hand; second launch hands over; idle 2.20 MB private / 0.0 ms CPU in 60 s; lock and unlock logged; **not made:** sleep and resume, and a real dead-icon removal (Explorer here drops a killed run's icon itself) |
| Spike: VeraCrypt non-elevated mount | Completed | FEAT-0006, ADR-023: installed VeraCrypt mounts unelevated with 0 UAC prompts and real exit codes; helper task dropped; question 15 answered (installed 1.25.9). 1.26 rejects `/tc`, 1.25.9 accepts it. **Not made, deferred by the owner to FEAT-0015 (M1):** a real TrueCrypt volume mounted with `/tc`; also not made: a cold start after a reboot |
| Spike: `/p` password exposure | In-Progress | FEAT-0007, ADR-024 (Accepted: a pipe keyfile, with `/p` only for volumes that keep a password): `/p` is readable for the whole run (1.5 s mount, 12.8 s wrong password); the pipe keyfile mounted with no secret on the command line. **Not made:** what VeraCrypt 1.26 offers (not installed) |
| Spike: shares with saved credentials | In-Progress | FEAT-0008, ADR-025 (Accepted): NULL credentials connect through the saved domain credential (0.04 s), and the password is never readable; codes 1219 / 1326 / 67 recorded. **Not made:** "no credential" (it would make a failed logon on the owner's PC); the generic-credential fallback (not needed) |
| Spike: `notify` on SMB | In-Progress | FEAT-0009, ADR-026 (Accepted): 1,000 of 1,000 events of every kind on the share, including changes made on the serving PC; after a ~30 s network drop the watcher went silent for good with no error, so share jobs keep the 5-minute verification scan and re-create the watcher. **Not made:** a drop on this PC's side, a NAS, buffer overflow |
| Spike: mouse hook and `SendInput` | In-Progress | FEAT-0010, ADR-027 (Accepted): exact at 100 % and 150 % as a per-monitor-aware v2 process (0 of 5 when DPI-unaware); an elevated foreground window silently drops all injected input, so playback verifies each move. **Not made:** a second monitor (negative coordinates) |
| Spike: tray-balloon notifications | In-Progress | FEAT-0011, ADR-028 (Accepted): on Windows 11 the balloon shows as a toast and is kept in the notification centre; a toast click reaches the agent and a notification-centre click doesn't; Do not disturb drops it at once. **Not made:** Windows 10 22H2 |
| CI/CD workflows | In-Progress | FEAT-0012: runs on every push to both forges (ADR-021, docs/CI-CD.md); GitHub CI green through `ff210fb` with the full Rust gate and the smoke test. **Not made:** a published release (publishing stays off until Q14) |

## M1 — Job engine, vault, secure mounts, script macros, supervisor
> **Exit criteria:** confirmed by the owner on 2026-12-15; see docs/ROADMAP.md → M1. Started 2026-12-15 on `feat/m1-job-engine` while M0 is still open (the owner's decision).

| Item | State | Notes |
|---|---|---|
| Job model, `jobs.toml`, dependency graph | Completed |FEAT-0018 |
| Scheduler, conditions, catch-up | Completed | FEAT-0023: schedules, the scheduler thread, conditions and catch-up are built and tested; in the agent a job due every minute ran 9 and 15 ms late, and over 40 idle seconds only the UI thread woke, for the 5 s supervisor heartbeat (2026-12-21) |
| Runner and retry policy | Completed | FEAT-0024: the pool, retries, the dependency gate and `after` triggers; in the agent a failing script was retried 3 times, blocked its dependant and set off its `after` job. FEAT-0036: the tray's **Run Job** menu starts a manual run, tried once and never retried; checked by the owner in dark and light and at 150 % |
| Run history | Completed | FEAT-0025: every attempt is a row in `state\launchdeck.db`, written by the `history` thread; in the agent, rows for success, retries, skipped and blocked runs, a killed run recorded as failed, catch-up after being off, a newer database refused and a damaged one set aside |
| Vault and unlock window | In-Progress |FEAT-0017, FEAT-0019, FEAT-0020. FEAT-0033: `--vault-add` and the add window built; in the app a keyfile entry and a password-and-keyfile entry were added and were there after a restart, mismatched passwords were refused, and Lock Vault closed the open window (2026-12-21); FEAT-0033 Completed. FEAT-0020: on 2026-12-22 a PC with no saved key asked once, a restart didn't ask, Unlock Vault… after a tray lock worked, and unticking Remember on This PC forgot the PC; **not made:** a wrap from another Windows user, 150 % and 200 % |
| Mount jobs (VeraCrypt, shares) | In-Progress | FEAT-0026: VeraCrypt mounts built and tested against installed 1.25.9 with test containers; in the agent a password container and a keyfile container mounted with no prompt, were recognised after a restart and were dismounted on Exit. On 2026-12-21 a test container mounted at startup with no prompt and Exit dismounted it. Not seen in portable mode (can't be on this PC). FEAT-0027: share jobs built and tested; in the agent the owner's share connected with Windows' saved credential, was recognised a minute later and was disconnected on Exit; a server that is off failed after 2 s and was retried; on 2026-12-21 it connected at startup and Exit disconnected it (FEAT-0027 Completed). Still open: FEAT-0026's portable mode, FEAT-0015 |
| Script macros and runtimes | Completed | FEAT-0022: the child-process helper (Job Object, timeout, captured output). FEAT-0028: every §9.1 runtime with interpreter lookup, vault values masked in output, `detach`, run as admin; in the agent one job per runtime ran with the interpreters installed here (cmd, batch, Windows PowerShell, PowerShell 7, Python, Node.js, Java, cargo, exe, custom), a missing interpreter failed once with a clear error, and a detached program outlived Exit. run as admin showed the UAC prompt each time, ran elevated on Yes and failed without a retry on No (2026-12-21) |
| Startup sequence, journal, Start with Windows | In-Progress | FEAT-0029: built and tested; in the agent the startup jobs ran in dependency order, a kill mid-sequence was gone on from at the next start, Exit closed the journal, and the real `Run` value was written, fixed after a move, left for another copy and removed. **Not checked: an actual logon, and logoff/shutdown**, which need the owner |
| Supervisor and safe mode | Completed | FEAT-0030: built and checked in the agent; a restart after a kill resumes the startup jobs without mounting twice (2026-12-21) |
| Error digest and notifications | Completed | FEAT-0031 (BUG-0002 open: one lost menu click): the digest at start and daily, per-job notices one per hour, the tray's error badge, the failures box until M3. **Not seen:** a suppressed balloon under Do not disturb (Windows 11 kept it quietly) |
| Secret-leak test, perf-smoke in CI | Completed | FEAT-0021 (Completed). FEAT-0032 (Completed): on this PC the agent idles at 2.7 MB and 0.007 % CPU with ten jobs and the vault unlocked, and only the heartbeat wakes it; in CI 2.5 MB / 0 ms on Forgejo and 2.3 MB / 15 ms on GitHub, both within budget |

## M2 — Sync engine
> **Exit criteria:** to be confirmed when M2 starts.

| Item | State | Notes |
|---|---|---|
| Planner, filters, change detection | Pending | |
| State database | Pending | |
| Mirror, Contribute, Backup; one-to-many | Pending | |
| Safety guards, versions, atomic writes, dry run | Pending | |
| Edge cases (locked, long paths, names, FAT time) | Pending | |
| Real-time trigger and polling verification | Pending | |
| Sync test matrix and property tests | Pending | |

## M3 — Settings app
> **Exit criteria:** to be confirmed when M3 starts.

| Item | State | Notes |
|---|---|---|
| Settings process and IPC | Pending | |
| Dashboard, Jobs, Sync, Vault, Mounts pages | Pending | |
| Script macro editor | Pending | |
| History, Logs, Startup & Recovery, Notifications | Pending | |

## M4 — Two-way sync, input macros, keep-awake
> **Exit criteria:** to be confirmed when M4 starts.

| Item | State | Notes |
|---|---|---|
| Two-way sync and conflicts | Pending | |
| Input macro recorder, review, playback | Pending | |
| Keep-awake, jiggle, auto-click | Pending | |
| Global hotkeys, `--run`, `--dismount-all` | Pending | |

## M5 — Polish → v1.0
> **Exit criteria:** PROPOSAL.md §9, success criteria for v1.0.

| Item | State | Notes |
|---|---|---|
| Block-level delta | Pending | |
| Settings export/import | Pending | |
| Updater | Pending | |
| Suggested extras | Pending | |
| User guide, third-party notices | Pending | |
| Signed release and update manifest | Pending | |
