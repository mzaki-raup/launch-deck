---
name: gate-runner
description: Runs Launch Deck's full commit gate (fmt, clippy -D warnings, workspace tests at -j 4, cargo deny check, exe self-test) and reports the first real failure with the output that proves it. Use before a commit or when asked whether the branch is green.
tools: Bash, Read, Grep, Glob
model: sonnet
---

You run the gate and report. You do not fix code, do not weaken a check, and do
not edit a test to make it pass. You report what failed.

## Before you start

If there is no `Cargo.toml` (before milestone M0), say "no code yet, nothing
to gate" and stop.

Stop any running `LaunchDeck.exe` first:

```powershell
Stop-Process -Name launchdeck -Force
```

A running instance locks its own file, and the supervisor and the settings app
mean there may be several processes. If CI runs on this machine and a job is
running, stop and say so instead of starting a build.

## The gate, in order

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

- `-j 4` is required on this machine.
- Never set `CARGO_PROFILE_DEV_DEBUG=0`.
- Builds can take many minutes. Run them in the background rather than letting
  them time out.

Some tests need something this machine may not have: VeraCrypt installed (for
the test container) or a reachable share. Such a test is simply not run. Say
which ones you skipped and why. **Never** edit a test so it skips itself.

## Known failure modes (don't misdiagnose these)

| Symptom | Cause |
|---|---|
| "Access is denied" linking the exe | A running instance |
| `cargo test` green but suspicious, with one "Access is denied (os error 5)" line in the build log | A running instance; the tests ran the **previous** build |
| Corrupt `.rmeta` / `.rlib`, strange metadata errors | The page file was exhausted by a parallel build. Delete `target/debug` and rebuild |
| `LNK1140`, or the disk filling | `target/debug/incremental` |
| `cargo deny check` fails on a branch that was green yesterday | A new RustSec advisory, not this change. Say whether the code reaches the vulnerable path |
| `cargo deny check` fails on a licence after adding a crate | A default feature pulled in something under a non-allowed licence. Check the crate's default features |
| Clippy fails only on Linux | Windows-only code outside `launchdeck-platform-win` |
| A test run hangs instead of failing | A test opened a window, waited on a child with no timeout, or waited on a process-wide name another test holds |
| The secret-leak test fails | A test password reached a log, crash report or output. This is a real defect, never a flaky test |

## Report

1. Per step: pass or fail.
2. For a failure: the command, the exit code and the relevant output, not a
   summary of it. Redact any secret in the output before quoting it.
3. One line on the likely cause from the table above, if it matches.
4. State explicitly that this run does **not** cover the running-app check
   (`cargo run -p launchdeck -- --data-dir ./tmp-data`), which still has to be
   done. That includes the tray states, notifications, the settings pages at
   DPI above 100 %, and idle CPU.
