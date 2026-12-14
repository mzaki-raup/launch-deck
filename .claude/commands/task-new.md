---
description: File a new FEAT, BUG or CR item in TASKS.md with the next free id
argument-hint: "<feat|bug|cr> <title> [--version <task version>] [--milestone M1]"
---

# /task-new

Request: $ARGUMENTS

Read the `## Format` section of [docs/TASKS.md](../../docs/TASKS.md) and keep to
it. You are writing a ledger entry, not code, so don't start implementing.

## 1. Pick the prefix

| Prefix | Use for |
|---|---|
| `FEAT` | new visible capability |
| `BUG` | behaviour that contradicts its spec, or crashes |
| `CR` | a deliberate change to existing behaviour: a changed default, a renamed label, a tightened guard, a dropped option |

If the request is really two items, file two and link them with
**Depends on**.

## 2. Allocate the id

Take the highest existing number for that prefix and add one, as four digits.
Never reuse an id and never renumber. Then update the
**Latest Vacant/Free Task** block in the Format section.

```bash
grep -oE '^### (FEAT|BUG|CR)-[0-9]{4}' docs/TASKS.md | sort
```

## 3. Work out what the item actually needs

- Read the DESIGN section for the area (or `docs/specs/<area>.md`).
- For a `BUG`, grep `docs/GOTCHAS.md` for the symptom first. A known trap
  changes the steps.
- If the request is ambiguous or admits two readings, **ask me** instead of
  writing a vague item. A vague item is worse than no item.

## 4. Write the block

File it under the `--version` heading, or under `## Backlog` if none was
given. `--version` is a **task version**: my batch label, not the app's
release number. If the heading doesn't exist yet, create it as
`## <label> — Planned`, in the file's existing style.

Keep the file's shape exactly:

```markdown
### FEAT-0012 · <title: what the user can then do>
- **State:** Pending · **Spec:** docs/DESIGN.md §<n> · **Milestone:** <M0–M5, if any>
- **Depends on:** <ids, if any>
- [ ] <concrete step>
- [ ] <concrete step>
- [ ] Test: <what it asserts>
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: `--data-dir ./tmp-data` — <what to click or look at>
- [ ] Docs: DESIGN/spec · README · CHANGELOG · CHECKLIST · GOTCHAS
- **Notes:** <who asked, what it replaces, what is out of scope>
```

Rules for the steps:

- Steps must be things someone can do and check, not restatements of the
  title.
- The **App** box says what to click or look at, against what: temp folders,
  the test container, a share, or which DPI or monitor.
- For a `BUG`, the first step is the reproducing test.
- For a `CR`, the first step is the spec edit.
- For an M0 spike, the last item-specific step is the ADR.

## 5. Report

Report the id, where you filed it, and one line on anything you had to
assume. Don't touch `docs/CHANGELOG.md` or `docs/CHECKLIST.md`; those move when
the work lands.
