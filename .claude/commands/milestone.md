---
description: Start, continue or finish a milestone (M0–M5) end to end
argument-hint: "<M0–M5> [start|continue|finish]"
---

# /milestone

Milestone: $ARGUMENTS

Delivery follows the six milestones of [docs/ROADMAP.md](../../docs/ROADMAP.md):

| | | |
|---|---|---|
| **M0** Foundation and platform spikes | **M1** Job engine, vault, secure mounts, script macros, supervisor | **M2** Sync engine (one-way, multi-target, scheduled and real time) |
| **M3** Settings app | **M4** Two-way sync, input macros, keep-awake, hotkeys | **M5** Polish → v1.0 |

Before anything else, print a short plan from the milestone's own section in
the roadmap:

1. **The milestone's checklist**, verbatim from the roadmap.
2. **Its exit criteria**, verbatim where the roadmap states them. They are what
   must be true before `docs/CHECKLIST.md` moves, so quote them rather than
   paraphrasing; a paraphrase is how a milestone gets closed early. Where the
   roadmap gives none, propose some and ask me to confirm them.
3. **What it builds on**: the crates that already exist, and what each needs
   added. Don't add new crates nobody asked for.
4. **The files you expect to change**, and the DESIGN sections (or
   `docs/specs/<area>.md`) that govern them.
5. **What else could break**, including the earlier milestones' exit criteria,
   which must stay true.
6. **What is already done**:
   - the ledger items for this milestone
     (`grep -n 'Milestone:\*\* M<n>' docs/TASKS.md`)
   - the branch
   - the rows in `docs/CHECKLIST.md`
   - anything uncommitted
7. **Any open question in `docs/ROADMAP.md` this milestone depends on.** Ask
   it now. The thirteen original questions are answered (unlock without
   asking, unattended elevated mounts through a helper task approved once, TrueCrypt through an older VeraCrypt,
   catch-up once, keep both, and so on); re-read the answers in the documents
   they changed rather than from memory.

Before the plan is final, consult the advisor with this plan and the exit
criteria. See [workflow.md](../rules/workflow.md#the-opus-advisor).

**M0 is spikes.** Each spike in DESIGN §5.6 ends with its finding recorded as
an ADR in `docs/DECISIONS.md`: what was tried, what was measured, and what was
chosen. Nothing is built on a spike before its ADR exists. Spike code that
survives is cleaned up into the real crate, not left as an experiment.

Use [templates/milestone-plan.md](../templates/milestone-plan.md) for the
plan's shape.

## The ledger

A milestone is several items, not one. Split its checklist into items with
`/task-new`:

- `FEAT` items, plus `CR` items where something changes documented behaviour
- each with a real checklist and an **App** box saying what to click or look
  at
- all under one task version heading in [docs/TASKS.md](../../docs/TASKS.md),
  with `**Milestone:** M<n>`

The milestone is then just `/dev-task <that task version>`.

## Modes

- **`start`**: create the branch `feat/m<n>-<slug>` (for example
  `feat/m2-sync-engine`), write or update the spec first, file the items, and
  begin.
- **`continue`**: pick up from the plan above. Re-read the spec and the exit
  criteria before coding.
- **`finish`**: requires three things:
  - every item `Completed`
  - the gate green ([rules/testing.md](../rules/testing.md), all five
    commands)
  - **the exit criteria demonstrably met in the running app**, on a scratch
    `--data-dir`

  Then update DESIGN or the spec, README, `docs/CHANGELOG.md`, the
  `docs/CHECKLIST.md` rows and `docs/GOTCHAS.md`. Then follow the branch flow
  in [rules/git.md](../rules/git.md).

`docs/CHECKLIST.md` moves only when the exit criteria are met, not when the
code compiles and not when the tests pass. Say, criterion by criterion, which
you demonstrated and how.

Milestone order is the roadmap's order. Don't begin a later milestone while an
earlier one is open unless I say so.

Some checks can't be made on this machine: VeraCrypt not installed, no NAS
share, no second monitor, no Windows 10, no laptop battery. Each one goes into
the item's **Notes** and into `docs/CHECKLIST.md` as a check **not made**,
never claimed.
