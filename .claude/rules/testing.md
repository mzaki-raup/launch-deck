# Testing rules

## Definition of done (the gate)

From M0, once the Cargo workspace exists, the gate is these five commands:

```bash
cargo fmt --all --check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo test --workspace --locked -j 4
```

```bash
cargo deny check
```

```bash
cargo run -p launchdeck -- --self-test
```

Then exercise the feature in the running app:

```bash
cargo run -p launchdeck -- --data-dir ./tmp-data
```

Run all of it, not just the affected test, and check the other crates that call
the changed code. `-j 4` is mandatory on this machine; a full parallel build
exhausts the page file.

Before M0 there is nothing to build. Say "no code yet" rather than claiming a
gate ran.

**Why `cargo deny check` is in the gate.** CI runs it, and its result does not
depend on the branch. Advisories come from the RustSec database, so a branch
that was green yesterday can fail today with no change of its own.

- The fix is usually `cargo update -p <crate>` for a patch bump.
- Either way, **check whether the code actually reaches the vulnerable path,
  and say so**.

## What this project tests

These areas come from
[DESIGN §18](../../docs/DESIGN.md#18-testing-strategy). A regression in any of
them is expensive, because nobody notices until a file is gone, a password is
in a log, or a backup quietly stopped.

**The sync engine** (`launchdeck-sync`), against temp folders:

- **The matrix.** Every mode × {new, changed, deleted, renamed, case-rename,
  conflict, delete-vs-change} × {metadata, hash}.
- **Every guard.** A target missing its marker, a source that vanished, the
  mass-deletion guard.
- **Edge cases.** An interrupted pass resumed, FAT 2 s timestamps, long paths,
  names that are illegal on the target.
- **Property tests** (`proptest`): two-way sync converges, and every file
  version exists either live or in `versions/`.
- **Assert the final tree** on both sides and in the versions folder, not just
  the outcome.

**The vault** (`launchdeck-vault`):

- the round trip
- wrong-password rejection
- a tampered header or body detected
- re-wrapping when the master password changes
- `.bak` recovery after an interrupted save

**The secret-leak test.** Run a full self-test with known test passwords, then
grep every file under the data folder, every crash report and the captured
output for them. Any hit fails the gate.

**The scheduler** (`launchdeck-core`):

- planning: DST, month ends, cron
- catch-up for missed schedules
- retry counting per slot: 3 scheduled, 5 real time, with pending retries
  dropped when the next slot arrives
- non-retryable failures not retried
- dependency gating and cycle detection
- conditions recorded as `skipped`

**Macros** (`launchdeck-macro`, plus platform tests):

- interpreter resolution for each runtime
- a timeout kills the whole process tree (Job Object)
- output capture and its encoding fallback
- input-macro timing and coordinate normalisation, against a recorded list of
  `SendInput` calls

**Supervisor and resume.** A test agent that panics, hangs or exits on command
checks:

- restart and backoff
- hang detection
- safe mode
- startup-journal resume **without a double mount**

**Autostart.** The Run value is written, fixed after the exe moves, and removed
when turned off. A missing `Run` key is treated as "nothing set".

**Logging.** Category routing, rotation, and redaction of profile paths and
mount command lines.

**Performance.** The perf-smoke test runs a fixed `jobs.toml` for 60 s,
samples the private working set and CPU time, and fails when a DESIGN §15
budget is exceeded by more than 20 %.

## What to write

- **Bug fixes.** Every fix **starts** with a test that reproduces the bug, then
  the fix that makes it pass.
- **Features.** Every new feature gets unit tests. Cross-crate behaviour gets
  an integration test.
- **File writes.** A test that writes a file must assert where it landed, not
  only that it succeeded.
- **Never touch the real system from a test.**
  - **No real user folders.** Only `tempfile` folders, never a path under the
    user profile.
  - **No real volumes.** A mount test uses only a dedicated test container
    created by the test. If VeraCrypt isn't installed, the test is not run, and
    the report says so.
  - **No real input.** No test sends input to the desktop; playback is
    asserted on the recorded call list.
  - **No windows.** CI may run as a service in session 0, where a window
    can't open, and a test blocked on one hangs the run instead of failing it.
    Windows, the tray and notifications are checked in the running app.
  - **No real Run value.** Autostart tests use a test registry key path.
- **Process-wide names.** Tests that claim one (the single-instance mutex, a
  global `tracing` subscriber, a `OnceLock`) take turns or build a local
  instance, because `cargo test` runs them on threads in one process.

## What never to do

- Never restructure code just to pass a test. Fix the logic. If a test looks
  wrong, explain why and ask before changing it.
- Never weaken, skip or delete a test to get green. Report what you could not
  fix.
- **Never edit a test so it skips itself.** If a test needs something that is
  unavailable (VeraCrypt, a share), don't run it, and say in the report that it
  was not run and why.
- Never claim the running-app check from a passing test suite.
- A flaky test is a failure you haven't localised yet. The first red run was
  the honest one.

## Don't fight the runner

- If CI runs on this machine, don't run local cargo commands while a CI job is
  running.
- A running `LaunchDeck.exe` locks its own file and makes `cargo test`
  silently test the previous build, so stop it first:

```powershell
Stop-Process -Name launchdeck -Force
```
