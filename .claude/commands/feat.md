---
description: Implement a feature — ledger item, spec first, branch, reuse, guards, gate, app check, docs
argument-hint: "<FEAT-0012 | a feature description | a milestone M0–M5>"
---

# /feat — implement a feature

Request: $ARGUMENTS

## 0. The ledger item

- **Given an id** (`FEAT-0012`): read that block in
  [docs/TASKS.md](../../docs/TASKS.md) and work **its** checklist. The ledger is
  the requirement, not this conversation's paraphrase of it.
- **Given a description**: file it first with `/task-new feat <title>`, then
  work it. Nothing gets implemented without an id to tick.
- **Given a milestone** (`M0`–`M5`) of [docs/ROADMAP.md](../../docs/ROADMAP.md):
  use `/milestone <M>` instead. It is the fuller procedure, and it files the
  milestone's items as it goes.

Set the item's **State** to `In-Progress` before you start.

## 1. Read, then restate

Read:

- the DESIGN section for the area (or `docs/specs/<area>.md`)
- the feature in `docs/PROPOSAL.md`
- any ADR in `docs/DECISIONS.md` that governs it
- the crate, its tests and its callers
- the matching `docs/GOTCHAS.md` section

Then restate the feature in one or two sentences. List the files to change and
the existing functions to reuse, and name what else could break.

**Stop and ask** if the requirement is unclear, admits two readings, or depends
on an unanswered open question in `docs/ROADMAP.md`. State your assumptions
instead of inventing requirements. If a simpler approach exists, say so.

Before the plan is final, consult the advisor with the restated plan, the files
to change and the specs you read. See
[workflow.md](../rules/workflow.md#the-opus-advisor).

## 2. Spec before code where design moves

The spec is the requirement.

- If this feature changes a design, change `docs/DESIGN.md` (or
  `docs/specs/<area>.md`) in the same commit.
- For a new area, use [templates/spec-area.md](../templates/spec-area.md).
- Add an ADR to `docs/DECISIONS.md` for any of these: a new dependency, a
  format, a crypto parameter, a process change, or a write outside the data
  folder.

## 3. Branch

Use the item's **Branch** field, or `feat/<area>-<slug>`, and write it back into
the item. Never implement on `main`.

## 4. Build it

- **Reuse before writing.** Use what each crate already provides:
  - the job model, scheduler and config in `launchdeck-core`
  - the planner and guards in `launchdeck-sync`
  - the secret types in `launchdeck-vault`
  - interpreter resolution in `launchdeck-macro`
  - the process helper, credentials and hooks in `launchdeck-platform-win`

  Keep one concern per crate. Windows-only code lives in
  `launchdeck-platform-win` and nowhere else.
- **A new kind of work is a job kind**, returning a `RunOutcome` to the
  scheduler. It never times itself or retries itself.
- **Nothing polls when nothing is due.** Use Windows notifications for events.
  No tokio. Blocking work goes on runner threads, and results come back over
  **bounded** channels. See
  [rules/threads-and-scheduling.md](../rules/threads-and-scheduling.md).
- **Follow [rules/security.md](../rules/security.md)** for anything that
  touches a secret, writes user files, launches a process or changes a sync
  guard:
  - secrets stay `secrecy` types and stay out of logs
  - sync guards stay intact
  - children run in a Job Object
- **Tests:**
  - unit tests for the feature
  - an integration test for cross-crate behaviour
  - sync-matrix cases for anything `launchdeck-sync` does
  - the secret-leak test still passing

Tick each of the item's steps as it genuinely passes.

## 5. Close the four boxes, in order

1. **Test**: what the item says it asserts.
2. **Gate**: the gate in [.claude/rules/testing.md](../rules/testing.md), in
   full (or `/gate`).
3. **App**: `cargo run -p launchdeck -- --data-dir ./tmp-data`, doing what the
   **App** box says. Use temp folders and the test container, the checks in
   [rules/ui.md](../rules/ui.md) for anything visible, and Task Manager's CPU
   column for idle cost.
4. **Docs**:
   - DESIGN or the spec
   - README
   - one `docs/CHANGELOG.md` line per add, change, delete or fix
   - the `docs/CHECKLIST.md` row
   - `docs/GOTCHAS.md`, for anything you tripped over

Never tick a box for a check that didn't run. A check that is impossible on
this machine stays unticked, with the reason in the item's **Notes**.

Before you mark the item `Completed`, consult the advisor with the diff, the
gate result and what the app check showed. Or rely on `/review`'s
`rust-reviewer` pass, if you ran it.

## 6. Ship

Commit with the id in the footer (`Refs: FEAT-0012`), using Conventional
Commits. Then follow the branch flow in [.claude/rules/git.md](../rules/git.md).
Set the item's **State** to `Completed` only when every box is ticked.

## 7. Report

- what changed, and why
- which boxes are green, and which are not and why
- side effects and follow-ups
