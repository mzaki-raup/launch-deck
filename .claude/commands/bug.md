---
description: Fix a bug the project's way — prior art, reproducing test, fix, gate, app check, GOTCHAS entry
argument-hint: "<BUG-0003 | a symptom | a path to a bug report>"
---

# /bug — fix a bug

Symptom: $ARGUMENTS

Work in this order, and don't skip a step.

## 0. The ledger item

- **Given an id** (`BUG-0003`): work that block's checklist in
  [docs/TASKS.md](../../docs/TASKS.md).
- **Given a raw symptom**: file it first with `/task-new bug <symptom>`, so the
  fix has an id to tick and the commit has something to reference.

Set **State** to `In-Progress`.

## 1. Prior art (before any edit)

Spawn `gotcha-scout` with the symptom. While it runs, read the owning module,
its tests and its callers. Nothing gets fixed before you know whether
`docs/GOTCHAS.md` already records this trap. Repeating a recorded mistake is
the failure this project most wants to avoid.

If the report came with evidence, read it before guessing:

- the relevant log categories in `LaunchDeckData/logs/` (or the scratch
  folder's)
- the run history row for the failing run
- the crash report in `crash/`

Check first whether the "bug" is a guard working as designed. A sync stopped
by `target identity`, `source vanished` or the mass-deletion guard is the
design (DESIGN §8.4), not a defect. In that case the fix is the message or the
docs, not removing the guard.

## 2. Restate

In one or two sentences, say:

- what is actually wrong
- which crate owns it
- which files you will change
- which existing functions you will reuse
- what else could break

If two readings of the symptom lead to different fixes, say so and ask, rather
than picking one silently.

Before you commit to the fix, consult the advisor with the restated symptom,
the owning module and the prior art. See
[workflow.md](../rules/workflow.md#the-opus-advisor).

## 3. Reproducing test first

Write the test that fails for this bug, in the crate that owns the behaviour
(or an integration test, if it crosses crates). For sync, use temp folders and
assert the final trees. Show the test failing.

- Never restructure code to make a test pass.
- Never weaken or delete a test to get green.
- If a test looks wrong, explain why and ask.

## 4. Fix

Make the smallest change that makes the test pass. Keep it surgical: no
adjacent cleanup and no refactor of working code. Remove only what your change
orphaned.

If the same failure survives two attempts, stop. Consult the advisor with both
failures before a third. Don't keep guessing at the same error.

## 5. Gate

Run the gate in [.claude/rules/testing.md](../rules/testing.md) in full:

- fmt
- clippy `-D warnings`
- `cargo test --workspace --locked -j 4`
- `cargo deny check`
- `--self-test`

Also run the tests of the other crates that call the changed code. A test
whose dependency is unavailable (VeraCrypt, a share) is simply not run. Say so,
and don't edit the test to skip itself.

## 6. Verify in the app

```bash
cargo run -p launchdeck -- --data-dir ./tmp-data
```

Reproduce the original symptom with temp folders or the test container, and
confirm it's gone. This is the item's **App** box; a passing test does not
tick it.

## 7. Paperwork

- `docs/GOTCHAS.md`: add an entry under the matching heading, with the
  mistake, the symptom it showed as, and the fix.
- `docs/CHANGELOG.md`: add a `fix:` line under Unreleased.
- DESIGN or the spec, the README and `docs/CHECKLIST.md`: update them if the
  behaviour they describe changed.
- Before ticking the last box, consult the advisor with the diff, the gate
  result and what the app check showed. Or rely on `/review`'s
  `rust-reviewer` pass, if you ran it.
- Tick the item's boxes. Set `Completed` only when all of them are ticked.

## 8. Ship and report

Commit with `Refs: BUG-0003` in the footer, then follow the branch flow in
[.claude/rules/git.md](../rules/git.md).

Report:

- what was wrong and why it happened
- what the test now asserts
- side effects
- anything you could not verify here
