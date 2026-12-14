# Build and run

**There is no Cargo workspace before M0**, so none of the commands below work
yet. M0 creates it ([docs/ROADMAP.md](../../docs/ROADMAP.md)), with the layout
in [DESIGN §17](../../docs/DESIGN.md#17-cargo-workspace-layout-proposed). The
binary crate is `apps/launchdeck` (package `launchdeck`, exe
`LaunchDeck.exe`). The library crates are listed in [00-index.md](00-index.md).

## Build and run

```bash
cargo build --release -p launchdeck
```

This produces `target/release/LaunchDeck.exe`.

```bash
cargo run -p launchdeck -- --data-dir ./tmp-data
```

This runs the app against a throwaway data folder. **Always pass `--data-dir`
with a scratch folder while developing**, so the real `LaunchDeckData/` beside
the exe, with its real vault and real jobs, is never touched.

```bash
cargo run -p launchdeck -- --self-test
```

This is the CI smoke step and the last command of the gate. It:

1. resolves the data folder
2. starts logging
3. loads and validates `config.toml` and `jobs.toml`
4. opens the state DB
5. round-trips a vault in memory
6. plans a dry-run sync between two temp folders
7. runs a `cmd /c echo` macro

It exits non-zero on any failure, opens no window or tray icon, and mounts
nothing. The flag is defined in
[DESIGN §3](../../docs/DESIGN.md#3-process-threads-and-command-line).

```bash
cargo test -p launchdeck-sync
```

While iterating, test one library crate at a time. The gate still runs the
whole workspace; see [testing.md](testing.md).

## The roles of the exe

| Invocation | Role |
|---|---|
| `LaunchDeck.exe` | **Supervisor**. Starts `--agent`, watches it, restarts it with backoff, and switches to safe mode after a crash loop. |
| `LaunchDeck.exe --agent` | The tray, scheduler, triggers, runner, vault and history. |
| `LaunchDeck.exe --settings` | The settings app, started on demand. |
| `LaunchDeck.exe --run "<job>"` | Asks the running agent to run a job. |
| `LaunchDeck.exe --self-test` | The headless smoke check. |

While developing, a plain run goes through the supervisor, as a user's copy
would. Pass `--agent` when you want one process, so a debugger or a panic
backtrace isn't swallowed by a restart.

## Running the app while developing

- **Stop old instances before you build.**
  - A running `LaunchDeck.exe` locks its own file, so a build fails with
    "Access is denied" while an old instance is open.
  - Worse, `cargo test` quietly tests the previous build.
  - The supervisor and the settings app mean there may be three processes to
    stop:

```powershell
Stop-Process -Name launchdeck -Force
```

- **One instance at a time.** The app takes a named single-instance mutex
  (`Local\LaunchDeck`). A second copy started by hand hands over to the first,
  so stop the first one.
- **Console.** A release build is a GUI-subsystem exe with no console. A debug
  build keeps its console, so `cargo run` shows output.
- **Never point a development run at real data.** That means real user
  folders, a real NAS share or a real VeraCrypt volume. Use temp folders and
  the test container described in [testing.md](testing.md). A mirror job
  pointed at the wrong folder deletes files; the guards make that recoverable,
  not harmless.
- **Tests that need a missing service are not run.** If a test needs VeraCrypt
  installed or a network share, it is simply not run when that isn't
  available. **Don't edit the test to skip itself.** See
  [testing.md](testing.md).

## Profiling the budget

The numbers in
[DESIGN §15](../../docs/DESIGN.md#15-performance-budget) are checked two ways:

- by the perf-smoke tool (`tools/perf-smoke`, from M1)
- by eye in Task Manager: the private working set and CPU of `LaunchDeck.exe`
  with a fixed `jobs.toml`, after a minute of idling

Always measure a release build. A debug build's numbers mean nothing.

## This machine

- **Use `cargo test -j 4`.** A full parallel build can exhaust the page file
  and corrupt `.rmeta`/`.rlib` files. If that happens, delete `target/debug`
  and rebuild.
- **Watch disk space.** Delete `target/debug/incremental` after long sessions.
  Do **not** set `CARGO_PROFILE_DEV_DEBUG=0` on the command line.
- **Keep `.cargo/config.toml`** (`+crt-static`) so the MSVC build stays
  portable. The whole point of the project is one exe that runs from a folder
  or a USB stick.
- **Don't build during CI.** If CI runs on this machine, don't run local cargo
  commands while a CI job is running.
