---
description: Bring the ledger and docs up to date with the current change — TASKS, DESIGN, CHANGELOG, CHECKLIST, README, GOTCHAS, DECISIONS
argument-hint: "[audit|apply] [task version or id] (default: audit the current change)"
---

# /docsync

Mode: $ARGUMENTS (the default is `audit` over the current change).

## audit

Spawn `spec-guard` **and** `task-auditor` in parallel on the current change
(`git status` plus `git diff main...HEAD`). Then report one table that lists
each document as `updated`, `needs update` or `not affected`. Under the table,
list the exact edits still owed and every ledger inconsistency found.

## apply

Make those edits, and only those:

1. **`docs/TASKS.md`**
   - Tick the boxes whose checks actually ran and passed.
   - Set each item's **State**; `Completed` only with every box ticked.
   - Put a reason in **Notes** for anything left unticked or `Blocked`.
   - Never tick a box to make the file look finished, and never invent an id
     for work that has none. File it with `/task-new`.
2. **The affected section** of `docs/DESIGN.md`, `docs/PROPOSAL.md`,
   `docs/ROADMAP.md` or `docs/specs/*.md`. A design change belongs in the same
   commit as the code.
3. **`docs/DECISIONS.md`**
   - Add an ADR for any of these: a new dependency, a format, a crypto
     parameter, a process change, a write outside the data folder, or a spike
     finding.
   - Move a `Proposed` record's status line to `Implemented` when code lands
     against it.
4. **`docs/CHANGELOG.md`**: one line under **Unreleased** per add, change,
   delete or fix. Write it in the voice of the lines already there, and
   reference the id where it helps.
5. **`docs/CHECKLIST.md`**: the affected row only.
   - States are exactly `Completed`, `In-Progress` and `Pending`.
   - `Completed` only where the gate passed **and** the feature was exercised
     in the running app.
   - Update the `Last updated:` line.
6. **`README.md`**: only if features, requirements, build commands or
   restrictions changed.
7. **`docs/GOTCHAS.md`**: an entry under the matching heading for each mistake
   this change ran into or fixed.

Don't touch `[workspace.package] version`. Don't create a summary file. Don't
rewrite prose the change didn't affect.

## With a task version or an id

Audit or apply for just that scope: the items under that heading in
`docs/TASKS.md`, and the documents those items name.
