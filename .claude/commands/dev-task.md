---
description: Run every TASKS.md item under a task version, or one item by id, end to end
argument-hint: "<task version | id | ids | next> [--plan-only]"
---

# /dev-task

Target: $ARGUMENTS

Read the `## Format` section of [docs/TASKS.md](../../docs/TASKS.md) first; it is
authoritative for the shape of an item. The file itself is the source of truth
for what the work is. Don't take it from memory or from this conversation.

## 1. Resolve the target

There are two forms, and they are not the same job:

| I typed | You do |
|---|---|
| **a task version**: `v0.0.1`, `v3`, `sprint-11` | every `### (FEAT\|BUG\|CR)-dddd` block under that `## ` heading, as one batch |
| **an id**: `BUG-0003`, `FEAT-0012` | that item alone. Not its neighbours, not the rest of its heading, and no closing of the batch around it |

Two more forms are accepted:

- **Several ids in one go** (`FEAT-0002 BUG-0001`): only those run, in the
  order I listed them, unless **Depends on** says otherwise.
- **`next`**: the first `## ` task version heading, in file order, whose status
  is not `Done`.

The heading label is **my batch label, not the app's release number**. Don't
reconcile it with the version in `Cargo.toml`, and don't rename it.

`## Format` and `## Backlog` are not task versions. `Backlog` is a target only
if I name it. If nothing matches, or the heading has no items, say so and
stop. Don't guess a neighbouring version, and don't widen a single id into its
batch.

```bash
grep -nE '^(## |### (FEAT|BUG|CR)-)' docs/TASKS.md
```

```bash
awk '/^## v0\.0\.1/{f=1;next} /^## /{f=0} f' docs/TASKS.md
```

Only headings at column 0 are real. The file's Format section indents its
examples precisely so they aren't picked up.

## 2. Print the plan, before any edit

For a single id, the plan is three lines: the item, its unticked boxes, and the
branch. Then get on with it.

For a batch, print a table: id · type · title · state · spec · depends on · the
unticked boxes. Then list:

- **Order**: file order, except that an item whose **Depends on** names another
  item in the batch runs after it.
- **Blocked before we start**: any item whose dependency is outside the batch
  and not `Completed`, or whose spec section doesn't exist yet. Name them; they
  are not attempted.
- **Branch**: one of these. Never work on `main`.
  - `batch/<task version>` for a multi-item batch
  - `feat/m<n>-<slug>` if every item belongs to one milestone
  - `fix/<slug>` or `feat/<slug>` for a single id
- **Decisions I need to make**: an ambiguous requirement, two plausible
  readings, or an open question from `docs/ROADMAP.md` the item depends on
  (a new one — the original thirteen are answered). Ask now, not after the
  code.

With `--plan-only`, stop here.

## 3. Work the items, one at a time

For each item, in the resolved order:

1. Mark its **State** `In-Progress` in `docs/TASKS.md`.
2. Dispatch on the prefix:
   - `BUG`: the `/bug` procedure. Prior art in `docs/GOTCHAS.md` first, and a
     reproducing test before the fix.
   - `CR`: the spec edit in the same commit, then the change, then a test that
     asserts the new behaviour and the absence of the old.
   - `FEAT`: the `/feat` procedure.
   - **Spike items (M0)** end in an ADR in `docs/DECISIONS.md` that records
     the measurement.
3. Tick each item-specific box as it genuinely passes.
4. Then close the four closing boxes, in order:
   1. **Test**
   2. **Gate**: `/gate`, in full
   3. **App**: `cargo run -p launchdeck -- --data-dir ./tmp-data`, doing what
      the box says
   4. **Docs**
5. Commit with the id in the footer (`Refs: FEAT-0001`), using Conventional
   Commits.
6. Set **State** `Completed` only when every box on that item is ticked.

These rules don't bend:

- Never tick a box for a check that didn't run.
- Never weaken, skip or delete a test to close an item.
- Never restructure code just to pass a test.
- A check that can't be made on this machine (no VeraCrypt, no share, no
  second monitor) stays unticked, with the reason in **Notes**.

## 4. When an item fails

Mark it `Blocked` and put the reason in **Notes**. Then **continue with the
items that don't depend on it**. One failure doesn't abandon the batch, and it
never justifies closing the batch early.

## 5. Close

- Run the gate once more over everything the run touched.
- Update the docs: `docs/CHANGELOG.md` lines under **Unreleased**,
  `docs/CHECKLIST.md` rows, and the DESIGN or spec sections.
- Follow the branch flow in [.claude/rules/git.md](../rules/git.md): push, wait
  for CI to go green, merge into `main`, push. Never edit
  `[workspace.package] version` by hand.
- **For a batch**: once every item is `Completed`, set the heading to
  `— Done <YYYY-MM-DD>`. A batch left part-done keeps its status, and the
  report says what is open.
- **For a single id**: tick the boxes and set that item's **State**. Leave the
  heading's status alone.

## 6. Report

1. Per item: the id, what changed, which boxes are green, and which are not and
   why.
2. What is still open under that task version.
3. Anything I need to verify myself.

Say "the batch is done" only when every item is `Completed`.
