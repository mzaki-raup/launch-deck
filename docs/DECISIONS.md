# Decisions (ADR log)

**Last updated:** 2026-12-16

One record per decision a later reader would otherwise have to guess at: a new
dependency, an external program or endpoint, a storage format, a thread or
process change, a platform restriction, a security boundary. Numbering
continues from the last record in this file and is never reused. Use
[.claude/templates/adr.md](../.claude/templates/adr.md).

**Status** is `Proposed` until the owner approves it, `Accepted` once approved,
`Implemented M<n>` once code lands against it, and `Superseded by ADR-0NN` when
it is replaced — never silently edited. Every record is now **Accepted**
except the two superseded ones:
- ADR-001, ADR-012 and ADR-022 (the M0 dependencies and the tray API) were
  accepted by the owner on 2026-12-14.
- ADR-016 and ADR-018–019 came from the owner's answers to the roadmap's open
  questions on 2026-12-13.
- ADR-021 was accepted when the owner asked for the pipelines on 2026-12-14,
  except when publishing starts, which is open question 14.
- ADR-023 and ADR-024 (spikes 1 and 2) were accepted by the owner on
  2026-12-14 and 2026-12-15.
- ADR-025 to ADR-028 (spikes 3 to 6), and the remaining design records
  (ADR-002 to ADR-011, ADR-013 to ADR-015), were accepted by the owner on
  2026-12-15.

ADR-017 is **Superseded** by ADR-020, because it misread the answer to Q2, and
ADR-020 by ADR-023. ADR-004, ADR-008 and ADR-014 carry dated amendments from
the owner's answers and the spikes.
ADR-029 (M1's dependencies) was accepted by the owner on 2026-12-15.
ADR-030 (vault format 1 and its KDF) was accepted by the owner on 2026-12-16.
ADR-031 (the vault worker thread) and ADR-032 (the dark theme from documented calls) were accepted by the owner on 2026-12-16. ADR-033 (the history thread) was accepted on 2026-12-18.

---

## ADR-001 · A Cargo workspace of `launchdeck-*` crates, not a single crate

**Status:** Accepted (owner, 2026-12-14) · Implemented M0 (FEAT-0001) · **Milestone:** M0

**Context.** Windows code must stay isolated, and the job engine, vault, sync
planner and macro model must be testable without Windows. A single crate makes
those boundaries advisory only.

**Decision.** A workspace (DESIGN §17): binary `apps/launchdeck` (package
`launchdeck`, exe `LaunchDeck.exe`) and libraries `launchdeck-core`,
`launchdeck-vault`, `launchdeck-sync`, `launchdeck-macro`,
`launchdeck-platform-win`, `launchdeck-supervisor`, `launchdeck-log`,
`launchdeck-settings`. The version lives once in `[workspace.package]`; `path`
dependencies never repeat it.

**Consequences.** More `Cargo.toml` files. Every gate command is
`--workspace`. Clippy on Linux enforces that Windows code stays in
`launchdeck-platform-win`.

---

## ADR-002 · One exe in three roles: supervisor, agent, settings

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1, M3

**Context.** The agent must stay small and always on; the settings UI is heavy
and rarely open; a crash must not leave containers half-mounted or the startup
sequence half-done.

**Decision.** `LaunchDeck.exe` with no flags is the supervisor; `--agent` runs
the tray, scheduler, runner and vault; `--settings` runs the egui app on demand.
Agent and settings talk over a named pipe (DESIGN §1, §3).

**Consequences.** IPC to design and test. The vault key never crosses the pipe
(DESIGN §6.4). Debugging uses `--agent` directly.

---

## ADR-003 · Threads and channels, no async runtime

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1

**Context.** The agent waits for timers, file events and child processes; it
does little networking (only SMB through the file system, and the update check).

**Decision.** Named threads (UI, scheduler, runner pool, watcher, input, IPC,
log) and `crossbeam-channel` (DESIGN §3). Blocking I/O on runner threads. No
tokio; `deny.toml` bans it.

**Consequences.** No `async fn` in library crates. Cancellation is explicit
(a flag checked between files, Job Object termination for children).

---

## ADR-004 · Portable: one data folder beside the exe, no fallback, static CRT

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M0

**Context.** The product runs from a USB stick or a copied folder.

**Decision.** All data in `LaunchDeckData\` beside the exe (or `--data-dir`).
Not writable → a clear message and exit; no `%APPDATA%` fallback. The MSVC
runtime is linked statically (`+crt-static` in `.cargo/config.toml`). The only
write outside the folder is the HKCU `Run` value while *Start with Windows* is
on.

*Amended 2026-12-13 (owner, Q2):* if mounts need admin rights and the user
turns on *Mount without prompts*, one on-demand Task Scheduler task is the
second write outside the folder (ADR-020). Nothing else.
*Amended 2026-12-15 (ADR-023):* that task is dropped. Mounts use installed
VeraCrypt, so the HKCU `Run` value is again the only write outside the folder.

**Consequences.** A slightly larger exe. A folder under `Program Files` is
refused. Paths on the exe's own drive are stored with `{LD_DRIVE}`.

---

## ADR-005 · Vault: Argon2id key derivation, XChaCha20-Poly1305, wrapped vault key

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1

**Context.** Container passwords must be stored so that a copy of the data
folder reveals nothing without the master password.

**Options.**

| Option | For | Against |
|---|---|---|
| **RustCrypto `argon2` + `chacha20poly1305`** | Pure Rust, audited primitives, no C toolchain, nonce-misuse margin of XChaCha | We own the file format |
| `age` | Proven format | Passphrase mode uses scrypt; less control over key wrapping and DPAPI second wrap |
| DPAPI only | No master password | Not portable at all |

**Decision.** Argon2id (m = 64 MiB, t = 3, p = 1 to start, tuned in M1) derives
a key-encryption key that wraps a random 256-bit vault key; entries are
encrypted with XChaCha20-Poly1305, header as associated data (DESIGN §6.1).
Secrets in memory are `secrecy`/`zeroize` types.

**Consequences.** A format to version and fuzz. The header (wrapped key, wrap
nonce, body nonce, KDF parameters) is the body's associated data, so a password
change re-encrypts the small body too. A forgotten password is unrecoverable
unless the recovery key was printed.

---

## ADR-006 · Network passwords stay in Windows Credential Manager

**Status:** Accepted (owner, 2026-12-15; confirmed by ADR-025) · **Milestone:** M1 (spike 3 in M0)

**Context.** The idea says network passwords come from the OS.

**Decision.** Launch Deck stores no network password. It connects with
`WNetAddConnection2W` and `NULL` credentials, letting Windows apply the saved
credential (DESIGN §5.2). Generic credentials, which can be read, are a
fallback only if spike 3 shows it is needed.

**Consequences.** The user manages share passwords in Windows. A share with no
saved credential fails with a message pointing at Credential Manager.

**Amended 2026-12-18 (owner, ROADMAP question 51; FEAT-0027).** Launch Deck
doesn't look for a saved credential before connecting. With none saved,
Windows tries the user's own Windows logon, which is right for a server that
knows that account. If the server rejects it, the run fails without a retry
and the message points at Credential Manager.

---

## ADR-007 · SQLite (`rusqlite`, bundled) for run history and sync state

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1

**Context.** Run history is queried by day, job and outcome (History page,
daily digest); sync state is a large per-path table that must survive a crash
mid-pass.

**Options.**

| Option | For | Against |
|---|---|---|
| **SQLite via `rusqlite` (`bundled`)** | Transactions, queries, one file, crash-safe | C code compiled with `cc` |
| `redb` | Pure Rust | Key-value only; the digest's queries become hand-written scans |
| TOML/JSON files | Readable | Not crash-safe at 100,000 paths |

**Decision.** `rusqlite` with `bundled` (static, so portability holds), one
database `state\launchdeck.db`, WAL mode.

**Consequences.** A C build step (MSVC is already required). Schema migrations
versioned with the data folder's `format`.

---

## ADR-008 · VeraCrypt driven through its command line

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1 (spikes 1–2 in M0)

**Context.** VeraCrypt has no stable library API for mounting on Windows.

**Decision.** Run `VeraCrypt.exe /q /s ...` as a child process (DESIGN §5.3),
check the exit code **and** the volume's appearance.

*Amended 2026-12-13 (owner, Q3):* TrueCrypt volumes are supported only through
an older VeraCrypt (one that still has TrueCrypt mode, 1.25.9 or earlier —
spike 1 confirms the cut-off) that the user points at per mount job. The agent
checks that exe's file version and refuses TrueCrypt mode on a VeraCrypt
without it. The settings page warns that an old VeraCrypt lacks later security
fixes.

*Amended 2026-12-15 (ADR-023, ADR-024):* mounts use the installed VeraCrypt,
unelevated; a portable VeraCrypt prompts for UAC and is judged by the volume
appearing, never by its exit code. A keyfile container gets its key over a
one-time pipe; `/p` is used only for a container that keeps a password, and
the consequence below applies only to those. TrueCrypt mode needs 1.25.9 or
earlier (Q15).

**Consequences.** The password is passed on the command line (`/p`) for the
life of that process — measured in spike 2 and documented as a residual risk.
Mount command lines are redacted in logs.

---

## ADR-009 · The settings app in egui, in its own process

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M3

**Decision.** `egui`/`eframe` with `default-features = false` (a default font
feature brought a non-allowed licence in a sibling project), only while the
window is open.

**Consequences.** Continuous repaint doesn't matter (it exits when closed). The
recorder overlay is a small separate window owned by the agent's input thread,
not egui.

---

## ADR-010 · Sync: safety before cleverness; no CRDT or OT; delta later

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M2, M4, M5

**Context.** The idea lists Delta/rolling checksum, wholesale and timestamp
sync, CRDT, OT, directionality and change detection.

**Decision.** v1 ships Mirror, Contribute, Backup and Two-way with metadata,
metadata+hash and hash detection and a per-job state DB, and the guards in
DESIGN §8.4 (identity marker, empty source, mass deletion, versions, atomic
writes, dry run). Two-way conflicts follow a policy, default keep both. CRDT and
OT are non-goals (PROPOSAL §4): they merge edits inside one document, which is
not what folder sync sees. Block-level delta comes in M5, opt-in, against stored
signatures (DESIGN §8.7).

**Consequences.** The first sync release recopies whole files. The guards cost
a few extra checks per pass and are never bypassable.

---

## ADR-011 · Supervisor with heartbeat, backoff, startup journal and safe mode

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M1

**Decision.** As in the sibling projects: heartbeat every 5 s, restart backoff
1/2/5/10/30 s, hang after 30 s, safe mode after 3 crashes in 2 min. New here:
the **startup journal**, so a restarted agent resumes the startup sequence, and
mount jobs that detect "already mounted" so a resume never mounts twice
(DESIGN §7, §12).

**Consequences.** Mount and sync jobs must be idempotent; tests prove it.

---

## ADR-012 · Logging local, by category, secrets never logged

**Status:** Accepted (owner, 2026-12-14) · Implemented M0 (FEAT-0003) · **Milestone:** M0, M1

**Decision.** `tracing` with one rolling file per category (DESIGN §13), a
background log thread, `redact = true` by default, mount command lines
redacted, and a test that greps every log and crash report for the test
passwords. Nothing uploaded.

---

## ADR-013 · Notifications through the tray balloon, no AppUserModelID

**Status:** Accepted (owner, 2026-12-15; confirmed by ADR-028) · **Milestone:** M1 (spike 6 in M0)

**Context.** Proper toasts for an unpackaged app need an AUMID, registered in
the registry or through a Start-menu shortcut — a write outside the data
folder.

**Decision.** Use `Shell_NotifyIcon` with `NIF_INFO`, which Windows 10/11 shows
as a toast without registration (to be confirmed by spike 6).

**Consequences.** No toast buttons or history grouping beyond what Windows
gives balloon notifications.

---

## ADR-014 · Input macros are mouse-only

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M4 (spike 5 in M0)

**Decision.** `WH_MOUSE_LL` for recording and `SendInput` for playback, on a
dedicated input thread that exists only while recording or playing. No keyboard
hook in v1 (PROPOSAL §4).

*Amended 2026-12-13 (owner, Q8):* a later version may add "send keys" steps
that the user types into the review table; there will never be a keyboard
recorder or keyboard hook.

*Amended 2026-12-15 (ADR-027):* the agent is per-monitor-aware v2. Playback
checks the foreground window's integrity level before it starts and verifies
each injected move with `GetCursorPos`, because UIPI drops input silently. The
recorder ignores injected events.

**Consequences.** Can't drive elevated windows (UIPI); the editor warns.
Antivirus is less likely to flag a mouse-only hook than a keyboard one.

---

## ADR-015 · Updates verified by SHA-256 and minisign, applied by the supervisor

**Status:** Accepted (owner, 2026-12-15) · **Milestone:** M5

**Decision.** As in the sibling projects (DESIGN §16): only `keys/minisign.pub`
is committed; the private key never enters the repository (`.gitignore`).

**Consequences.** Release assets are a contract with every installed copy;
renaming one breaks updates.

---

## ADR-016 · The vault unlocks without asking, through a per-PC DPAPI wrap

**Status:** Accepted 2026-12-13 (owner, Q1) · **Milestone:** M1

**Context.** Mounting at logon either needs the master password typed at every
logon, or a way to open the vault unattended. Portability says the vault must
still open anywhere with the master password.

**Options.**

| Option | For | Against |
|---|---|---|
| **DPAPI wrap per PC and user, default on** | No prompt at logon; the folder still opens anywhere with the master password | Anyone signed in as that Windows user on that PC can use the vault |
| Ask at logon | Strongest; fully portable | A prompt at every logon |
| Ask when needed | Prompt only when a vault job runs | Startup mounts still prompt |

**Decision.** `unlock = "this_pc"` is the default. The random vault key
(ADR-005) is also wrapped with `CryptProtectData` (current user) into
`vault\dpapi-<machine-sid-hash>.bin`. On a PC with no wrap, the master password
is asked once and the wrap is written unless the user unticks "remember on this
PC" (DESIGN §6.2). The other two modes remain options.

**Consequences.** DPAPI calls live in `launchdeck-platform-win`. The Vault page
states the trade-off, lists remembered PCs (inside the encrypted vault) and can
forget the current one. A master-password change keeps every wrap valid,
because the wraps hold the vault key, not the password.

**Amendment (FEAT-0020, 2026-12-16).** The file is `vault\dpapi-<hash>.bin`,
the hash (FNV-1a) of this PC's `MachineGuid`, read-only from HKLM, and the
user's SID, because one portable folder serves several PCs *and* users. The
wrap passes optional entropy of a fixed label plus the `MachineGuid`, so a
profile whose DPAPI keys roam or are copied still can't open it on another PC.

---

## ADR-017 · Elevated mounts go through UAC, one prompt per mount

**Status:** Superseded by ADR-020 (2026-12-13: this record misread the owner's answer to Q2 — the owner wants elevated mounts to run unattended, without a prompt) · **Milestone:** M1 (spike 1 in M0)

**Context.** If VeraCrypt needs admin rights to mount, the HKCU `Run` autostart
starts Launch Deck unelevated.

**Options.**

| Option | For | Against |
|---|---|---|
| **UAC prompt per mount (`ShellExecuteExW` `runas`)** | Nothing installed outside the data folder; the agent stays unelevated | A prompt per elevated mount at logon |
| Task Scheduler logon task, highest privileges | No prompt | A second write outside the folder; the whole agent runs elevated |

**Decision.** UAC per mount, only for mounts that spike 1 shows need it. The
agent keeps the process handle (`SEE_MASK_NOCLOSEPROCESS`) to read the exit
code. A declined prompt is `cancelled` and is not retried.

**Consequences.** The `Run` value stays the only write outside the data folder
(ADR-004). Unattended logon is not fully silent when a mount needs elevation;
the settings page marks such mounts.

---

## ADR-018 · Hosting and releases: as the sibling projects

**Status:** Accepted 2026-12-13 (owner, Q11) · **Milestone:** M0 (CI), M5 (releases)

**Decision.** Forgejo as `origin` holds version authority and runs the release
workflow from `main`; GitHub is a public mirror, fast-forwarded by the release
job; CI runs on this machine (so every workspace build in CI is `-j 4`). Each
forge's build updates from its own forge. Releases carry SHA-256 checksums and a
minisign signature (ADR-015); no Authenticode certificate for now, and the
SmartScreen warning is an accepted risk.

**Consequences.** Neither repository exists yet: the owner creates them and
gives the URLs. Until then nobody runs `git init`, adds remotes or writes mirror
scripts, and no URL is guessed.

---

## ADR-019 · Windows 10 22H2 and Windows 11 are both supported in v1

**Status:** Accepted 2026-12-13 (owner, Q10) · **Milestone:** M0–M5

**Decision.** v1 supports Windows 10 22H2 and Windows 11, x64. Nothing in the
design needs a Windows 11-only API; anything that turns out to (found in a
spike) needs a fallback that works on Windows 10, or a new ADR.

**Consequences.** Spikes 5 and 6 (input and notifications) are checked on
Windows 10 too where a machine or VM is available, and recorded as not checked
where it isn't.

---

## ADR-020 · Elevated mounts run unattended through an on-demand task approved once

**Status:** Superseded by ADR-023 (2026-12-15); was Accepted 2026-12-13 (owner, Q2: admin rights without user intervention) · **Milestone:** M1 (spike 1 in M0) · **Supersedes:** ADR-017

**Superseded by ADR-023 (2026-12-15).** Spike 1 found this task to be a silent elevation route: the helper exe sits in a folder any program running as the user can overwrite. The owner chose installed VeraCrypt instead, which mounts unelevated with no prompt. Nothing below is built.

**Context.** If VeraCrypt needs admin rights to mount, the agent (started
unelevated from the HKCU `Run` value) can't mount at logon without a UAC
prompt. The owner wants elevated mounts to run with no user intervention.
Windows grants admin rights only after an administrator approves once; there
is no supported way around that, and Launch Deck will not use a UAC bypass.

**Options.**

| Option | For | Against |
|---|---|---|
| **On-demand Task Scheduler task, highest privileges, running a narrow mount helper** | No prompt after one approval; only the helper is elevated | A second write outside the data folder; re-setup when the portable folder moves |
| Logon task that runs the whole agent elevated | Simple | Shares and drives mapped elevated are invisible to the user's unelevated Explorer; every script runs as admin |
| Windows service | Runs before logon | Needs an installer; against the portable goal (PROPOSAL §4) |
| UAC prompt per mount (ADR-017) | Nothing outside the folder | Not unattended — what the owner rejected |

**Decision.** With *Mount without prompts* on (one UAC prompt to set up),
Launch Deck registers `\LaunchDeck\MountHelper-<hash of exe path>`: current
user, interactive, Run with highest privileges, no trigger, action
`LaunchDeck.exe --mount-helper --data-dir <folder>`. The unelevated agent runs
it on demand through the Task Scheduler API. The helper verifies the agent on
the pipe, accepts one structured mount or dismount request, builds VeraCrypt's
arguments itself, reports the result and exits (DESIGN §5.3). Only used if
spike 1 shows mounting needs admin rights.

**Consequences.**
- The task is the second write outside the data folder (ADR-004 amended),
  removed when the option is turned off or Launch Deck is removed from the PC.
- A moved or copied folder needs the one-time setup again on that PC.
- The helper is a privileged entry point: it is reviewed as one
  (`.claude/rules/security.md`), fuzzed on its request parser, and tested to
  refuse a pipe server that isn't the registered `LaunchDeck.exe`.
- Script macros keep their per-run UAC prompt for "run as admin"; this route
  is for mounts only.
- Task Scheduler COM calls live in `launchdeck-platform-win`.

---

## ADR-021 · CI/CD pipelines and the release asset contract

**Status:** Accepted 2026-12-14 (owner asked for CI/CD on both forges); when
publishing starts is open (ROADMAP Q14) · **Milestone:** M0 (CI), M5 (updater)

**Amended 2026-12-14 (CR-0001):** the executable is `LaunchDeck.exe`, not
`launchdeck.exe`, at the owner's request. Nothing had been released, so no
installed copy depended on the old asset name. The Cargo package stays
`launchdeck`; the zip, manifest and checksum names are unchanged.

**Context.** ADR-018 settled the hosting shape. The owner asked for the
pipelines before M0, so they must work on a repository with no Cargo workspace
yet, and must not publish anything before the owner says when releases start.

**Decision.** The sibling projects' pipelines, adapted ([CI-CD.md](CI-CD.md)):
- Forgejo `ci.yml` (every branch but `main`/`beta`) and `release.yml` (`main`,
  `beta`) on the owner's Windows runner, `-j 4`, no published actions; GitHub
  `ci.yml` (every branch) and `release.yml` (`v*` tags handed over by Forgejo).
- GitHub CI adds a Linux job: clippy and tests for every workspace member
  except `launchdeck-platform-win` and its dependants, derived from
  `cargo metadata`.
- Every workflow skips its Rust steps, with a notice, while there is no
  `Cargo.toml`.
- Publishing is off until the Forgejo repository variable `LD_RELEASES` is
  `on`.
- The smoke test checks that `--self-test` changes neither the HKCU `Run`
  value nor the `\LaunchDeck\` scheduled tasks, besides the folder checks.
- Release assets, by name: `LaunchDeck.exe`,
  `launchdeck-<version>-windows-x64.zip`, `manifest.json`,
  `manifest.json.minisig`, `SHA256SUMS.txt`, `CHANGELOG-<version>.md`
  (DESIGN §16). Both forges sign with one Launch Deck key (`LD_MINISIGN_KEY`),
  never a sibling project's.
- CI tools, not crate dependencies: `rsign2`, `cargo-deny`, `cargo-about`,
  Pester 5.

**Consequences.**
- Renaming an asset breaks every installed copy once the updater exists; it
  needs a new ADR.
- The exe's baked update source isn't checked until the updater exists
  (`-SkipBakedSource`, removed by FEAT-0013).
- GitHub's verdict gates before the merge only because `origin` pushes to
  both forges; without that push URL, GitHub checks branches only after the
  mirror hand-off.
- The Linux job leaves out any crate that depends on `launchdeck-platform-win`,
  even under `cfg(windows)` only, and fails outright if that would drop
  `launchdeck-core`, `-vault`, `-sync` or `-macro`.

---

## ADR-022 · M0's dependencies, and the tray on the raw Windows API

**Status:** Accepted (owner, 2026-12-14) · Implemented M0 (FEAT-0001–0005) · **Milestone:** M0

**Context.** The rules ask for an ADR for every new dependency. M0 added the
first ones, all from DESIGN §2's table, with one departure: DESIGN §2
recommended `tray-icon` + `muda` for the tray. M0 needs the icon's own window
handle (to remove a dead run's icon without a GUID, which Windows ties to the
exe's path), a hidden top-level window for session and power broadcasts, and
balloons (`NIF_INFO`) for spike 6.

**Decision.**

| Crate | Where | Why |
|---|---|---|
| `windows` 0.62 | `launchdeck-platform-win` (Windows targets only) | All Win32 calls: the console, the message box, the mutex, the tray, session events, `RtlGetVersion` |
| `serde` + `toml` | `launchdeck-core` | `config.toml` |
| `thiserror` | library crates | Typed errors |
| `anyhow` | `apps/launchdeck` only | Errors at the top |
| `tracing` + `tracing-subscriber` (`registry`, no default features) | `launchdeck-log`, the app | Category logging; size-based rotation is in `launchdeck-log`, since `tracing-appender` rotates by time only |
| `crossbeam-channel` | `launchdeck-log` | The bounded channel to the log thread (ADR-003) |
| `tempfile` | dev-dependency | Tests write only into folders they created |

The tray is `Shell_NotifyIconW` and a popup menu through the `windows` crate,
not `tray-icon` + `muda`.

**Consequences.** Two fewer crates and no hidden window of a library's
making. The tray code is ~350 lines of `unsafe` Win32 in
`launchdeck-platform-win`, each block with a `// SAFETY:` comment. `cargo deny
check` passes on the set.

---

<!-- spike1-recorded -->
## ADR-023 · Spike 1: mounting needs admin with portable VeraCrypt; use installed VeraCrypt instead of the helper task

**Status:** Accepted (owner, 2026-12-14; confirmed by measurement 2026-12-15, FEAT-0006) · **Milestone:** M0 (spike 1), M1 · **Supersedes:** ADR-020 · **Amends:** ADR-004, ADR-008

**Context.** Spike 1 asks whether the agent, started unelevated, can mount a
VeraCrypt file container, and what VeraCrypt reports for each outcome.

**What was tried.** Measured on 2026-12-14 on Windows 11 build 26300 with the
owner's portable VeraCrypt 1.24-Update7 (copied into a scratch folder). Both
exes declare `asInvoker`. The containers were two new 10 MB AES/SHA-512 FAT
files with a `test-password-…` fixture, and the letters were only T: and U:.
No volume was mounted and the driver wasn't loaded (service `veracrypt` not
installed) before the first run. Every call used `/q /s`.

| Case | Unelevated `VeraCrypt-x64.exe` | Elevated (from the helper task) |
|---|---|---|
| Driver state before | Not loaded: a UAC prompt; loaded: **still a UAC prompt on every call** | No prompt; loads the driver itself |
| Mount, success | exit 0 after ~4.5 s, **before** the volume appeared (it appeared seconds later, from the elevated copy) | exit 0 in 4.6 s, letter present |
| Wrong password | exit 0, nothing mounted, no message | exit 1 in 9 s (the key derivation runs) |
| Letter taken | exit 0, nothing mounted | exit 1 in 0.1 s |
| Already mounted (same file, another letter) | exit 0, nothing new | **exit 0** in 0.1 s; the volume stays at its first letter, the new one is absent |
| Missing container file | not tried | exit 1 in 0.1 s |
| Dismount `/d <letter>` | not tried | exit 0 in 0.2 s |
| Creating a container (`VeraCrypt Format /create … /silent`) | a UAC prompt per container, exit 0 | not tried |

- After the last volume was dismounted and VeraCrypt had exited, portable
  VeraCrypt unloaded its driver and removed the service again.
- A drive mounted by the elevated copy was visible to the unelevated shell
  (`Test-Path T:\`); Explorer itself wasn't looked at.
- **The helper task.** A highest-privileges task (one UAC prompt to register)
  started from the unelevated shell in ~0.3 s with `Start-ScheduledTask`, and
  ran elevated each time (round trip 2.5 s; 6.9 s for a cold mount).
  - The owner saw "some" UAC prompts while those nine runs went by but
    couldn't tell which run they belonged to. One may have been the
    re-shown registration prompt, so "no prompt after setup" is **not
    measured cleanly**.
  - The task was removed afterwards.

**Findings.**
1. **Portable VeraCrypt needs admin for every mount and dismount**, even with
   its driver loaded.
2. **An unelevated call's exit code means nothing**: it is 0 for success and
   for every failure. Only an elevated (or installed, non-prompting) call
   reports failure, with exit 1 and no reason; the case comes from timing and
   state. So **Launch Deck decides the outcome itself**:
   - is the letter present afterwards?
   - is this container already mounted, and at which letter? (VeraCrypt
     answers "already mounted" with 0)
   - was the letter free beforehand?
   - a wrong password is the only remaining failure, slow because of the KDF.
3. **The helper task is a silent elevation route** (security finding, raised
   with the owner on 2026-12-14). It runs an exe from the portable folder,
   which any program running as the user can overwrite, so malware could
   replace `LaunchDeck.exe` and get admin with no prompt the next time the
   task runs. ADR-020's checks of the pipe client don't help when the helper
   itself is the replaced file.

**Decision (owner, 2026-12-14).** Drop the helper task. Mounts use
**installed** VeraCrypt, the current release (1.26.31 when written), whose
installer sets the driver up as a service once (one UAC prompt, at install).
Portable VeraCrypt still works, but prompts on every mount, as above.

**Confirmed 2026-12-15 with installed VeraCrypt 1.26.31** (the owner ran the
signed installer, SHA-256 checked against the release; the driver is the
`veracrypt` kernel service, `SYSTEM_START`). Every call ran unelevated with
`/q /s`, while a watcher counted `consent.exe` starts: **0 UAC prompts**.

| Case | Installed 1.26.31, unelevated |
|---|---|
| Mount, success | exit 0 in 1.8 s, letter present on return |
| Already mounted (same file, another letter) | exit 0 in 0.2 s, nothing new mounted |
| Letter taken | exit 1 in 0.1 s |
| Missing container file | exit 1 in 0.1 s |
| Wrong password | exit 1 in 10.6 s |
| Dismount `/d <letter>` | exit 0 in 1.6 s, letter gone |
| `/tc` (TrueCrypt mode) | **a modal "Error while parsing command line" dialog despite `/q /s`**; the process waits until someone clicks OK |
| Portable 1.24-Update7 while 1.26.31 is installed (COEXIST check, the throwaway container) | **fails**: two modal dialogs, "An incompatible version of the VeraCrypt driver is currently running" and "Unable to connect to the VeraCrypt device driver"; exit 1 after ~50 s (the time until the owner closed them); no UAC prompt |

A 1.24-format container (AES, SHA-512) mounted under 1.26.31 unchanged. Not
checked: a cold start after a reboot (the driver starts at boot, so it should
be the same).

**Consequences.**
- Launch Deck never passes `/tc` to a VeraCrypt without TrueCrypt mode: it
  would hang the run on a dialog. The version check (ADR-008 amendment) comes
  before the call, not after.
- **Installed VeraCrypt blocks every other version.** With 1.26.31 installed, the owner's portable 1.24 (their daily `.bat` mounts, some with `/tc`) no longer mounts at all. So "TrueCrypt through a portable older VeraCrypt" (ADR-008 amendment, Q3) can't coexist with installed 1.26. That is open question 15, for the owner.
- A portable VeraCrypt still works when no other version is installed, with a UAC prompt for every mount and
  dismount and a meaningless exit code. The Mounts page says so and suggests
  installing VeraCrypt for unattended mounts. Launch Deck then judges the
  outcome only by the volume appearing.

**Question 15 answered (owner, 2026-12-15): install VeraCrypt 1.25.9.** It is
the last version with TrueCrypt mode. The owner uninstalled 1.26.31 and
installed 1.25.9 (signed by IDRIX; the PGP signature checked against key
`5069A233D55A0EEB174A5FC3821ACD02680D16DE`).

1.25.9 (installed 2026-12-15), unelevated, with the same watcher: **0 UAC
prompts**.

| Case | Installed 1.25.9 |
|---|---|
| Mount, success | exit 0 in 1.8 s |
| Already mounted at another letter | exit 0 in 0.3 s, nothing new mounted |
| Letter taken / missing file | exit 1 in 0.2 s |
| Wrong password | exit 1 in 12.6 s |
| Dismount | exit 0 in 0.3 s |
| `/tc` on a VeraCrypt-format container | exit 1 in 0.2 s, no dialog (the switch is accepted) |

- **Reading the version.** The version string of 1.25.9 is just `1.25` (and of
  1.24-Update7, `1.24-Update7`), so Launch Deck reads the numeric
  `VS_FIXEDFILEINFO` fields instead: `1.25.9.0` and `1.24.23.0`. TrueCrypt
  mode is present below 1.26.
- **Not checked:** mounting a real TrueCrypt-format volume with `/tc`. No
  throwaway TrueCrypt volume exists here, and the owner's real ones are not
  touched by tests.
- **The owner's own `.bat` files** must now call the installed
  `C:\Program Files\VeraCrypt\VeraCrypt.exe`. Their portable 1.24 copies
  stop with the incompatible-driver error while 1.25.9 is installed.
- ADR-020 is superseded, and no Task Scheduler task is written. The only write
  outside the data folder is the HKCU `Run` value again (ADR-004 as amended
  by ADR-020 loses its second item).
- **TrueCrypt (ADR-008, Q3).** VeraCrypt 1.26 removed TrueCrypt mode, so `/tc`
  volumes don't mount with the installed version the owner chose. The old
  TrueCrypt volumes need converting to VeraCrypt format (with 1.25.9 or
  earlier, which can open them) before they can be used; a job whose volume
  is TrueCrypt-format reports that instead of a generic failure. Not checked
  on this PC: no TrueCrypt test volume, and no 1.25.9 here.
- DESIGN §5.3's mount steps add the outcome checks in finding 2.

---

## ADR-024 · Spike 2: the `/p` password is readable for the whole VeraCrypt run; a keyfile served over a named pipe avoids it

**Status:** Accepted (owner, 2026-12-15: option 2) · **Milestone:** M0 (spike 2), M1 · **Amends:** ADR-008

**Context.** DESIGN §5.3 passes a container's password to `VeraCrypt.exe` with
`/p`, the one documented exception to "no secret on a command line". Spike 2
measures how exposed that is, and tries the alternatives.

**What was measured** (2026-12-15, Windows 11 build 26300, installed VeraCrypt
1.25.9, the throwaway containers of spike 1, test passwords only).

A second, unelevated process of the same user polled every `VeraCrypt.exe`
command line (`NtQueryInformationProcess`, `ProcessCommandLineInformation`,
opened with only `PROCESS_QUERY_LIMITED_INFORMATION`) every 4.4 ms. It
reported only whether the test password was present, never the text.

| Run | Process lifetime | Password readable |
|---|---|---|
| Mount, success | 1.55 s | from the first poll to the last: **1.53 s** |
| Mount, wrong password | 12.76 s | **12.75 s** |
| Dismount (`/d`, no `/p`) | 0.26 s | n/a |

- **The password is readable for the whole life of the process**, by any
  program running as the user, with the least access right there is. A failed
  mount (wrong password) exposes it longest, because of the key derivation.
- **Persistence.** On this PC nothing records command lines: process-creation
  auditing with command lines
  (`ProcessCreationIncludeCmdLine_Enabled`) isn't set, and there is no Sysmon.
  On a PC where either is on, or with an EDR agent, the password is written
  to a log that outlives the mount. Launch Deck can't detect or prevent that.

**Alternatives tried.**

| Route | Result |
|---|---|
| Keyfile-only container (empty password plus a keyfile), mounted with `/k <file> /tryemptypass y /q /s` and no `/p` | exit 0 in 1.35 s, unattended, no secret on the command line. The keyfile must be a readable file on disk. |
| **The same, with the keyfile path a named pipe** (`/k \\.\pipe\<name>`) | **exit 0 in 1.60 s.** VeraCrypt opened the pipe once and read the 64-byte key, and the pipe server saw that the client PID was the `VeraCrypt.exe` it had just started. The key touched neither the disk nor a command line. |

Not tried: whether 1.26 also reads a pipe keyfile (it isn't installed);
keyfiles on a TrueCrypt-mode volume; mounting through the VeraCrypt driver's
own interface (`DeviceIoControl`), which avoids `VeraCrypt.exe` altogether
but ties Launch Deck to the driver's structure layout per version.

**Options for the owner.**

1. **Keep `/p`** (the current design). The exposure above is documented, the
   process is waited on, and the logged command line is redacted. Works with
   every existing volume.
2. **Pipe keyfile where the volume allows it, `/p` otherwise.** A volume the
   user switches to "empty password + keyfile" (VeraCrypt → Volume → Change
   password, once per volume) gets its keyfile stored in the vault. Launch
   Deck serves it over a one-time pipe with a random name, created
   first-instance-only with a current-user-only DACL, and answers only the
   `VeraCrypt.exe` it started (client PID check). Volumes that keep a
   password still use `/p`.
3. **Keyfile volumes only.** As 2, without the `/p` fallback. Every existing
   volume must be switched first.

**Recommendation:** option 2. It removes the exposure wherever the user opts
in, and changes nothing for the volumes they don't touch.

**Decision (owner, 2026-12-15): option 2, a pipe keyfile with a `/p` fallback.**
- A container vault entry holds either a password or keyfile bytes (or
  both). Keyfile bytes are a `secrecy` type like the password.
- A volume whose entry has keyfile bytes and no password is mounted with
  `/k \\.\pipe\LaunchDeck-<random> /tryemptypass y` and no `/p`. The pipe:
  - is created per mount, with a random name and `FILE_FLAG_FIRST_PIPE_INSTANCE`
  - has a DACL for the current user only
  - serves the bytes once, and only to a client whose PID is the
    `VeraCrypt.exe` Launch Deck just started; any other client is
    disconnected and logged as a warning
  - is closed when VeraCrypt exits.
- A volume with a password still uses `/p`, redacted in every log, waited on
  and never kept alive. The Mounts page marks such a volume ("password on
  VeraCrypt's command line") and explains how to switch it to a keyfile
  (VeraCrypt → Volume → Change password, once per volume).
- All of this lives in `launchdeck-platform-win` (the pipe) and the mount job
  (choosing the route); the vault only stores the bytes.

---

**As built (FEAT-0026, 2026-12-18).** The pipe is `launchdeck_platform_win::keypipe`:
a random 128-bit name, `PIPE_ACCESS_OUTBOUND` with
`FILE_FLAG_FIRST_PIPE_INSTANCE`, one instance, remote clients rejected, a DACL
of the current user only. A short-lived thread, `keyfile-pipe`, serves it: it
exists only while that VeraCrypt runs, writes the key once to the process id
the child helper reported before the child ran, disconnects any other client
and counts it, and ends. VeraCrypt 1.25.9 mounted from it in the tests and in
the running agent. A portable VeraCrypt restarts itself elevated under another
process id, so a keyfile kept in the vault is refused there. `/p` goes through
`ChildSpec::secret_args`, a `SecretString` the helper appends to the command
line, logged only as `/p ***`. **Not protected on the way:** `std::process::Command`
keeps a plain copy of the argument and builds the command line as a second,
and neither is wiped when freed (ROADMAP question 49, open). A container's
PIM comes from the vault too and is on the command line as `/pim <n>`, under
the same exception as `/p`; it is logged as `/pim ***`.

## ADR-025 · Spike 3: a NULL-credential connection picks up the saved credential

**Status:** Accepted (owner, 2026-12-15; FEAT-0008); confirms ADR-006 without changing it · **Milestone:** M0 (spike 3), M1 · **Amends:** ADR-006

**Context.** ADR-006 has Windows apply the credential the user saved in
Credential Manager, by calling `WNetAddConnection2W` with `NULL` user and
password. Spike 3 checks that against a real share.

**What was measured** (2026-12-15, Windows 11 build 26300). The share was
the owner's, on another PC on the LAN, with a saved `Domain Password`
credential for its IP address. There was no connection to that server
before, and everything was cleaned up afterwards. Calls were made
unelevated, always with `CONNECT_TEMPORARY` and never a persistent mapping.

| Case | Result |
|---|---|
| `CredReadW` on the saved domain credential | succeeds, but **0 password bytes** are returned: Windows never hands the password to an app |
| `WNetAddConnection2W`, `NULL` user and password, share root | **0 (success) in 0.04 s**; listed by `net use`; a subfolder is reachable through it |
| The same, on a subfolder path (`\\server\share\folder`) | 0 (success) in 0.02 s |
| The same call again while connected | 0, no error |
| Other credentials to the same server while connected (a made-up user) | **1219** `ERROR_SESSION_CREDENTIAL_CONFLICT`, after 21 s |
| Wrong credential (a made-up user, a test password) | 1326 `ERROR_LOGON_FAILURE`, after 24 s |
| Unreachable server (`192.0.2.1`, a documentation-only address) | 67 `ERROR_BAD_NET_NAME`, **after 42 s** |
| `WNetCancelConnection2W` | 0; `net use` empty again |
| A test folder: create, write, read back, delete | all fine; the folder is gone |

**Two traps found.**
- **An empty string is not NULL.** Passing `""` as user and password (which
  is what PowerShell sends for `$null`) is an explicit empty credential:
  `ERROR_ACCESS_DENIED` (5) on a share the saved credential opens. In Rust,
  pass a null `PCWSTR`, never an empty wide string.
- **Giving the user name with a NULL password doesn't use the saved
  password.** Windows tries the session's default password for that user
  and gets 1326. That counts as a failed logon for the real account on the
  server, so Launch Deck never sends a user name of its own.

**Not checked:**
- **"No credential saved."** It would make a failed logon with the owner's
  account on their PC.
- **The generic-credential fallback** (`CredReadW` plus explicit
  credentials). Not needed, since the domain credential path works; it
  stays unbuilt unless a NAS turns up that needs it.

**Consequences.**
- ADR-006 stands as written; the generic-credential fallback is not built.
- The reachability check before a connect (DESIGN §5.2: TCP 445 with a
  timeout) is required, not optional. An unreachable server otherwise holds
  a runner for 42 s.
- The run record maps the codes to messages:
  - 1219: "already connected to this server with another account;
    disconnect it first"
  - 1326 / 5: "the saved credential was rejected"
  - 67 / 53: "server not reachable"

---

## ADR-026 · Spike 4: SMB change notifications are complete while connected, and die silently after a network drop

**Status:** Accepted (owner, 2026-12-15; FEAT-0009) · **Milestone:** M0 (spike 4), M2

**Context.** DESIGN §8.6 watches a real-time job's source with `notify`. On a
UNC path it adds a periodic verification scan until spike 4 shows whether
the watcher is reliable on SMB.

**What was measured.** The setup, on 2026-12-15:
- `notify` 8.2.2 (`ReadDirectoryChangesWatcher`, recursive), on Windows 11
  build 26300.
- The owner's share, on another PC on the LAN.
- A workload that creates, modifies, renames and deletes 1,000 files, with
  10 s between phases.
- The watcher counted events per kind and per distinct file name.

| Run | create | modify | rename (from / to) | delete | errors |
|---|---|---|---|---|---|
| Local folder (baseline) | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 0 |
| Share, changes made from this PC through SMB | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 0 |
| Share, changes made **on the other PC itself** | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 1,000 / 1,000 | 0 |

- The watcher of the third run had been idle on the share for about 2 hours
  before the workload, and still received everything.
- No buffer overflow or rescan flag in any run. These bursts took 0.3–9 s
  per phase.

**Network drop.** The other PC's network was switched off for about 30 s
while a watcher ran here.

| | Files changed | Events received | Error or rescan reported |
|---|---|---|---|
| Drop 1: changes made on the other PC while offline | 50 | **0** | none |
| Drop 1: changes made on the other PC ~20 s after reconnecting | 50 | **0** | none |
| Drop 2: a probe written from this PC every 10 s for 2 min after reconnecting (the writes succeeded) | 12 | **0** | none |

**After a network drop, the watcher stops delivering for good and says
nothing.** `notify` reports no error, no rescan, and the channel stays open.
A real-time job whose source is a share would silently stop syncing until the
agent restarts.

**Decision.**
1. **Keep the periodic verification scan** for every real-time job whose
   watched side is a UNC path: metadata only, default every 5 minutes, as in
   DESIGN §8.6. It is the only check that catches a dead watcher. The label
   stays "real time (verified every 5 min)".
2. **Re-create the watcher** on every verification scan, on every network
   change event (`NotifyAddrChange` / network-list events, §5.5), and after
   resume. Then a dead watcher misses at most one interval.
3. **Count a verification scan that finds changes the watcher didn't report**
   as a watcher fault. Log it in `sync`, show "watcher missed changes; it was
   restarted" on the job's status line, and keep it in the run history, so a
   flaky share is visible instead of silently slow.
4. Local folders keep the plain watcher (no verification scan); overflow
   still means one full pass.

Not checked: a drop on this PC's own network (it would cut this session);
the other PC sleeping and waking; a share on a NAS rather than a Windows PC;
bursts big enough to overflow the 64 KB SMB notification buffer.

---

## ADR-027 · Spike 5: per-monitor-aware recording and playback are exact; UIPI drops everything silently

**Status:** Accepted (owner, 2026-12-15; FEAT-0010) · **Milestone:** M0 (spike 5), M4 · **Amends:** ADR-014

**Context.** ADR-014 and DESIGN §5.4 record clicks with a `WH_MOUSE_LL`
hook and replay them with `SendInput` (`MOUSEEVENTF_ABSOLUTE |
MOUSEEVENTF_VIRTUALDESK`). Spike 5 checks the coordinates across scaling and
what happens over an elevated window.

**Setup** (2026-12-15, Windows 11 build 26300). A probe outside the
workspace (`windows` 0.62):
- The hook runs on its own named thread with its own message loop.
- The probe's target window logs every click it receives in screen
  coordinates.
- Replay normalises points over the virtual desktop with rounding:
  `(x - left) * 65535 / (width - 1)`.
- One monitor. The owner switched monitors partway through: 3840 × 2160,
  then 1920 × 1080.

| Case | Result |
|---|---|
| Recording at 100 % and at 150 %: hook position vs the position the window received | **identical for every click** (5 of 5 at each scale) |
| Replay as a per-monitor-aware v2 process, 1920 × 1080 at 100 % | 5 of 5 exact (hook, window and cursor) |
| The same at 150 % | 5 of 5 exact |
| Replay as a **DPI-unaware** process at 150 % | **0 of 5**. The hook gets physical pixels while the cursor and windows use scaled pixels (1280 × 720), so points land 1.5× off and are clamped |
| Replayed clicks seen by the hook | always flagged `LLMHF_INJECTED`, so a recorder can ignore its own playback |
| The monitor changed between recording and playback | points recorded on the old layout landed off-target or off-screen. The layout check before playback (§9.2) is needed, and it must compare resolution and DPI as well as the monitor count |
| Reading the integrity level of the window under a point (`OpenProcess` with limited query, then `OpenProcessToken` and `TokenIntegrityLevel`), from an unelevated process | works, even for an elevated Task Manager: high (`0x3000`) |
| Control: an injected click on an unelevated window's title bar | delivered; that window came to the front |
| **An elevated window in the foreground** (Task Manager) | **every injected event is dropped**, even a move to a point over an unelevated window. `SendInput` still returns full success, the cursor doesn't move, and the hook sees nothing |

**Not checked:** a second monitor left of the primary (negative
coordinates); only one display was connected at a time.

**Decision.**
1. **The agent is per-monitor-aware v2** from its first line, through the
   exe's manifest or `SetProcessDpiAwarenessContext` before any window
   exists. All recorded coordinates are physical pixels of the virtual
   desktop.
2. **Playback verifies itself.** After each injected move, `GetCursorPos`
   must equal the target point. If it doesn't, the step fails with "input
   was blocked". The usual cause is an elevated window in front, or the
   user moving the mouse, and both stop playback. `SendInput`'s return value
   is never trusted on its own.
3. **The editor and the player check integrity.** The window under each
   recorded point, and the foreground window before playback starts, are
   checked for a higher integrity level. Either one gets the UIPI warning
   (§5.4).
4. **The recorder ignores events flagged `LLMHF_INJECTED`.**
5. **The layout check covers each monitor's rectangle and DPI**, not just
   the count.
6. **Tooling that sends real input** (spikes, tests, the Pick and Test
   buttons) clicks only after confirming that the window under the point is
   the intended one.

---

## ADR-028 · Spike 6: tray balloons show as toasts on Windows 11; only a click on the toast reaches the app

**Status:** Accepted (owner, 2026-12-15; FEAT-0011); confirms ADR-013 · **Milestone:** M0 (spike 6), M1 · **Amends:** ADR-013

**Context.** ADR-013 sends notifications as tray balloons (`NIF_INFO`), with
no AppUserModelID registered by Launch Deck. Spike 6 checks how that looks
and behaves.

**Setup** (2026-12-15, Windows 11 build 26300). A probe outside the
workspace:
- an icon (`NOTIFYICON_VERSION_4`) owned by a hidden top-level tool window,
  as in the real tray
- one balloon with the app icon as its large icon (`NIIF_USER |
  NIIF_LARGE_ICON`)
- every callback logged
- the owner watched and clicked

| Run | Callbacks | What the owner saw |
|---|---|---|
| First balloon ever from this exe (message-only window) | shown, then closed **0.1 s** later | nothing; not in the notification centre |
| Top-level tool window | shown; timed out after **6.5 s** | a toast with the app icon; listed in the notification centre |
| Clicked the toast while it was up | `NIN_BALLOONUSERCLICK` 1.8 s after showing | the click reached the app |
| Clicked the entry in the notification centre, after the toast had gone | **nothing** reached the app, though it was still running | the entry closed |
| Do not disturb on | shown, then closed **0.1 s** later | nothing; not in the notification centre |
| Message-only window, Do not disturb off | shown; clicked after 3.8 s | a toast; the click reached the app |
| The exe copied to another folder, first balloon | shown; not dropped | a toast |

- **Windows writes a key, not Launch Deck.** On an exe's first balloon,
  Windows creates `HKCU\...\Notifications\Settings\NotifyIconGeneratedAumid_<hash>`,
  holding only a timestamp. The hash follows the exe's path, so a moved
  portable copy gets a new key. This machine already had 26 such keys from
  other tray apps. Launch Deck writes nothing itself, so ADR-004 stands.
- **The first run's instant close happened once** and wasn't reproduced:
  the moved exe's first balloon showed normally, and so did a later
  message-only one. Its cause isn't isolated. It looks the same as the Do
  not disturb case.

**Not checked:** Windows 10 22H2 (no machine or VM here; ADR-019 supports
it), Focus sessions, and the "automatic do not disturb" rules (full screen,
games, duplicated display).

**Decision.**
1. Keep tray balloons, with no AUMID and no registry write of Launch
   Deck's own.
2. Register `NOTIFYICON_VERSION_4`. A click on the toast
   (`NIN_BALLOONUSERCLICK`) opens the page the notification is about.
3. **A click in the notification centre never reaches the app.** So
   nothing may exist only in a notification:
   - the tray icon keeps its "error since you last looked" state until the
     user opens Settings
   - the digest stays on the History page
4. **`NIN_BALLOONTIMEOUT` within 0.5 s of `NIN_BALLOONSHOW` counts as
   suppressed** (Do not disturb or similar). That is logged in `app`, and
   the balloon is not repeated; the tray state carries the news instead.

---

## ADR-029 · M1's dependencies, and cron without chrono

**Status:** Accepted (owner, 2026-12-15; FEAT-0017) · **Milestone:** M1

**Context.** The rules ask for an ADR for every new dependency, and ADR-022
covered M0's. M1 brings in the vault, run history and the scheduler, which
need the crates DESIGN §2 already names, with one exception. §2 named
`croner` for cron expressions, but `croner` 5 depends on `chrono`, and RustSec
marks `chrono` unmaintained (RUSTSEC-2026-0543, all versions, no safe
upgrade). That makes `cargo deny check` fail.

**Decision.** Add these crates, each at its current major version, in the
crates that need them:

| Crate | Version | Licence | Where | Why |
|---|---|---|---|---|
| `argon2` | 0.6 | MIT OR Apache-2.0 | `launchdeck-vault` | Argon2id key derivation (ADR-005) |
| `chacha20poly1305` | 0.11 | Apache-2.0 OR MIT | `launchdeck-vault` | XChaCha20-Poly1305 for the vault body (ADR-005) |
| `getrandom` | 0.4 | MIT OR Apache-2.0 | `launchdeck-vault`, `launchdeck-platform-win` | Salts, nonces, the recovery key and the keyfile pipe's random name; already in the lock file through other crates |
| `zeroize` (with `zeroize_derive`) | 1.9 | Apache-2.0 OR MIT | `launchdeck-vault`, `launchdeck-platform-win` | Key material in `Zeroizing` buffers, wiped on lock |
| `secrecy` | 0.10 | Apache-2.0 OR MIT | `launchdeck-vault`, and crates that carry a secret | Secret types with no printable form |
| `rusqlite` (`bundled`) | 0.44 | MIT (SQLite itself is public domain) | `launchdeck-core` | Run history in `state\launchdeck.db` (ADR-007), and later the sync state |
| `jiff` | 1.1 | Unlicense OR MIT | `launchdeck-core` | Time zones, DST and calendar arithmetic for schedules; it reads Windows' own time zone |

**Cron is parsed in `launchdeck-core`**, by a small parser of standard
five-field expressions (lists, ranges, steps, month and day names) on top of
`jiff`. `croner` is dropped from DESIGN §2.

**Alternatives considered:**
- `croner`, the original choice: pulls in `chrono` (see Context).
- `cron` and `saffron`: also built on `chrono`.
- `jiff-cron` 0.3: passes `cargo deny`, but it's built on `jiff` 0.2, so it
  would bring a second copy of `jiff` beside 1.x.

**Measured on 2026-12-15**, in a scratch project with the workspace's
`deny.toml`, static CRT and release profile, calling each crate once:
- `cargo deny check` passes (advisories, bans, licences, sources) once
  `croner` is removed; with it, the advisory check fails.
- Every licence is on `deny.toml`'s allow list.
- The release exe is 2.6 MB with all of them linked, SQLite included,
  against the 12 MB budget (DESIGN §15). It imports no `VCRUNTIME140`.
- `jiff` found the machine's time zone from Windows.
- The highest `rust-version` among them is 1.89 (`rusqlite`); the toolchain
  is stable 1.100.

**Consequences.**
- RustCrypto crates stay at pinned major versions; swapping one needs an ADR
  (rules/security.md).
- The cron parser is our own code to test: DST gaps and overlaps, month
  ends, and every field form.
- Each crate is added in the item that first needs it, and `cargo deny check`
  runs in the gate every time.

---

## ADR-030 · Vault format 1 and its KDF parameters

**Status:** Accepted (owner, 2026-12-16; FEAT-0019) · **Milestone:** M1

**Context.** ADR-005 chose Argon2id and XChaCha20-Poly1305 with a wrapped vault
key, and left the parameters to be tuned in M1. The rules ask for an ADR for
every crypto parameter and format. `docs/specs/vault.md` holds the full
layout.

**Decision.**
- **The format.** Format 1 is a fixed 208-byte header followed by the body,
  as `docs/specs/vault.md` §4.2 lays it out.
  - The header has two wrap slots: one for the password, and one for an
    optional recovery key, which is a random 32-byte KEK, shown once and
    never stored.
  - The password wrap authenticates the KDF id, the KDF parameters and the
    salt, but not the flags byte, so adding a recovery key never needs the
    password KEK again.
  - The body authenticates the whole header.
- **The KDF for new vaults.** Argon2id with 256 MiB, 4 passes and 1 lane.
  - On the owner's PC (i7-1360P) that took 0.49 s, inside DESIGN §6.1's
    0.5–1 s target. ADR-005's starting point (64 MiB, 3 passes) took 0.10 s.
  - Unlock briefly peaks at about 270 MB, which is freed straight after. It's
    not idle memory (DESIGN §15).
  - The crate's `zeroize` feature wipes the working memory.
- **Bounds at open,** before the KDF runs: memory 19 MiB to 1 GiB, passes 1
  to 10, lanes 1 to 4. Tests and `--self-test` use the minimum through the
  same checked constructor.
- **The body is TOML.** The parser's own string copies aren't zeroized; that
  residue is accepted. There's no length padding, so the body's size hints at
  the number of entries. Keyfile bytes are stored as base64, up to 1 MiB.
- **Nonces.** Each nonce is 24 random bytes. A fresh one is used for every
  seal, and a wrap that isn't re-sealed is copied byte for byte.

**Alternatives considered.**
- 64 MiB with 3 passes: 0.1 s, which is weaker than the time budget allows.
- A binary body with no copies: it closes the residue, but it's a second
  format to maintain.
- Padding the body to a fixed size: it hides the entry count, which is
  little gain for a local file.

**Consequences.**
- A change to the layout, a seal's associated data or the body's required
  fields means format 2.
- A slower PC takes longer to unlock: about 1–2 s on a machine a third as
  fast. A password change re-writes a vault with the parameters current at
  that time.
- The committed fixture vault pins format 1 in the tests.

---

## ADR-031 · The vault worker thread

**Status:** Accepted (owner, 2026-12-16; FEAT-0020) · **Milestone:** M1

**Context.** Unlocking runs Argon2id (about 0.5 s and 256 MiB), DPAPI and a
save, none of which may run on the UI thread. `docs/specs/vault.md` §6 says
unlock runs on a runner thread, but the runner pool doesn't exist until
FEAT-0024. The rules ask for an ADR for every thread change.

**Decision.** Each vault operation started from the vault window or at start
(unlock with the password, unlock on this PC, create) runs on its own
short-lived named thread, `vault-worker`. One runs at a time. It sends its
result over a bounded crossbeam channel and wakes the UI thread with a private
message to the tray's window; it never touches a window itself. A panic in it
is caught and reported as a failure. Every lock request moves a counter, and a
result that started before the latest lock is dropped, so an unlock can't land
behind a Windows lock or sleep. When the runner pool exists, the work may move
there; the channel and the wake-up stay the same.

**Consequences.** One more thread exists for about half a second per unlock,
and none at idle. DESIGN §3's thread table lists it.

## ADR-032 · A dark theme from documented Win32 calls only

**Status:** Accepted (owner, 2026-12-16; FEAT-0034, ROADMAP Q25) · **Milestone:** M1

**Context.** The owner wants Dark, Light and System themes for the vault
windows and the tray menu, dark by default (Q25). Plain Win32 has no supported
dark mode for controls or popup menus. Many apps call unexported `uxtheme`
functions by ordinal (`SetPreferredAppMode` and friends) to get native dark
menus; a Windows update can change what those ordinals do. The exe has no
Common Controls v6 manifest, so its controls are the classic ones, which
honour `WM_CTLCOLOR*` fully.

**Decision.** Only documented calls. The title bar uses
`DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`. The window, labels,
fields and checkbox text are coloured through `WM_ERASEBKGND` and
`WM_CTLCOLOR*` (the window has `WS_CLIPCHILDREN`); buttons become
`BS_OWNERDRAW` while dark, switched with `BM_SETSTYLE`; the tray menu's items
are `MFT_OWNERDRAW`, drawn on `WM_MEASUREITEM`/`WM_DRAWITEM`, with the menu's
background brush set by `SetMenuInfo`. Each menu item is inserted with
`InsertMenuItemW` and keeps its text (`MIIM_STRING`) while owner-drawn, so a
screen reader still reads its name. Light is Windows' own look, untouched.
`system` reads `AppsUseLightTheme` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` (a read,
never a write; missing means light) at start and on `WM_SETTINGCHANGE`. High
Contrast always means Windows' own colours. The five dark brushes are made
once and live for the process.

**Consequences.** More drawing code than the ordinal route, and the menu's
frame and shadow stay Windows' own. A Windows update can't break it. The
`windows` crate gains the `Win32_Graphics_Dwm`, `Win32_UI_Accessibility`
(High Contrast) and `Win32_UI_Controls` (owner-draw structs) features. The
menu is measured at the tray window's DPI, so on a second monitor with
another scale it may be sized for the first.

---

## ADR-033 · The history thread

**Status:** Accepted (owner, 2026-12-18; question 44, FEAT-0025) · **Milestone:** M1

**Context.** Every attempt of every run is a row in `state\launchdeck.db`
(ADR-007, `docs/specs/history.md`). Writing it on the scheduler thread would
make a schedule wait for the disk, and the data folder may be on a USB stick.
The rules ask for an ADR for every thread change.

**Decision.** One named thread, `history`, owns the database connection for
the agent's whole life. Records reach it over a bounded crossbeam channel
(1,024); it writes everything that is waiting in one transaction and then
blocks on the channel again, so it never wakes with nothing to record. A full
channel makes the sender wait; a record is never dropped. Retention runs on
the same thread, with a record, at most once in 24 hours. A panic on it ends
the agent, like any thread.

**Consequences.** One more thread, asleep unless a run starts or ends. DESIGN
§3's thread table lists it. When the sync state
tables arrive (M2), whether they share this connection is decided then.

---

## ADR-034 · A detached script is the one child outside a Job Object

**Status:** Accepted (owner, 2026-12-18; ROADMAP question 26) · **Milestone:** M1 · **Item:** FEAT-0028

**Context.** Every child runs in a Job Object that is ended when the script
exits, so a program a script leaves running (`start notepad`, a launcher
batch file) is stopped with it (FEAT-0022). Starting an app and leaving it
open is an obvious use of a script macro.

**Decision.** A `macro.script` job may say `detach = true`. Its program is
started by `launchdeck_platform_win::child::start_detached`: through the
same helper module and the same one-at-a-time lock, but assigned to no Job
Object, with no pipes, no timeout and nobody waiting. The run is `success`
once Windows has started it. Everything else still runs in a job that dies
with the agent.

**Consequences.**
- A detached program outlives the run, Exit and a crash of the agent. That
  is the point, and it is the only child that does.
- Its output and exit code are never seen, so `timeout`, `success_codes`,
  `final_codes` and `run_as_admin` are refused beside `detach`.
- The rule "every child runs in a Job Object with kill-on-close" now reads
  "every child Launch Deck waits for".
- If the agent itself is ever placed in a Job Object (the supervisor,
  FEAT-0030), a detached child would be in that one; to settle there.

**Rejected.** Keeping each run's job open until the agent exits: left-over
programs would still die with the agent, and their output pipes would have
to be abandoned.

---

## ADR-035 · The startup journal: format 1, written by the history thread

**Status:** Accepted (owner, 2026-12-19; ROADMAP questions 56 and 57) · **Milestone:** M1 · **Item:** FEAT-0029

**Context.** DESIGN §7 and §12.3 ask for `state\startup-journal.toml`, so a
restarted agent goes on with the startup jobs that weren't done. Two things
were open: how a restart after a crash is told from a new logon, after which
nothing an earlier sequence did still holds, and which thread writes the
file, since the scheduler thread must not do file I/O.

**Decision.**
- The file is TOML, `format = 1`: the Windows logon it belongs to
  (`session`: the logon id and logon time of the agent's token), `closed`,
  and one `[[job]]` with `id` and `state` per startup job
  (docs/specs/startup.md §5). It is written whole: temporary file, flush,
  rename.
- A start goes on from a journal only when it is open and from the same
  logon. Exit and the end of the Windows session close it.
- The `history` thread writes it, from `Record::Startup` records, beside
  the run rows it already writes. No new thread.

**Consequences.**
- A journal record waits behind a batch of history rows; a crash in between
  loses at most the last step, and that job runs again, which a mount job
  is built for.
- The journal is not in the state database, so it stays readable when the
  database is damaged and set aside.
- A format change needs a new `format` number; an unknown one is treated as
  a damaged journal and every startup job runs.

**Rejected.** A table in the state database: one more thing lost when the
database is set aside, and DESIGN names a file a user can read. Writing from
the scheduler thread: a flush on a slow USB stick would delay every timer.

---

## ADR-036 · The supervisor process and its heartbeat pipe

**Status:** Accepted (owner, 2026-12-19; ROADMAP questions 60–63) · **Milestone:** M1 · **Item:** FEAT-0030

**Context.** ADR-002 and ADR-011 make `LaunchDeck.exe` with no flags a
supervisor that hears a heartbeat "over the IPC pipe" every 5 s. That pipe
(for the settings app and `--run`) isn't built yet, and it will carry
requests the supervisor has no business with.

**Decision.**
- The supervisor makes its own pipe per agent: a random name under
  `\\.\pipe\LaunchDeck-heartbeat-`, one instance, first instance only,
  inbound, local clients only, a current-user-only DACL, not inherited. The
  agent gets its name as `--heartbeat <pipe>` and opens it first of all; only
  the process the supervisor started is read.
- The agent writes single bytes: `.` alive (every 5 s from a `WM_TIMER` on
  its UI thread, also while a menu is open), `S` ending on purpose, `R`
  leave safe mode. An unknown byte counts as alive.
- The agent runs in no Job Object, so ending the supervisor doesn't end it.
  The supervisor holds the single-instance mutex; the agent it starts
  doesn't claim it.
- The decisions (backoff, crash window, safe mode, giving up) live in a new
  crate, `launchdeck-supervisor`, with no Windows code and no dependency;
  the Windows side is `launchdeck-platform-win::watch`.

**Consequences.**
- No new dependency; one more process, as ADR-002 planned.
- A crash is "ended without `S` and not with code 0". An agent killed from
  outside counts as a crash, which the owner's check uses.
- The agent's start delay at logon moved to the supervisor
  (docs/specs/startup.md §4.2).
- The IPC pipe, when it comes, does not carry the heartbeat.

**Rejected.** Building the IPC pipe first: more work before any restart
works, and a heartbeat on a request pipe must share its thread and its
security checks. The process handle alone: a frozen agent would never be
noticed.

---

## ADR-037 · `state\notify.toml`: when the digest was shown and the user last looked

**Status:** Accepted (owner, 2026-12-19; ROADMAP questions 64–67) · **Milestone:** M1 · **Item:** FEAT-0031

**Context.** The digest covers what happened since the last digest shown,
and the tray's error state lasts until the user opens Settings (ADR-028).
Both must survive a restart, or every crash and logon would repeat the
digest and forget that the user had looked.

**Decision.** A small TOML file in the data folder's `state\`, format 1,
with two UTC timestamps, `last_digest` and `looked_at`, written whole and
atomically by the agent's UI thread. A damaged file is set aside as
`notify.toml.bad` and counts as missing.

**Consequences.** No new dependency and no write outside the data folder.
The run history stays the only record of the failures themselves. The write
and its flush run on the UI thread, at most a few times a day (a digest, a
look); on a slow USB stick that can hold the message loop for a moment.
Accepted for a file of two lines; if it is ever seen, the write moves to a
runner thread.

**Rejected.** A table in `launchdeck.db`: the history thread owns that
connection (ADR-033), and two timestamps don't justify a request channel
to it.
