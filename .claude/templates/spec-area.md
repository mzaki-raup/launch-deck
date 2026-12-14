# Template — area spec (`docs/specs/<area>.md`)

`docs/DESIGN.md` is the design for the whole app. Sometimes an area is about to
be built and its DESIGN section is not enough to work from. Likely cases are
the sync engine, the vault, the scheduler, the supervisor and startup journal,
the macro recorder, the settings app and the updater.

When that happens:

1. Copy this template into `docs/specs/<area>.md` and fill it in.
2. Commit it **before** the code.
3. Add a one-line pointer to it in DESIGN's section.

From then on the spec refines DESIGN for that area. If the implementation
later forces a design change, change this file in the same commit.

Keep the numbered-section shape so specs stay comparable. For later work, add
a dated addendum section rather than rewriting history.

---

```markdown
# Spec — <Display Name>

**Status:** draft · **Last updated:** <YYYY-MM-DD> · **Source:** docs/DESIGN.md §<n> · **ADR:** <ADR-0NN, if any>
**Owner crates:** `launchdeck-<…>` · **Milestone:** M<n>

## 1. Purpose

What this area is for, in two or three sentences, and what it is explicitly
not for. Point at the non-goals in `docs/PROPOSAL.md` rather than restating
them.

## 2. User stories

- As a <privacy-minded user / home-lab user / power user / portable-toolkit
  user>, I want <…> so that <…>.

## 3. Surfaces

The settings pages, tray items, notifications or command-line flags this area
owns: what each shows, and what the user can do there. Name the shared
controls this area reuses rather than describing new ones. If it needs a new
shared control, say so here, because that is a decision.

## 4. <Domain sections>

One section per piece of the area, for example the job kind's fields, the
planner's rules, the guards, the vault entry types, the runtimes. Say what
each piece does, and what it refuses to do.

## 5. Data

- Which `config.toml` and `jobs.toml` keys this area owns, and their defaults.
- Its state DB tables, and what it stores under `state/` or a target's
  `.launchdeck/`.
- The format or schema version that changes if any of these change.

## 6. Scheduling, threads and idle cost

- Which triggers start it, and what is event-driven.
- What goes on a runner thread, and what crosses into the UI thread.
- Its retry behaviour, and which failures are not retryable.
- What runs when nothing is due (it should be nothing).

## 7. Secrets and destructive operations

- Every secret it touches, and how each stays out of logs, files and the
  settings process.
- Everything it can delete or overwrite, and which guard or confirmation
  covers each.

## 8. Failure and offline behaviour

What the user sees when:

- a share is unreachable or a container isn't mounted
- a dependency failed
- a file is locked
- an interpreter is missing
- the vault is locked

Each fallback is named in the UI, not silent. Say what is logged, and in which
category, and how the failure appears in the run history and the daily digest.

## 9. Implementation notes

- The crates this area lives in and reuses, and the files it owns.
- The Windows APIs it calls (in `launchdeck-platform-win`).
- The dependencies it adds, each with its ADR number.

## 10. Open questions

Numbered, so they can be answered in place later.

## What is implemented (<YYYY-MM-DD>)

The honest state: what works, what is stubbed, what was verified in the running
app (against temp folders, the test container or a real share), and what could
not be verified on this machine.
```
