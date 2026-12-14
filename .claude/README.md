# `.claude/` — agent scaffolding for Launch Deck

Everything here is instructions for Claude Code, not application code. The root
[CLAUDE.md](../CLAUDE.md) stays the law. These files split it into pieces that
load only when needed, so a session doesn't carry the whole rulebook for a
one-line fix.

The structure follows the owner's sibling projects (zenith-desklet and those
before it), adapted to Launch Deck. It keeps the same ledger, gate and branch
flow, and uses Launch Deck's own crates, milestones and specs.

The product and design documents:

- [`docs/PROPOSAL.md`](../docs/PROPOSAL.md) is the product authority: goals,
  non-goals, features and risks.
- [`docs/DESIGN.md`](../docs/DESIGN.md) is the design, section by section.
- [`docs/ROADMAP.md`](../docs/ROADMAP.md) has the six milestones M0–M5 and the
  open questions, all answered by the owner on 2026-12-13.

The files in this folder turn those documents into rules a session can hold.

The work itself lives in [docs/TASKS.md](../docs/TASKS.md):

- Items are `FEAT-`, `BUG-` and `CR-`. Each sits under one **task version**
  heading and has its own checklist.
- `/dev-task v0.0.1` runs everything under that heading. `/dev-task FEAT-0001`
  runs one item.
- A task version is the owner's batch label, not the app's release number.

## Commands (type these)

| Command | Does |
|---|---|
| [`/dev-task`](commands/dev-task.md) | Run every `docs/TASKS.md` item under a task version, or one item by id |
| [`/task-new`](commands/task-new.md) | File a new `FEAT` / `BUG` / `CR` item with the next free id |
| [`/feat`](commands/feat.md) | Implement a feature item: spec first, branch, reuse, guards, gate, app check, docs |
| [`/bug`](commands/bug.md) | Fix a bug item: prior art first, then a reproducing test, then the smallest fix |
| [`/cr`](commands/cr.md) | Work a change request: spec edit first, then the change, then a test that the old behaviour is gone |
| [`/review`](commands/review.md) | Review the current change with three reviewers in parallel; `--file` files the findings as items |
| [`/gate`](commands/gate.md) | Run the full gate and report, without fixing anything |
| [`/milestone`](commands/milestone.md) | Start, continue or finish a milestone (M0–M5) |
| [`/docsync`](commands/docsync.md) | Audit or apply the ledger and document updates a change owes |
| [`/gotcha`](commands/gotcha.md) | Record a mistake in `docs/GOTCHAS.md` under the right heading |

Throughout these files, `CR` means **change request**. The code review command
is `/review`.

## Agents (subagents, spawned by the commands or by name)

| Agent | Does | Writes code? | Model |
|---|---|---|---|
| [`rust-reviewer`](agents/rust-reviewer.md) | Reviews a diff against the project's rules, most severe first: scope, crate boundaries, secrets, sync guards, threads and idle cost, portability, child processes | no | `opus` |
| [`ui-auditor`](agents/ui-auditor.md) | Audits the tray, notifications, the settings app and the macro recorder: states, guards on destructive actions, casing, DPI, per-frame cost | no | `sonnet` |
| [`spec-guard`](agents/spec-guard.md) | Checks spec agreement and the paperwork: `TASKS`, `CHANGELOG`, `CHECKLIST`, README, `GOTCHAS` and ADRs | no | `sonnet` |
| [`task-auditor`](agents/task-auditor.md) | Hunts unsupported ticks, id drift and items under the wrong task version in `docs/TASKS.md` | no | `sonnet` |
| [`gate-runner`](agents/gate-runner.md) | Runs the gate and reports the failure with its output | no | `sonnet` |
| [`gotcha-scout`](agents/gotcha-scout.md) | Finds prior art for a symptom before the fix is written | no | `haiku` |
| [`Explore`](agents/Explore.md) (override) | Fast read-only repository and documentation search. This is the built-in agent, overridden to run on Haiku | no | `haiku` |

## Models

The session runs on Sonnet, with Opus on call as the advisor:

```bash
claude --model sonnet --advisor opus
```

The session consults Opus at three moments only:

1. Before a plan locks.
2. When the same error appears twice.
3. Before calling it done.

The exact wording is in [workflow.md](rules/workflow.md#the-opus-advisor).
`rust-reviewer` runs on Opus as the deterministic "before done" review. The
advisor adds a check of the whole transcript.

Search goes to Haiku, through `gotcha-scout` and the project's `Explore`
override. `Grep` is a tool, not a model: a `Grep` call in the main session
still runs on Sonnet.

## Rules (read the one for the area you are touching)

[`rules/00-index.md`](rules/00-index.md) maps them and lists the
non-negotiables:
[rust](rules/rust.md) · [ui](rules/ui.md) ·
[threads-and-scheduling](rules/threads-and-scheduling.md) ·
[security](rules/security.md) · [testing](rules/testing.md) ·
[build-and-run](rules/build-and-run.md) ·
[docs-and-release](rules/docs-and-release.md) · [git](rules/git.md) ·
[workflow](rules/workflow.md).

## Templates (fill-in forms)

[area spec](templates/spec-area.md) · [ADR](templates/adr.md) ·
[bug report](templates/bug-report.md) ·
[feature request](templates/feature-request.md) ·
[milestone plan](templates/milestone-plan.md).

## The short version

- **From M0, Launch Deck is a Cargo workspace.**
  - The binary is `apps/launchdeck` (package `launchdeck`, exe
    `LaunchDeck.exe`).
  - The library crates are `launchdeck-core`, `launchdeck-vault`,
    `launchdeck-sync`, `launchdeck-macro`, `launchdeck-platform-win`,
    `launchdeck-supervisor`, `launchdeck-log` and `launchdeck-settings`
    (DESIGN §17).
  - Each crate owns one concern. **All** Windows-only code lives in
    `launchdeck-platform-win`.
- **The ledger is what is to be done.**
  - `docs/TASKS.md` holds the work, by id and task version.
  - `docs/CHANGELOG.md` is what was done.
  - `docs/CHECKLIST.md` is how far the milestones got.
  - Ids are never reused, commits carry `Refs: <id>`, and a box is ticked only
    after that check ran and passed.
- **Specs are requirements.** `docs/PROPOSAL.md`, `docs/DESIGN.md`,
  `docs/ROADMAP.md`, `docs/DECISIONS.md` and `docs/specs/*.md` are the
  contract. If an implementation forces a design change, change the document in
  the same commit.
- **The gate is the definition of done.** It is these commands, plus the
  feature exercised in the running app with `--data-dir ./tmp-data`:
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test --workspace --locked -j 4` (`-j 4` is mandatory on this
    machine)
  - `cargo deny check`
  - `cargo run -p launchdeck -- --self-test`

  There is no code yet, so none of this runs before M0.
- **Secrets never leak.**
  - Container passwords live only in the vault, held in `secrecy`/`zeroize`
    types.
  - No secret goes into a log, a crash report, a config file, an export or
    test output.
  - Network passwords stay in Windows Credential Manager.
- **Sync never loses a file.** The target identity marker, the empty-source
  guard, the mass-deletion guard, the versions folder, atomic writes and dry
  runs are never bypassed (DESIGN §8.4).
- **Nothing polls when nothing is due.** The scheduler waits on a condition
  variable. File watching uses Windows notifications, and polling is a named
  fallback.
- **No tokio.** Use named threads and crossbeam channels. Child processes run
  in a Job Object with `CREATE_NO_WINDOW`.
- **Portable.** All app data lives under `LaunchDeckData/` beside the exe, with
  no fallback location. The single HKCU `Run` value is the one exception.
- **Read `docs/GOTCHAS.md`** for your area before fixing a bug, and add an
  entry for every new mistake you find.
- **Branch → push → CI green → merge to `main` → push.** Never merge red.

## Not included on purpose

There is no `settings.json` and there are no hooks. Permissions and automation
are the owner's choice, and a committed allowlist would apply to everyone who
clones the repo.

The model split is set by the launch flag (`--model sonnet --advisor opus`) or
by your user-level settings. `gotcha-scout` and `Explore` carry `model: haiku`
in their frontmatter.
