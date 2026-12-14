---
description: Run the full Launch Deck gate (fmt, clippy -D warnings, tests -j 4, cargo deny, self-test) and report
argument-hint: "[crate | id | task version] (default: the whole workspace)"
---

# /gate

Scope: $ARGUMENTS

- **Empty** means the whole workspace, which is the gate.
- **A crate name** narrows only the test step. The clippy and fmt steps still
  run across the workspace.
- **An id or a task version** means: run the gate, then say which items'
  **Gate** boxes in `docs/TASKS.md` this run earns. Tick them only if I ask,
  and only for items whose other work is actually done.

If there is no `Cargo.toml` yet (before M0), say "no code yet, nothing to
gate" and stop.

Work through the gate in [.claude/rules/testing.md](../rules/testing.md). First
stop any running `launchdeck.exe` (`Stop-Process -Name launchdeck -Force`), or
`cargo test` will quietly test the previous build.

Run the long steps in the background rather than letting them time out.

Report each step as pass or fail. For a failure, give the command, the exit
code and the output that proves it, with any secret redacted.

- Don't fix anything.
- Don't weaken a check.
- Don't edit a test to make it pass.

End by stating that the running-app check is not part of this run and still
has to be done:

```bash
cargo run -p launchdeck -- --data-dir ./tmp-data
```
