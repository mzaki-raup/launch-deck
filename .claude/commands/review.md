---
description: Review the current change against the project's rules, specs and UI language
argument-hint: "[path, crate, version or 'branch'] [--file] (default: uncommitted + branch diff)"
---

# /review — change review

Target: $ARGUMENTS

- **Empty** means the uncommitted changes plus `git diff main...HEAD`.
- **A task version** (`v0.0.1`) means: review what the items under that
  heading in [docs/TASKS.md](../../docs/TASKS.md) produced, and check the diff
  against those items' checklists.

Run the three reviews **in parallel**, as one message with three Agent calls:

1. `rust-reviewer`: secrets, sync guards, scope, scheduling and idle cost,
   threads and child processes, crate boundaries, portability, performance.
2. `ui-auditor`: only if the diff touches `crates/launchdeck-settings/`, the
   tray or notification code, or the macro recorder.
3. `spec-guard`: spec agreement and the paperwork (`docs/TASKS.md`,
   `docs/CHANGELOG.md`, `docs/CHECKLIST.md`, README, DESIGN or the spec, ADRs,
   `docs/GOTCHAS.md`).

Give each agent the target, the files in the diff, and the DESIGN sections and
ledger items that apply. Don't hand them your own conclusions.

Then write one report:

- **Must fix**: defects, rule breaches, missing guards, missing tests, and any
  path by which a secret can leak or a sync can lose a file. Give each one a
  file, a line and the concrete failure.
- **Should fix**: reuse, simplification, idle and per-frame cost, consistency.
- **Ledger**: boxes ticked for checks that didn't run, items marked
  `Completed` with unticked boxes, and work in the diff with no id.
- **Paperwork**: the exact document edits still owed.
- **Not verified here**: what only the running app can confirm (tray states,
  notifications, DPI above 100 %, the recorder on a second monitor, idle CPU,
  a real mount with the test container), and any test that was not run
  because VeraCrypt or a share was unavailable.

Report only. Don't apply fixes unless I ask, and if I do, re-run the gate
afterwards.

If the three reports disagree, or the change is high-risk (vault, sync guards,
mounts, elevation), consult the advisor with the reports and the diff before
the final verdict. Otherwise the `rust-reviewer` Opus pass is the "before
done" check.

## With `--file`

File the findings as ledger items so they can be scheduled:

- A defect becomes a `BUG`.
- A deliberate change to documented behaviour becomes a `CR`.

File each one through `/task-new`, with the finding's file and line in
**Notes** and `**From:** review of <target>`. A pure cleanup with no visible
effect gets no id; mention it in the report and move on.
