# Template — milestone plan

Write this out before starting a milestone of
[docs/ROADMAP.md](../../docs/ROADMAP.md). Keep it in the session, not as a
committed file: no summary file exists in this repo, and none should be
created unless asked.

```markdown
# M<n> — <name>

**Branch:** feat/m<n>-<slug>
**Spec(s):** docs/DESIGN.md §<…> · docs/specs/<area>.md
**Ledger:** docs/TASKS.md items <ids>, under `## v<x.y.z>` with `**Milestone:** M<n>`

## Checklist (verbatim from the roadmap)

<paste the milestone's checklist>

## Exit criteria (verbatim from the roadmap)

<paste them verbatim, not paraphrased. This is what `docs/CHECKLIST.md`
moves on, and a paraphrase is how a milestone gets closed early. Where the
roadmap has none, propose them here and get them confirmed.>

## Open questions this depends on

<from the end of docs/ROADMAP.md, asked before work starts>

## Crates this touches

- `launchdeck-<name>`: what it already does, and what this milestone adds.
  Prefer adding to an existing crate over creating one; a new crate needs an
  ADR.
- Anything Windows-only goes in `launchdeck-platform-win` behind an
  interface, so clippy still passes on Linux.

## Steps, each with its check

1. <step> → verify: <the test, or the thing seen in the running app>
2. <step> → verify: <…>
3. <step> → verify: <…>

## Design changes this forces

Which DESIGN sections change, and whether `docs/DECISIONS.md` needs an ADR:
for a new dependency, a format, a crypto parameter, a process change, a write
outside the data folder, or a spike's finding.

## Scheduling, threads and idle cost

- What the scheduler runs, and on which triggers. What is event-driven, and
  what has a polling fallback (and why).
- What goes on a runner thread: mounts, sync passes, child processes.
- What crosses a bounded channel into the UI thread, and what happens when it
  is full.
- What runs when nothing is due (it should be nothing), and how that was
  measured.

## Secrets and destructive operations

- Every secret this milestone touches: where it lives, how it stays out of
  logs, and whether the leak test covers it.
- Everything it lets the user delete, overwrite or change irreversibly, which
  sync guard or confirmation covers each, and where versions go.

## What else could break

Other crates that call the changed code and the tests that cover them, plus
the earlier milestones' exit criteria, which must stay true.

## Verification plan

- Unit / integration / sync-matrix / property tests: …
- Gate: the five commands in `.claude/rules/testing.md`.
- Running app (`--data-dir ./tmp-data`): what to click or look at, against
  temp folders or the test container, and idle CPU in Task Manager. A passing
  test suite never ticks this.
- **Not checkable on this machine:** <VeraCrypt not installed, no NAS share,
  a second monitor, Windows 10, a battery>. Each goes into the item's
  **Notes**, and into `docs/CHECKLIST.md` as a check **not made**, never
  implied.

## Exit criteria, one by one

| Criterion (verbatim) | How it was demonstrated | Met? |
|---|---|---|
| … | … | yes / no / not checkable here |

## Paperwork at the end

docs/TASKS.md items ticked and Completed · DESIGN or the spec · README ·
docs/CHANGELOG.md (Unreleased) · the docs/CHECKLIST.md rows ·
docs/GOTCHAS.md entries · ADRs
```
