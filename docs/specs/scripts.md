# Spec — Script macros

**Status:** Accepted (owner, 2026-12-18: questions 26, 53 and 54) · **Milestone:** M1 · **Item:** FEAT-0028
**Design:** [DESIGN §9.1](../DESIGN.md#91-script-macros) · ADR-034 · questions 9, 26, 37

## 1. Purpose

A `macro.script` job starts one script or command and waits for it. This
spec says which program runs each runtime's script and where it is looked
for, how a script gets values from the vault, what "run as admin" can and
can't do, and what `detach` means. The child-process helper itself is
FEAT-0022, and the retry policy is [runner.md](runner.md).

## 2. User stories

- A Python, Node.js, Java, PowerShell or batch script of mine runs from a
  job with the interpreter I have installed, or a portable one I copied
  beside Launch Deck.
- When the interpreter is missing I am told what was looked for and where,
  when Launch Deck starts and again when the job runs.
- A script gets an API token from the vault in an environment variable, and
  the token never shows up in a log or the run history, even if the script
  prints it.
- A job can start a program and leave it running.

## 3. Surfaces

- `jobs.toml`: the `macro.script` fields in [jobs.md](jobs.md), with
  `detach` new.
- `LaunchDeckData\runtimes\`: portable interpreters. Only read.
- The run history: the script's output, as before.
- `logs\macro.log` (new): each start, exit code and time, each timeout, and
  the output line by line.

## 4. A run

### 4.1 Which program

| Runtime | Program | Arguments before the job's own |
|---|---|---|
| `cmd` | `%ComSpec%` | `/d /s /c "<command>"` (no AutoRun; the command keeps its own quotes) |
| `batch` | the batch file itself; Windows runs it with `cmd.exe` | none |
| `powershell` | `powershell.exe` | `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File <script>` |
| `pwsh` | `pwsh.exe` | the same |
| `python` | `py.exe`, else `python.exe` | `<script>` |
| `node` | `node.exe` | `<script>` |
| `java` | `java.exe` | `<script>` for a `.java` file, `-jar <script>` for a `.jar` |
| `cargo` | `cargo.exe` | a folder: `run --release --manifest-path <folder>\Cargo.toml --`; a file: `+nightly -Zscript <file>` |
| `exe` | the file itself | none |
| `custom` | `interpreter` | from `template` (§4.3) |

- `-ExecutionPolicy Bypass` applies to that one PowerShell process.
  `-NonInteractive` makes a script that asks a question fail instead of
  waiting for an answer nobody can give.
- **Batch arguments.** A batch file's arguments are escaped for `cmd.exe`
  by the Rust standard library, which refuses one it can't make safe; the
  run then fails without a retry. An argument can never run as a command.
- `interpreter` on a `batch` job is refused: Windows chooses `cmd.exe`.
- The `cargo` file form needs a nightly toolchain; without one, cargo's own
  error is the run's output.
- A `.pyw` file runs with the same interpreter as a `.py` one.

### 4.2 Where an interpreter is looked for (question 9)

1. `interpreter` in the job. If it is set and the file isn't there, the run
   fails: nothing else is looked for.
2. `LaunchDeckData\runtimes\<name>\<exe>`, then `…\<name>\bin\<exe>`:

   | Runtime | `<name>` | `<exe>` |
   |---|---|---|
   | `powershell` | `powershell` | `powershell.exe` |
   | `pwsh` | `pwsh` | `pwsh.exe` |
   | `python` | `python` | `python.exe` |
   | `node` | `node` | `node.exe` |
   | `java` | `java` | `java.exe` |
   | `cargo` | `cargo` | `cargo.exe` |

3. For `powershell` only: `%SystemRoot%\System32\WindowsPowerShell\v1.0\`.
4. The folders of `PATH`, in order. For `python`, `py.exe` is looked for on
   all of `PATH` before `python.exe`.

Not found is a failure that is **not retried**, naming the runtime and what
was looked for. Launch Deck never downloads or installs a runtime.

**When.** At every run, and once when Launch Deck starts: each enabled
script job whose interpreter isn't there is written to `macro.log` as a
warning. (The settings app will check when a job is saved, M3.)

**The script file** has to exist when the run starts. If it doesn't, the
run fails and **is retried**: its drive may not be connected yet.

### 4.3 A custom runtime's template

Words separated by spaces. The first must be `{interpreter}`. `{args}`
becomes the job's arguments, `{file}` the script, and any other word is
passed as written. There is no quoting inside a template: a fixed argument
with a space in it goes into `args`.

### 4.4 Folder, environment, window, timeout

- **Working folder:** `working_dir`, else the folder the script is in (a
  cargo project: the project folder). A `cmd` command without one runs in
  the agent's folder.
- **Environment:** the agent's, plus `env`, plus `secret_env` (§4.5). Only
  the child's environment is changed.
- **Window**, **timeout** and **exit codes**: as [runner.md §5](runner.md).

### 4.5 Vault values (question 53)

`secret_env = { NAME = "entry" }` puts the value of the vault's
`generic_secret` entry into the child's environment variable `NAME`.

- A locked vault is handled as for a mount ([mounts.md §4.3](mounts.md)):
  the run waits while the vault is being unlocked or its window is open,
  asks once itself unless the user locked it from the tray, and is
  `blocked`, not retried, if it stays locked.
- No vault, no such entry, or an entry that isn't a `generic_secret`: a
  failure, not retried, naming the entry.
- **The output is masked.** Every occurrence of a value the run was given
  is replaced by `***` in what is kept: the run history and `macro.log`.
  - Also masked: the value as the ANSI or the OEM code page shows it (a
    script that prints `ä` into a pipe without UTF-8), and the end of a
    value at the very start of output whose beginning was not kept.
  - A longer value is replaced before a shorter one it starts with.
  - Not caught: a script that transforms the value before printing it
    (base64, one character per line, another encoding).
- The value is never written to a command line, a log or `jobs.toml`.

### 4.6 Run as admin (question 54)

`run_as_admin = true` starts the program with Windows' `runas`, which shows
the UAC prompt **every time**, also for a scheduled run. Launch Deck itself
stays unelevated, so:

| | |
|---|---|
| Output | not captured |
| `env`, `secret_env` | **refused in `jobs.toml`** together with `run_as_admin`: Windows gives no way to hand them over, and a vault value never goes on a command line |
| Job Object | none; what it starts is not stopped with it |
| Timeout | the run ends as a failure, **not retried**, saying the program is still running and can't be stopped from here |
| Exit | the run is `cancelled`; the program is left running. **While the UAC prompt is open, Exit waits for it to be answered** (Windows gives no way to withdraw it); answered Yes, the program still starts (question 55) |
| The prompt is declined | a failure, not retried |
| A batch file's arguments | one holding `" & | < > ^ % !` is refused: Windows hands the line to `cmd.exe` as it is. This goes by the started file's extension (`.bat`, `.cmd`), whatever the runtime. An argument ending in `\` that has a space arrives with the backslash doubled |
| Exit codes | as for any script |

### 4.7 Detach (question 26, ADR-034)

`detach = true` starts the program and leaves it: the run is `success`,
"started … and left it running", as soon as Windows has started it.

- It is in no Job Object, so it outlives the run, Exit and a crash of
  Launch Deck. This is the one child that does.
- Nothing it writes is read, no timeout applies, and its exit code is never
  seen. `timeout`, `success_codes`, `final_codes` and `run_as_admin` are
  refused in `jobs.toml` together with `detach`.
- `env` and `secret_env` are given to it.
- Without `detach` nothing changes: whatever a script leaves running is
  stopped when the script ends.

## 5. Data

`jobs.toml` gains the optional key `detach` (default `false`); the format
stays 1.

## 6. Scheduling, threads and idle cost

No new thread. A run blocks its runner thread as before. An elevated run
blocks it for as long as the UAC prompt is open, and then until the program
ends or the timeout passes.

## 7. Secrets and destructive operations

- §4.5. The helper's errors name the program only, never an argument or
  the environment.
- `macro.log` and the history show the program's name and the output, not
  the arguments: an argument in `jobs.toml` may be something the user
  would not want repeated in a log.

## 8. Failure and offline behaviour

| Case | Retried |
|---|---|
| Interpreter not found, or `interpreter` set and gone | no |
| Script file not there | yes |
| Windows couldn't start the program | no |
| Exit code not in `success_codes` | yes, unless in `final_codes` |
| Timeout | yes (question 37); not for a run as admin |
| Vault locked | `blocked` |
| UAC declined | no |

## 9. Implementation notes

- `launchdeck-macro` (new crate, no Windows code): `interpreter`,
  `command`, `command_line`, and the texts for what wasn't found.
- `launchdeck-platform-win`: `child::start_detached`; `elevated::run`
  (`ShellExecuteExW`).
- `apps/launchdeck/src/scheduling.rs`: the run, masking, the start-up
  warning. `vault_desk.rs` hands out a `generic_secret` as well as a
  container entry.

## 10. Open questions

- A detached program started while Launch Deck itself runs inside a Job
  Object (the supervisor's, FEAT-0030, if it uses one) would be in that
  job. To settle there.
- A detached program inherits whatever inheritable handles the agent holds
  when it starts (the standard library always asks for inheritance). Today
  there are none; a pipe the supervisor hands the agent (FEAT-0030) must
  not be inheritable.
- Question 55: Exit while a UAC prompt is open.
- `python.exe` on `PATH` may be the Microsoft Store's placeholder, which
  only prints a hint. It is run as found.

## What is implemented (2026-12-18)

All of §4, with tests in `launchdeck-macro` and in the runner, and checked in
the agent with one job per runtime (docs/TASKS.md, FEAT-0028). **Not yet
checked on a real prompt:** §4.6, which needs the owner at the UAC prompt.
