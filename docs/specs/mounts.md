# Spec — VeraCrypt mounts

**Status:** Accepted (owner, 2026-12-18: questions 47 and 48) · **Milestone:** M1 · **Item:** FEAT-0026
**Design:** [DESIGN §5.3](../DESIGN.md#53-encrypted-containers-veracrypt), [§7](../DESIGN.md#7-secure-mounts) · ADR-008, ADR-023, ADR-024

## 1. Purpose

A `mount` job with `target = "veracrypt"` mounts or dismounts one VeraCrypt
container at one drive letter, with the password or keyfile from the vault.
Network shares are FEAT-0027.

Launch Deck drives `VeraCrypt.exe`; it does not talk to VeraCrypt's driver.
VeraCrypt's exit code says little (ADR-023), so Launch Deck looks at the
drive letter before and after and decides the outcome itself.

## 2. User stories

- At logon my container is at `W:` before the jobs that need it run, with no
  prompt.
- If Launch Deck restarts, it finds the container still mounted and does not
  mount it twice.
- When a mount fails I am told which of the few possible reasons it was.
- When I exit Launch Deck my containers are dismounted, unless a file on
  one is open.

## 3. Surfaces

- `jobs.toml`: the fields in [jobs.md](jobs.md) (`volume`, `letter`,
  `vault_entry`, `action`, `truecrypt`, `read_only`, `removable`,
  `veracrypt_path`).
- `config.toml`: `[general] dismount_on_exit` (§5.1).
- The run history: one row per attempt, kind `mount`.
- `logs\mount.log`: every VeraCrypt call with its command line redacted, its
  exit code and time, and what Launch Deck concluded.
- The Mounts page is M3.

## 4. A mount, step by step

All of it runs on a runner thread. A step that fails ends the attempt.

| # | Step | If it fails |
|---|---|---|
| 1 | **Find VeraCrypt** (§4.1) | failure, not retried |
| 2 | **TrueCrypt mode**: with `truecrypt = true`, the exe's version must be below 1.26 (§4.1) | failure, not retried, naming the version |
| 3 | **The container file exists.** A path starting `\Device\` is not checked | failure, **retried**: its drive may not be there yet |
| 4 | **The letter** (§4.2) | already mounted → `success`; taken → failure, not retried |
| 5 | **The secret** from the vault (§4.3) | locked → `blocked`; no vault or no entry → failure, not retried |
| 6 | **Run VeraCrypt** (§4.4), at most 5 minutes | timeout → failure, retried (question 37); cancelled on Exit |
| 7 | **Look at the letter again** (§4.5) | failure, not retried |
| 8 | **Remember** the volume's serial number for this job (§5.2) | |

A `blocked` run is not a failure and is not retried
([runner.md](runner.md)). Jobs that depend on the mount are blocked in turn.

### 4.1 Which VeraCrypt

- `veracrypt_path` in the job, when set. Otherwise the installed one: the
  folder of the uninstall entry's `UninstallString`
  (`HKLM\…\Uninstall\VeraCrypt`, read only), then
  `%ProgramFiles%\VeraCrypt\VeraCrypt.exe`.
- **Installed or portable** is decided by whether the `veracrypt` driver
  service is registered (`HKLM\SYSTEM\CurrentControlSet\Services\veracrypt`,
  read only), not by where the exe is.
  - **Installed:** VeraCrypt runs unelevated with no prompt, and its exit
    code is used together with the letter.
  - **Portable** (no driver service): VeraCrypt asks for UAC and its exit
    code is always 0. Launch Deck ignores the code and waits up to 2 minutes
    for the letter to appear (the prompt, then the key derivation). It checks
    the letter twice a second during that wait; this is a wait inside a
    run, not idle polling.
- **A `veracrypt_path` whose version differs from the installed driver's is
  refused** before it is started, naming both versions. Only one VeraCrypt
  version can run on a PC, and the other one answers with modal dialogs that
  hang the run (ADR-023).
- The version is the numeric `VS_FIXEDFILEINFO` one (`1.25.9.0`); 1.25.9's
  version *string* is only `1.25`.
- `/tc` is passed only when that version is below 1.26.

### 4.2 The letter before the mount

Launch Deck asks Windows what the letter is (`QueryDosDeviceW`). A VeraCrypt
volume's device is `\Device\VeraCryptVolume<letter>`.

| The letter is… | Result |
|---|---|
| free | go on |
| a VeraCrypt volume whose serial number is the one remembered for this job and this container file (§5.2) | `success`, "already mounted at T:". Nothing is started |
| a VeraCrypt volume Launch Deck has no such record of | failure, not retried: it can't tell whether it is this container. "Dismount it, or choose another letter" |
| anything else | failure, not retried, naming what holds it (its label, or its kind) |

If the letter is free but another letter holds a VeraCrypt volume with the
remembered serial, the container is already mounted there: failure, not
retried, naming that letter. VeraCrypt itself would answer exit 0 and mount
nothing.

Refusing a VeraCrypt volume it doesn't recognise is deliberate. Jobs that
depend on the mount would otherwise run against whatever happens to be at the
letter. The cost: a container the user mounted by hand before Launch Deck
ever mounted it has to be dismounted once.

Three limits of the serial number: a copy of a container file has the same
one; reformatting a mounted volume changes it (the job then refuses the
letter until the volume is dismounted once); and a volume whose file system
Windows can't read (ext4, unformatted) has none, so it mounts but is never
recognised as already mounted, and the next run refuses the letter.

The record is written by the `history` thread just after the mount. If
Launch Deck is killed in that instant, the next run refuses the letter
rather than mounting twice.

### 4.3 The secret (question 47)

The runner asks the agent's vault for the job's `vault_entry`.

| The vault is… | The run… |
|---|---|
| unlocked | gets the entry |
| being unlocked, or its unlock window is open | **waits**, then goes on when it is unlocked |
| locked by Launch Deck itself (sleep, idle, Windows lock) | asks for it once: unlock on this PC without asking where that is set up, otherwise the unlock window. Then waits as above. Nothing is asked while Windows is locked |
| locked from the tray (**Lock Vault**) | `blocked`, "the vault is locked". No window: the user locked it. If the user is unlocking it at that moment, the run waits as above |
| still locked after that (the window was closed, the saved key didn't open it) | `blocked`, "the vault is locked" |
| not created yet | failure, not retried, "the vault doesn't exist yet" |

- One closed window answers every run that was waiting; the window doesn't
  come back for the next one.
- A waiting run holds a runner thread. Exit ends the wait (`cancelled`).
- An entry that doesn't exist, or isn't a `container`, is a failure, not
  retried, naming the entry.

### 4.4 The VeraCrypt call

```
VeraCrypt.exe /v <volume> /l <letter> /q /s
    [/m ro] [/m rm] [/tc] [/pim <n>] [/hash <name>]
    [/k <keyfile path>]…  [/k \\.\pipe\LaunchDeck-<random>]
    /p <password>   |   /tryemptypass y
```

- Through the child-process helper: its own Job Object, no window.
- **Password** (ADR-024): `/p`, the one secret Launch Deck ever puts on a
  command line. It is a `secrecy` value until the helper builds the command
  line. Everywhere Launch Deck writes the command line it is `/p ***`.
- **Keyfile bytes in the entry**: served over a one-time pipe (§4.6) and
  never written to disk. With no password, `/tryemptypass y` and no `/p`.
- **Keyfile paths in the entry**: `/k <path>` each, with path tokens
  expanded.
- A portable VeraCrypt can't be given keyfile bytes: it restarts itself
  elevated, and the pipe serves only the process Launch Deck started. That
  job is refused, not retried, saying so.

### 4.5 The letter after the call

| VeraCrypt | The letter | Result |
|---|---|---|
| exit 0 (or portable) | a VeraCrypt volume | `success`, "mounted at T:" |
| exit 0 | not there | failure: "VeraCrypt reported success but T: didn't appear. The container may already be mounted at another letter" |
| portable | not there after 2 minutes | failure: "the volume didn't appear; was the UAC prompt declined?" |
| another exit code | not a VeraCrypt volume | failure: "VeraCrypt refused the container (exit code 1): a wrong password or keyfile, a wrong PIM or hash, or the file isn't a VeraCrypt volume" |

None of these is retried: a wrong password never is, and a second UAC
prompt would only nag. VeraCrypt's exit code 1 carries no reason; the file
and the letter were checked before the call, which leaves the reasons
named.

### 4.6 The keyfile pipe (ADR-024)

- `\\.\pipe\LaunchDeck-<32 random hex digits>`, made new for each mount.
- Created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, one instance, outbound only,
  remote clients rejected, and a DACL that allows only the current user.
- VeraCrypt starts suspended, so the pipe knows its process id before it
  can connect. A client with any other process id is disconnected and
  logged as a warning, and the pipe goes on waiting for the right one.
- The bytes are written **once**. The pipe is then closed, so a second
  client finds nothing to open.
- If VeraCrypt exits without having read it, the pipe is closed then.
- A short-lived thread, `keyfile-pipe`, serves it; it ends with the mount.

## 4.7 Dismount

**`action = "dismount"`:**

| The letter is… | Result |
|---|---|
| not a VeraCrypt volume | `success`, "nothing to dismount at T:" |
| a VeraCrypt volume | `VeraCrypt.exe /d <letter> /q /s`, then the letter is looked at again |
| …and gone | `success`, "dismounted T:" |
| …still there | failure, **retried**: "files are open on T:, so it wasn't dismounted" |

Launch Deck never passes `/f`. A forced dismount is a Mounts-page action with
a confirmation (M3).

**On Exit (question 48).** With `dismount_on_exit = true`, after every run
has been stopped, Launch Deck dismounts **every VeraCrypt volume on the PC**,
including ones the user mounted by hand: `VeraCrypt.exe /d /q /s`, at most
1 minute. Nothing is started when no letter holds a VeraCrypt volume. A
volume with open files stays mounted and is named in the error log. A
restart after a crash dismounts nothing.

## 5. Data

### 5.1 `config.toml`

```toml
[general]
dismount_on_exit = true     # dismount every VeraCrypt volume on Exit
```

`[general]`'s other keys (DESIGN §10.3) come with FEAT-0029.

### 5.2 The state database

Schema version 2 adds one table ([history.md §5.2](history.md)):

| `mounts` column | |
|---|---|
| `job_id` | primary key |
| `volume` | the container path the job had, expanded |
| `serial` | the mounted volume's serial number |
| `at` | when, UTC ms |

Written by the `history` thread after each successful mount; read once at
start into memory. Not a secret: a serial number identifies a file system,
it opens nothing.

## 6. Scheduling, threads and idle cost

- A mount is a run like any other: the scheduler decides when, the runner
  returns an outcome, and retries follow [runner.md §5](runner.md).
- New thread: `keyfile-pipe`, only while a keyfile mount's VeraCrypt runs.
- Nothing here runs while the agent idles.

## 7. Secrets and destructive operations

- A password or keyfile leaves the vault only as a `secrecy` value handed to
  the runner, and from there only to VeraCrypt: `/p`, or the pipe.
- No error, log line or history row contains one. VeraCrypt's own output is
  not kept for a mount.
- The mount command line is written only in its redacted form: `/p ***`,
  `/pim ***` (the PIM is a vault value) and `\\.\pipe\LaunchDeck-***`.
- The password's copies inside the agent on the way to the command line are
  not wiped (ROADMAP question 49, open).
- Nothing is ever force-dismounted, and nothing is elevated.

## 8. Failure and offline behaviour

| Case | What the user sees |
|---|---|
| VeraCrypt isn't installed and the job has no `veracrypt_path` | "VeraCrypt wasn't found. Install it, or set veracrypt_path in the job" |
| `truecrypt = true` with VeraCrypt 1.26 or later | The version, and that TrueCrypt mode ended with 1.25.9 |
| The container's drive isn't connected | failure, retried three times a minute apart |
| The rest | §4 |

## 9. Implementation notes

- `launchdeck-core/src/mount.rs`: the decisions (§4.2, §4.5), the command
  line and its redacted form. No Windows code; tested everywhere.
- `launchdeck-platform-win/src/veracrypt.rs`: finding the exe, its version,
  the driver service, drive letters. `keypipe.rs`: the pipe.
- `child::ChildSpec` gains `secret_args` (for `/p`) and `on_start` (the
  process id, before the child runs).
- `apps/launchdeck`: `mounts.rs` (the mount run, and dismount on Exit,
  called from `main.rs` after the tray loop has ended and every run with
  it), and `vault_desk.rs`.
- **The vault stays on the UI thread.** A runner files a request at the
  vault desk and sleeps on a condition variable; a wake-up message makes
  the UI thread look at the desk, and it looks again after every event, so
  an unlock, a closed window or a lock answers whoever waits. What to
  answer is one pure function, `vault_desk::answer`. Exit closes the desk,
  which ends every wait.
- The volume each job mounted last is kept in memory and in the `mounts`
  table (§5.2), written by the `history` thread.
- `RunOutcome::Blocked` is new: until now only the scheduler's dependency
  gate recorded `blocked`.

## 10. Open questions

- Logoff and shutdown don't go through Exit, so nothing is dismounted then
  (the startup and shutdown sequence is FEAT-0029).
- `[general]` doesn't refuse keys it doesn't know yet, because its other
  keys aren't read until FEAT-0029; a typo in `dismount_on_exit` is not
  reported until then.
- Exit dismounts every VeraCrypt volume even when no mount job is
  configured (question 48 as answered). Turn `dismount_on_exit` off to keep
  hand-mounted volumes.

## What is implemented (2026-12-18)

All of §4 and §5 (FEAT-0026), with installed VeraCrypt 1.25.9.

- **Seen in the running agent** (debug build, scratch data folder, two test
  containers made for it, a scratch vault unlocked on this PC): a password
  container mounted at `T:` and a keyfile container at `U:` over the pipe,
  both in under 2 s with no prompt and no window; a script job with
  `after` and `depends_on` on the mount then wrote to `T:`; a minute later
  both runs said "already mounted"; after a restart of the agent the volume
  still at `T:` was recognised from the state database; Exit dismounted
  both, and with a file held open on `T:` it dismounted `U:`, left `T:`
  mounted and wrote the error; with the vault locked and its unlock window
  open the two runs waited, and closing the window ended both as `blocked`,
  as did the next minute's runs at once, with no window. `mount.log` showed
  `/p ***` and `\\.\pipe\LaunchDeck-***`, and no test password was in any
  file of the data folder.
- **Not seen, because it can't be on this PC:** portable mode (only one
  VeraCrypt can be on a PC, and 1.25.9 is installed), a real TrueCrypt
  volume, a VeraCrypt 1.26 refusing `/tc`. Their decisions are unit-tested.
  **Portable mode may not work at all yet:** the copy VeraCrypt starts as
  administrator may land in the run's Job Object and be stopped with it
  when the first copy exits. It has to be tried on a PC without VeraCrypt
  installed before anyone relies on it.
- **Not seen in the agent, only in tests:** a wrong password, a letter in
  use, a missing container, an unrecognised volume at the letter, a
  dismount job, Lock Vault from the tray followed by a due mount.
- **Not built:** mounting *at startup*. Nothing fires `at_startup` until
  FEAT-0029, so the check above used a schedule; and until FEAT-0033 a
  vault entry can only be made by the developer example
  `apps/launchdeck/examples/make_test_vault.rs`.
- **Question 26's rider, answered for mounts:** VeraCrypt leaves no process
  behind after `/q /s`, and the Job Object ending doesn't undo the mount.
