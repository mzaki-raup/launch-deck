# Rules index

Launch Deck is a portable, tray-resident Windows automation utility in Rust:
secure mounts, sync and macros. From milestone M0 it is a Cargo workspace. Its
binary crate is `apps/launchdeck` (package `launchdeck`, exe
`LaunchDeck.exe`), and each library crate owns one concern
([DESIGN §17](../../docs/DESIGN.md#17-cargo-workspace-layout-proposed)):

| Crate | Owns |
|---|---|
| `launchdeck-core` | Jobs, triggers, schedules, retry policy, the dependency graph, the config model, run history. No Windows dependencies. |
| `launchdeck-vault` | The vault format, Argon2id + XChaCha20-Poly1305, secret types. No Windows dependencies (DPAPI wrapping goes through `launchdeck-platform-win`). |
| `launchdeck-sync` | The planner, change detection, the state DB, the guards, apply, versions, conflicts. No Windows dependencies. |
| `launchdeck-macro` | Runtimes and interpreter resolution, and the input-macro model and timing. No Windows dependencies. |
| `launchdeck-platform-win` | **All** Windows-only code: the HKCU `Run` value, Credential Manager, WNet, the VeraCrypt process, Job Objects, low-level hooks, `SendInput`, `SetThreadExecutionState`, tray, notifications, DPAPI, session events, the IPC pipe. |
| `launchdeck-supervisor` | Watchdog, heartbeat, backoff, safe mode, crash reports, applying updates. |
| `launchdeck-log` | `tracing` setup: category files, rotation, redaction. |
| `launchdeck-settings` | The egui settings app. |

It ships as one exe that keeps all of its data in `LaunchDeckData/` beside
itself. [`docs/PROPOSAL.md`](../../docs/PROPOSAL.md) is the product authority;
[`docs/DESIGN.md`](../../docs/DESIGN.md) is the design.

The root [CLAUDE.md](../../CLAUDE.md) holds the behavioural guidelines that
apply to any project. **These files hold Launch Deck's own rules.** Read the
one for the area you are about to change.

| File | Read it before you… |
|---|---|
| [rust.md](rust.md) | write or change any Rust: the shape of a change, language rules, crate boundaries, reuse, performance, build hygiene on this machine |
| [ui.md](ui.md) | touch the tray, a notification, the settings app, the macro recorder or its review table |
| [threads-and-scheduling.md](threads-and-scheduling.md) | put work on a thread or change timing: the scheduler, triggers, retries, the runner, the watcher, the input thread, the supervisor, IPC, any child process |
| [security.md](security.md) | touch the vault, a secret, a mount, a network share, the sync guards, a file write, the registry value, an import, or a log or crash report |
| [testing.md](testing.md) | run the gate, write a test, or decide whether a branch is green |
| [build-and-run.md](build-and-run.md) | build, run or debug the app on this machine |
| [docs-and-release.md](docs-and-release.md) | update the ledger or a spec, or go near a version or a release |
| [git.md](git.md) | commit, branch, merge or push |
| [workflow.md](workflow.md) | start any task: before, during and after coding, the advisor, milestones |

Always also read the matching section of
[docs/GOTCHAS.md](../../docs/GOTCHAS.md).

## The non-negotiables, in one place

- **Portable.**
  - All app data goes under `LaunchDeckData/` beside the exe.
  - If that folder isn't writable, say so and exit. Never fall back to
    `%LOCALAPPDATA%`, `%APPDATA%`, `%TEMP%` or anywhere else.
  - The one write outside it is the single HKCU `Run` value for "Start with
    Windows", made only while that option is on, plus the on-demand
    mount-helper Task Scheduler task, made only if mounts need admin rights
    and the user approved *Mount without prompts* (ADR-020). Any other write
    outside needs the owner's decision and an ADR.
  - Never commit `LaunchDeckData/` or `tmp-data/`.
- **No secret leaks.**
  - Container passwords and vault values are `secrecy`/`zeroize` types with no
    printable form.
  - A secret never reaches a log, a crash report, a config file, an export, a
    test assertion message or a command line, except VeraCrypt's `/p`, the one
    documented exception (DESIGN §5.3).
  - Network passwords are never stored by Launch Deck.
- **Sync never loses a file.** These guards are never bypassed, including by
  real-time runs (DESIGN §8.4):
  - the target identity marker
  - the empty-source guard
  - the mass-deletion guard
  - versions instead of deletion
  - atomic writes
- **Nothing polls when nothing is due.**
  - The scheduler waits on a condition variable with a bounded timeout.
  - Watching uses Windows notifications. Polling is a named, logged fallback.
- **No async runtime.** Use named threads and crossbeam channels. The UI
  thread never blocks. No tokio and no `block_on`.
- **Windows-only code lives in `launchdeck-platform-win`.** Clippy must pass on
  Linux for every other crate.
- **Child processes** run in a Job Object that kills them with the agent, with
  `CREATE_NO_WINDOW` unless the job asks for a visible window.
- **Mouse-only input macros.** There is no keyboard hook, ever (PROPOSAL §4,
  ADR-014).
- **No telemetry.** Logs and crash reports stay on the machine, redacted.
- **Specs are requirements.** A design change updates its document in the same
  commit.
