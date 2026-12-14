---
description: Work a change request — spec edit first, then the change, then a test that the old behaviour is gone
argument-hint: "<CR-0007 | the change to existing behaviour>"
---

# /cr — change request

Request: $ARGUMENTS

A `CR` is a deliberate change to behaviour that already works and is already
documented: a changed default, a renamed label, a tightened guard, a dropped
option. It is not a defect (that's `/bug`) and not new capability (that's
`/feat`).

> Looking for the code review? That is `/review`. `CR` here means change
> request, matching the `CR-` ids in [docs/TASKS.md](../../docs/TASKS.md).

## 0. The ledger item

- **Given an id**: work that block in `docs/TASKS.md`.
- **Given a description**: file it first with `/task-new cr <title>`.

Set **State** to `In-Progress`.

## 1. Find what documents the current behaviour

Find everything that documents it:

- the DESIGN section
- `docs/specs/<area>.md`, if there is one
- `docs/PROPOSAL.md`
- any ADR that decided it

**If an ADR decided this, changing it needs a new ADR** that supersedes it, not
a silent edit.

Then say plainly:

- what the current behaviour is
- what it becomes
- who or what depended on the old behaviour: other crates, `config.toml` and
  `jobs.toml` keys, the vault format, the state DB schema, the `.ldpack`
  format, recorded macros, users' habits

**Loosening a safety default needs the owner's explicit say-so, quoted in the
item.** That covers a sync guard threshold, a retry count, the vault KDF cost
and an auto-lock default.

Before the spec edit locks, consult the advisor with the current and proposed
behaviour, what depended on the old one, and the ADR position.

## 2. Spec edit in the same commit

This is the step that makes a `CR` different. The document moves **first**, so
the spec never describes behaviour the code no longer has.

## 3. Make the change

Make the smallest change that works, and keep it surgical.

If the old behaviour was persisted, decide and state what happens to existing
data. Persisted behaviour includes a config key, a job field, the vault format,
the state DB schema and the macro format. The choices are:

- **migrated**: bump the `format` number and add a forward migration (DESIGN
  §10.5)
- **defaulted**
- **left alone**

Never silently invalidate a user's data folder, and never make an existing
vault unreadable.

## 4. Test both directions

- Write a test asserting the new behaviour, **and** that the old behaviour is
  gone.
- Update the tests that asserted the old behaviour rather than deleting them.
- If one of those tests asserts something the spec still requires, stop and
  ask: the change may be wrong.

## 5. Close the boxes

1. **Test**
2. **Gate**: `/gate`, in full
3. **App**: `cargo run -p launchdeck -- --data-dir ./tmp-data`
4. **Docs**:
   - DESIGN or the spec
   - README, if a documented behaviour or restriction changed
   - a `docs/CHANGELOG.md` line
   - `docs/CHECKLIST.md`, if a row's claim changed

## 6. Ship and report

Commit with `Refs: CR-0007`. Add a `BREAKING CHANGE:` footer or `!` if the
change affects behaviour users, saved files or the vault rely on. Then follow
the branch flow in [.claude/rules/git.md](../rules/git.md).

Report:

- what changed
- what depended on the old behaviour
- what happens to existing data
- what I should look at myself
