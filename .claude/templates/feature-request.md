# Template — feature request

Hand this to `/feat` to build it now, or to `/task-new feat --version v0.0.1`
to schedule it. Either way it becomes a `FEAT-dddd` item in
[docs/TASKS.md](../../docs/TASKS.md).

Unclear requirements get questions back before any code is written, so the
more of this you fill in, the less there is to ask. The **Behaviour** and
**Done when** sections become the item's checklist, so write them as things
someone can check.

```markdown
## What

One or two sentences: the capability, in terms of what the user can then do.

## Where

Area: scheduler and triggers · vault · secure mounts · network shares · sync
engine · script macros · input macros · keep-awake · hotkeys · settings app ·
tray and notifications · startup and supervisor · logging and history ·
updater (or "new area")
Surface: the tray menu · a notification · a settings page (which) · the
recorder · the command line · none

## Why

The task it unblocks. Which milestone of `docs/ROADMAP.md` it belongs to, and
whether it is part of that milestone's checklist or extra to it.

## Data

- A new **job kind**, trigger or condition? Give its fields, their defaults,
  and the `RunOutcome` values it can return.
- Event-driven or polled? If polled, why there is no Windows notification to
  use.
- New `config.toml` or `jobs.toml` keys? Which ones, and their defaults. Does
  the `format` number change?
- Anything stored in the vault or the state DB? Then a format or schema change
  is involved; say how existing data is migrated.

## Behaviour

- Normal case: …
- Empty case: what the page or job shows with nothing to show.
- Error case: what the user sees when it fails, whether it is retryable
  (scheduled: 3, real time: 5), and how it appears in the daily digest.
- Offline / unmounted case: what happens when a share is unreachable or a
  container isn't mounted. Which dependency or guard stops it?
- Idle cost: what runs when nothing is due (it should be nothing).

## Secrets, files and permissions

- Does this touch a secret? Then how does it stay a `secrecy` type, out of
  logs, and out of the settings process?
- Does it write or delete user files? Then which sync guards apply, and where
  do versions go?
- Does it launch a process? Then which runtime, under what timeout, and is
  elevation involved?
- Does it write outside `LaunchDeckData/`? Then it needs an ADR and the
  owner's approval.

## Guards

List anything that needs confirming before it happens: deleting a job or a
vault entry, restoring versions, a force dismount, approving a mass deletion,
turning off autostart. Each one needs a guard, and a delete that can't be
undone must say so.

## Out of scope

What this explicitly does not include, so it doesn't grow.

## Done when

The checks that would convince you: a test asserting …, plus this seen working
in the running app on a scratch `--data-dir`, against temp folders or the test
container, with Task Manager showing what idle CPU.
```

## What `/feat` adds on its own

`/feat` adds these without being asked:

- the ledger item and its four closing boxes
- a DESIGN update in the same commit
- reuse of the existing crates rather than new ones
- secrets kept in `secrecy` types and the sync guards kept intact
- the gate and the running-app check
- the `docs/CHANGELOG.md`, `docs/CHECKLIST.md` and README lines
