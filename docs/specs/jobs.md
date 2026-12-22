# Spec — Jobs file (`jobs.toml`)

**Status:** draft · **Last updated:** 2026-12-15 · **Source:** docs/DESIGN.md §4, §5.2, §5.3, §9.1, §10.3–§10.5 · **ADR:** —
**Owner crates:** `launchdeck-core` · **Milestone:** M1 (FEAT-0018)

## 1. Purpose

`jobs.toml` holds every job (DESIGN §4). Users write it by hand until the
settings app arrives in M3, so it must refuse anything it doesn't understand,
and every error must name the file, the line and the column. This spec pins
the M1 fields that DESIGN only shows by example. It doesn't cover what a
job does when it runs; each kind's item covers that (FEAT-0026, FEAT-0027,
FEAT-0028).

## 2. User stories

- As a home-lab user, I want a typo in `jobs.toml` to stop with the line and
  column, so that a job I meant to run never silently disappears.
- As a portable-toolkit user, I want paths on the stick written as
  `{LD_DRIVE}\…`, so that the same file works whatever letter the stick gets.

## 3. Surfaces

- `--self-test` reports "jobs ok (N jobs)", or fails naming the line.
- The agent refuses to start on a broken `jobs.toml`, the same way it refuses
  a broken `config.toml`, showing the error.
- A missing `jobs.toml` means no jobs.

## 4. The file

### 4.1 Top level

| Key | Type | Default | Notes |
|---|---|---|---|
| `format` | integer | 1 | A newer format than the agent knows is refused (DESIGN §10.5) |
| `job` | array of tables (`[[job]]`) | none | One table per job, in the order the user wrote them |

Any other top-level key is an error.

### 4.2 Fields every job has

| Key | Type | Default | Notes |
|---|---|---|---|
| `id` | string | required | Stable; other jobs point at it. Unique, compared exactly. No spaces |
| `name` | string | required | Unique, ignoring case, so the tray menu is never ambiguous |
| `enabled` | bool | `true` | |
| `kind` | string | required | `mount` or `macro.script` in M1 (§4.4) |
| `triggers` | array of inline tables | `[]` | §4.3. Every job can also be run by hand |
| `conditions` | inline table | none | All that are given must hold (DESIGN §4.3): `on_ac_power` (bool), `path_exists` (path), `host_reachable` (host name or address), `idle_for` (duration), `network_name` (a network's name as Windows shows it, matched whatever its case; an empty one is refused; FEAT-0035) |
| `depends_on` | array of ids | `[]` | Each must be another job's `id`. A cycle through `depends_on` and `after` triggers is an error naming the jobs in it |
| `catch_up` | string | `"once"` | `once` or `skip` (DESIGN §4.2) |
| `retry` | inline table | config's `[retry]` delays | `{ delay = <duration> }`. Only the delay is per job; the number of retries is fixed by the trigger (DESIGN §4.4, [runner.md §5](runner.md#5-failures-and-retries)) |
| `notify` | inline table | none | `{ on_failure = true }`: a notice when this job fails for good |

### 4.3 Triggers

Each entry has exactly one trigger key:

| Entry | Meaning |
|---|---|
| `{ at_startup = true }` | The startup sequence |
| `{ schedule = "<expression>" }` | DESIGN §4.2's forms. FEAT-0018 checks only that it's a non-empty string; FEAT-0023 parses it and reports errors at its line |
| `{ after = "<id>" }` or `{ after = "<id>", outcome = "success" \| "failure" \| "any" }` | Another job's run ended; `outcome` defaults to `success`. The id must exist, and `after` can't close a loop (§4.2) |

`realtime` (M2), `hotkey` (M4) and `on_event` (a later milestone) are refused
with a message naming the milestone, never ignored.

### 4.4 Kinds

`sync` (M2), `macro.input` and `macro.keepawake` (M4) are refused with a
message naming the milestone. A field that doesn't belong to the job's kind is
an error at that field's line.

**`kind = "mount"`, `target = "veracrypt"`** (DESIGN §5.3, §7):

| Key | Type | Default | Notes |
|---|---|---|---|
| `target` | string | required | `veracrypt` or `share` |
| `action` | string | `"mount"` | `mount` or `dismount` |
| `volume` | path | required to mount | The container file |
| `letter` | string | required | One letter, `A`–`Z` |
| `vault_entry` | string | required to mount | The `container` entry with its password or keyfile (DESIGN §6.3) |
| `truecrypt` | bool | `false` | Passes `/tc` (only to a VeraCrypt below 1.26) |
| `read_only` | bool | `false` | `/m ro` |
| `removable` | bool | `false` | `/m rm` |
| `veracrypt_path` | path | the installed VeraCrypt | A portable VeraCrypt prompts for UAC on every call (ADR-023) |

**`kind = "mount"`, `target = "share"`** (DESIGN §5.2):

| Key | Type | Default | Notes |
|---|---|---|---|
| `action` | string | `"mount"` | `mount` (connect) or `dismount` (disconnect) |
| `path` | string | required | A UNC path, starting `\\` |
| `letter` | string | none | Maps the share to this letter for the session only |

**`kind = "macro.script"`** (DESIGN §9.1):

| Key | Type | Default | Notes |
|---|---|---|---|
| `runtime` | string | required | `cmd`, `batch`, `powershell`, `pwsh`, `python`, `node`, `java`, `cargo`, `exe` or `custom` |
| `command` | string | — | The inline command; `cmd` only, and required for it |
| `script` | path | — | The file to run; required for every runtime but `cmd` |
| `args` | array of strings | `[]` | |
| `working_dir` | path | the script's folder | |
| `env` | table of strings | `{}` | Added to the child's environment only |
| `secret_env` | table of strings | `{}` | Environment variable → vault `generic_secret` name; the value never appears in the file |
| `window` | string | `"hidden"` | `hidden`, `visible` or `minimized` |
| `timeout` | duration | `"10m"` | `"0"` means none |
| `success_codes` | array of integers | `[0]` | |
| `final_codes` | array of integers | `[]` | Failures with these codes are not retried (DESIGN §4.4) |
| `interpreter` | path | found by lookup | Overrides the lookup (DESIGN §9.1, Q9); required for `custom` |
| `template` | string | none | `custom` only: `{interpreter} {args} {file}` |
| `run_as_admin` | bool | `false` | Through `runas`, with a UAC prompt every time. Not with `env` or `secret_env` ([scripts.md §4.6](scripts.md)) |
| `detach` | bool | `false` | Starts the program and leaves it running. Not with `timeout`, `success_codes`, `final_codes` or `run_as_admin` ([scripts.md §4.7](scripts.md)) |

### 4.5 Values

- **Durations** are a whole number and a unit: `"90s"`, `"10m"`, `"2h"`,
  `"1d"`, or `"0"`.
- **Paths** are written as TOML literal strings (single quotes), as DESIGN
  §10.4 says.
  - A relative path is relative to the data folder.
  - Paths may use `{LD_DRIVE}`, `{LD_DATA}`, `{LD_EXE_DIR}`, `{USERPROFILE}`
    and `{DESKTOP}`.
  - A brace pair holding a capital letter followed by capital letters, digits
    and `_` that isn't one of these five is an error (a misspelt token). Any other brace is just
    part of the name.
  - There is no escape, so a folder literally named like a token (such as
    `{ARCHIVE}`) can't be written in `jobs.toml`. That's an accepted limit.
  - The file keeps tokens as written; they're expanded when the job runs,
    with values the agent supplies.

## 5. Data

`jobs.toml` in the data folder, format 1. Adding an optional key keeps format
1; renaming or removing one, or changing a default, moves it to 2 with a
migration (DESIGN §10.5).

## 6. Scheduling, threads and idle cost

Loading happens once at start, on the main thread, before anything is
scheduled. Nothing here runs while the agent idles.

## 7. Secrets and destructive operations

`jobs.toml` holds no secret. It names vault entries (`vault_entry`,
`secret_env`); their values stay in the vault (DESIGN §6). Loading deletes
and writes nothing.

## 8. Failure and offline behaviour

Every error is one line: `<file>, line <L>, column <C>: <what's wrong>`,
naming the job where there is one. The first error stops the load. A cycle
names every job in it.
