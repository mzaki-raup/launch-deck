# Working on this project

## Before coding

1. **Understand before changing.** First read the module, its tests, its
   callers, and the relevant section of `docs/DESIGN.md` or `docs/specs/`.
2. **Check [docs/GOTCHAS.md](../../docs/GOTCHAS.md)** for your area before
   fixing a bug, so you don't repeat a recorded mistake.
3. **Restate** the task in one or two sentences. List the files to change and
   the existing functions to reuse, and note what else could break.
4. **Ask before implementing** when requirements are unclear. State your
   assumptions, and present the alternatives instead of picking one silently.
   - The open questions at the end of `docs/ROADMAP.md` were all answered by
     the owner on 2026-12-13, and the answers are in the documents they
     changed. A new question goes there, numbered on, and is never answered
     by you in code.
   - If a task depends on an unanswered question, ask it.

## The Opus advisor

The session runs on Sonnet, with Opus on call (`--advisor opus`). The advisor
sees the whole transcript, so it is worth its cost only at three moments:

1. **Before a plan locks.** After the restate and the spec read, before the
   first edit, ask it to critique the plan. Don't ask it to write code.
2. **When the same error appears twice.** Before a third attempt, give it both
   failures and ask what the evidence actually supports.
3. **Before calling it done.** After the gate and the running-app check, and
   before marking anything `Completed` or shipping it, ask it to check the
   diff against the item and the rules.
   - If `/review` already ran, its `rust-reviewer` pass is the deterministic
     Opus check.
   - Consult the advisor as well only when the change is high-risk (vault,
     sync guards, mounts) or the review left something unresolved.

Don't consult it on routine turns or trivial changes. If it is unavailable,
say so and continue; never block the task on it.

## While coding

- **Smallest change that works.** No speculative features, no "flexibility"
  nobody asked for, no refactors of working code, and no dependency upgrades
  unless required.
- **Surgical edits.**
  - Don't touch adjacent code, comments or formatting.
  - Match the existing style.
  - Remove only the imports or functions your change made unused.
  - Mention unrelated dead code, but don't delete it.
- **Never restructure code just to pass a test.** Fix the logic. If a test
  seems wrong, explain why and ask.
- **Never weaken or delete tests** to get green. Report anything you couldn't
  fix.
- **Check side effects.** Run the full gate, not just the affected test, and
  check the other crates that call the changed code.

## After coding

1. **Update the docs the change touches**, with a line for every add, change,
   delete or fix (see [docs-and-release.md](docs-and-release.md)):
   - [`docs/TASKS.md`](../../docs/TASKS.md): the item's boxes and state
   - `README.md`
   - the affected `docs/DESIGN.md` section or `docs/specs/<area>.md`
   - `docs/CHECKLIST.md`
   - the Unreleased section of `docs/CHANGELOG.md`
2. **Verify the feature in the running app**, not only in tests, before
   marking anything Completed. Use a scratch `--data-dir`, and only temp
   folders and the test container.
3. **Ship through a branch.** Push it, wait for CI to go green, then merge into
   `main` and push. Never merge while CI is red; see [git.md](git.md).
4. **Record every new mistake** you found and fixed in `docs/GOTCHAS.md`,
   under the matching heading.
5. **Summarise** what changed, why, and any side effects or follow-ups.

## Milestones

Delivery follows the six milestones of
[`docs/ROADMAP.md`](../../docs/ROADMAP.md):

- **M0** Foundation and platform spikes
- **M1** Job engine, vault, secure mounts, script macros and supervisor
- **M2** Sync engine
- **M3** Settings app
- **M4** Two-way sync, input macros, keep-awake and hotkeys
- **M5** Polish → v1.0

Rules for working them:

- **Work the milestones in order.** Don't open a later one while an earlier
  one is still open, unless the owner says so.
- **A milestone is several ledger items, not one big item.** They sit under
  one task version heading, each with `**Milestone:** M<n>`. `/milestone M<n>`
  drives it.
- **Track each item** as `Completed`, `In-Progress`, `Pending` or `Blocked`.
- **Before marking a milestone done**, all of these must hold:
  - its **exit criteria from the roadmap** are met
  - all gate checks pass
  - the feature has been exercised in the running app, with `--data-dir` on a
    scratch folder

  Update [`docs/CHECKLIST.md`](../../docs/CHECKLIST.md) right after that
  verification. Write down any check that could not be made on this machine,
  rather than implying it passed.
- **M0's spikes end in ADRs, not code you keep by accident.** Record what each
  spike found in [`docs/DECISIONS.md`](../../docs/DECISIONS.md) before anything
  is built on it (DESIGN §5.6).

## Specs are requirements

- Read the relevant section of `docs/DESIGN.md`, or the area's spec in
  `docs/specs/`, before implementing.
- If the implementation forces a design change, update that document **in the
  same commit**.
- When an area is about to be built and its DESIGN section is not enough to
  work from, first write `docs/specs/<area>.md` from
  [templates/spec-area.md](../templates/spec-area.md).

## Editing files safely

These traps have cost real work on the owner's sibling projects
(`docs/GOTCHAS.md` → "Patch Scripts and Text Editing"):

- **Prefer the Edit tool.** If you must script an edit, write the script to a
  file and run it rather than piping a heredoc. Quote heredocs (`<<'EOF'`) when
  you do use them. **Any double-quoted shell string eats backticks**, and
  Markdown here is full of them.
- **Python on Windows writes CRLF** unless you open files with `newline=''`.
- **Make each patch step idempotent**, and test for a marker that exists only
  *after* that step. Re-running a half-applied patch has duplicated whole
  functions.
- **Don't write Windows paths with escapes inside Python or TOML strings.**
  Use raw strings (`r"C:\Users\..."`) and TOML literal strings (single
  quotes). `"C:\Users"` fails on `\U`, and an invalid TOML escape fails the
  whole file. `jobs.toml` is full of user paths, so users will hit this too;
  the loader's error must name the file and the line.
- **Insert new Rust functions before the `#[cfg(test)] mod tests` block.**
  Never append with `cat >>`.
