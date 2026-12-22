# Launch Deck — work ledger

Every unit of work has an **id**, lives under exactly one **task version**, and
carries its own **checklist**.

```
/dev-task v0.0.1       every item under that task version
/dev-task FEAT-0001    that one item, and nothing else
```

## Task versions are not app versions

A heading here is **the owner's batch label** — a bag of work to be done
together. It is not the application's release number, it does not have to
match it, and nothing in this file moves `[workspace.package] version`. The
app's number is decided by the release pipeline from the Conventional Commit
types, whatever this file is called.

So `## v0.0.1` here means "task batch v0.0.1". A batch may ship across two app
releases, or three batches may ship in one. Where it is worth recording which
release carried a batch, the heading gets a `> **Shipped in:**` note after the
fact.

Companion files, and what each is for:

| File | Holds |
|---|---|
| **TASKS.md** (this file) | what is to be done, by id and by task version, with its checklist |
| `CHANGELOG.md` | what was done, one line per change, under Unreleased until the app releases |
| `CHECKLIST.md` | how far the roadmap milestones have got |

---

## Format

### Ids

`FEAT-0001` · `BUG-0001` · `CR-0001` — four digits, allocated once, **never
reused and never renumbered**, because commits, branches and `CHANGELOG` lines
point at them.

| Prefix | Means |
|---|---|
| `FEAT` | new capability the user can see |
| `BUG` | behaviour that contradicts its spec or crashes |
| `CR` | change request: a deliberate change to existing behaviour that is neither new capability nor a defect (a changed default, a renamed label, a tightened guard, a dropped option) |

The next free number per prefix:

```bash
grep -oE '^### (FEAT|BUG|CR)-[0-9]{4}' docs/TASKS.md | sort | tail -5
```

### Task version headings

```
  ## v0.0.1 — Planned
  > **Shipped in:** app v0.1.0, 2027-01-15
```

(Indented here only so this example isn't itself matched as a heading — real
headings start at column 0.)

- The label is the owner's to choose: `v0.0.1`, `v3`, `sprint-11`, `2027-01`.
  One token, no spaces. Keep one style across the file so sorting stays sane.
- Status is `Planned`, `In-Progress`, or `Done <YYYY-MM-DD>` — "done" meaning
  every item in the batch is `Completed`, not that the app released.
- The optional `> **Shipped in:**` line records which app release carried the
  batch, filled in afterwards. The task version is **never** renamed to match
  the app's number, and `[workspace.package] version` is never edited by hand.
- Unscheduled work sits under `## Backlog`. An item belongs to exactly one
  heading; moving it means moving the whole `###` block.

### An item

```markdown
  ### FEAT-0012 · Mirror sync stops when the target's identity marker is missing
  - **State:** Pending · **Spec:** docs/DESIGN.md §8.4 · **Milestone:** M2
  - **Branch:** feat/m2-sync-guards
  - **Depends on:** FEAT-0011
  - [ ] <step>
  - [ ] <step>
  - [ ] Test: <what it asserts>
  - [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
  - [ ] App: `--data-dir ./tmp-data` — <what to click or look at>
  - [ ] Docs: DESIGN/spec · README · CHANGELOG · CHECKLIST · GOTCHAS
  - **Notes:** <anything that would otherwise be lost>
```

Rules that keep the file honest:

- **State** is `Pending`, `In-Progress`, `Completed` or `Blocked` — the same
  vocabulary as `CHECKLIST.md`, plus `Blocked`. `Completed` only once every box
  is ticked, with one exception: when the owner closes something with boxes
  still open, the boxes **stay open** and the item's **Notes** says so and what
  went unchecked. The State is the owner's call; the boxes are the record of
  what was actually verified, and nothing may tick them on anyone's say-so.
- The last four boxes (**Test**, **Gate**, **App**, **Docs**) are on every item
  **that is still to be done**. A box is ticked only when that check actually
  ran and passed. A check that cannot be made on this machine (no NAS, no
  Windows 10, no VeraCrypt installed, no second monitor) is left unticked with
  the reason in **Notes** — never ticked optimistically.
- `Blocked` always has a reason in **Notes**.
- **Depends on** names ids. A batch runs dependencies first.
- `BUG` items get a reproducing test before the fix, so their **Test** box is
  the first thing that goes green.
- Optional fields: **Spec** (the DESIGN section or `docs/specs/<area>.md` the
  item must match), **Milestone** (`M0`–`M5`, from `docs/ROADMAP.md`),
  **Branch**, **Depends on**, **Source** (where the request came from) and
  **Verified** (what the `Completed` claim rests on).
- **Spike** items (M0) end in an ADR in `docs/DECISIONS.md`, not in a feature;
  their **Test** box is the measurement the ADR records.

### Commits

Reference the id in the footer so history maps back to the ledger:

```
feat(launchdeck-platform-win): tray icon with Pause all and Exit

Refs: FEAT-0005
```

### Latest Vacant/Free Task

```
Version : v0.0.1
Features : FEAT-0037
Bugs : BUG-0003
Change Request : CR-0002
```

---

## v0.0.1 — Planned

Milestone M0 — foundation and platform spikes
([ROADMAP.md](ROADMAP.md#m0--foundation-and-platform-spikes--12-weeks)). Nothing
here started when the owner said yes to M0 on 2026-12-14; it runs on the
branch `feat/m0-foundation`, one commit per item.

### FEAT-0001 · The Cargo workspace builds and the gate runs on it
- **State:** In-Progress · **Spec:** docs/DESIGN.md §17 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- [x] Root `Cargo.toml` with `[workspace.package]` (version, edition 2024, MIT licence) and `[workspace.lints]`; members `apps/launchdeck`, `crates/launchdeck-core`, `crates/launchdeck-platform-win`, `crates/launchdeck-log` (the rest join in the milestone that needs them)
- [x] `apps/launchdeck` builds `launchdeck.exe`; release builds use the GUI subsystem, debug builds keep the console
- [x] `rust-toolchain.toml`, `.cargo/config.toml` (`+crt-static`) and `deny.toml` used as committed
- [x] Test: a manifest test fails on any `path` dependency that also carries a `version`
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test (the stub; FEAT-0004 makes it real)
- [ ] App: `cargo build --release -p launchdeck`; the exe runs from a copied folder on a machine without the VC++ redistributable (or say it could not be checked)
- [x] Docs: DESIGN §17 · README build section · CHANGELOG · CHECKLIST · ADR-001 status
- **Notes:** App box open: `cargo build --release -p launchdeck` and `scripts/smoke-test.ps1` passed, and the exe imports no `vcruntime140`/`msvcp140`/`api-ms-win-crt-*` DLL, but no machine without the VC++ redistributable was available to run it on (the owner's second PC may be one). Hosting is decided (ADR-018). The CI workflows exist (FEAT-0012) and start running the Rust gate as soon as this item's `Cargo.toml` lands. **CI goes red the moment `Cargo.toml` lands unless the release exe already passes `scripts/smoke-test.ps1`**: GUI subsystem, `--version` and `--self-test` exiting 0. So the first workspace commit carries stub `--version`/`--self-test` that exit 0, or FEAT-0001 and FEAT-0004 merge together from the one M0 branch. Never weaken the smoke test to get green. Release packaging also needs `THIRD_PARTY_NOTICES.md` (`pwsh -File scripts/make-notices.ps1`).

### FEAT-0002 · The portable data folder is found, proven writable, or refused
- **State:** Completed · **Spec:** docs/DESIGN.md §10.1 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0001
- [x] Resolve `LaunchDeckData/` beside the exe, or `--data-dir <path>`
- [x] Prove writability with a uniquely named probe file (`.ld-write-probe-<pid>-<counter>`), deleted on success
- [x] Not writable → a clear message naming the folder, exit non-zero, nothing created; no fallback location
- [x] Strip the `\\?\` prefix from stored and shown paths (keep it past 260 characters), on both sides of every `starts_with`
- [x] Test: resolution, the refusal, eight threads resolving the same folder at once, and the existing-path case of containment
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: run with `--data-dir ./tmp-data` and see the subtree created; run against a folder denied by ACL and see the message and no folder contents
- [x] Docs: DESIGN §10.1 · CHANGELOG · CHECKLIST · GOTCHAS if anything bites
- **Notes:** `launchdeck_core::data_dir`. App check: `--self-test --data-dir ./tmp-data` made `crash`, `logs`, `state`; a scratch folder with write denied by `icacls /deny` gave the message and exit 1, both for a new subfolder and for the denied folder itself, and was still empty afterwards (a plain `rmdir` succeeded). For now the message goes to the console; the message box for a run with no console arrives with FEAT-0004/0005 (DESIGN §10.1). Nothing new bit, so no GOTCHAS entry.

### FEAT-0003 · Logging by category, and a crash report on panic, with redaction
- **State:** Completed · **Spec:** docs/DESIGN.md §13.1, §13.4, §12.3 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0002
- [x] `launchdeck-log`: `tracing` with one rolling file per category (start with activity, error, scheduler, supervisor, perf), levels from `config.toml` or defaults
- [x] Background log thread through a bounded channel; dropped-lines note when it can't keep up
- [x] Panic hook writes `crash/<date>-<time>.txt`: version, Windows build, message, backtrace, last 200 log lines, with `<data>`, `<app>` and `<home>` redacted
- [x] A redaction layer for values marked secret (used by mount command lines from M1)
- [x] Test: category routing, rotation, redaction of the data folder, exe folder and profile; a secret-marked value never reaches a file; a flush that waits for the line rather than relying on dropping the guard
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: run, see the category files appear; force a panic in a debug-only path and read the crash report
- [x] Docs: DESIGN §13 · CHANGELOG · CHECKLIST
- **Notes:** A category's file is made on its first line, so a self-test run shows only `activity.log`; the routing to the other four is covered by the tests. Levels come from `LogConfig` with DESIGN §13.1's defaults; reading them from `config.toml` arrives with the config loader (FEAT-0004). Values marked secret are fields named `secret` or `secret_*`, written as `***`. Rotation is by size, written in the crate, because `tracing-appender` rotates only by time (DESIGN §2 updated). Times are UTC with a `Z`, so no date crate is needed. App check: `--self-test --data-dir ./tmp-data` wrote `logs\activity.log` and verified its own line after a waiting flush; the debug-only `--debug-panic` wrote `crash\<stamp>.txt` with version, `Windows 10.0 build 26300`, the backtrace and the last line, with the exe path as `<app>`; neither the user name nor the repository path appeared in any log or report.

### FEAT-0004 · The command line, including `--self-test`
- **State:** Completed · **Spec:** docs/DESIGN.md §3 (command line) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0002, FEAT-0003
- [x] `--data-dir`, `--agent`, `--version`, `--help`; an unknown flag is named, not ignored
- [x] `--self-test` (M0 scope): data folder, logging, config load; one flushed line per check, the check's name printed before its verdict; exit non-zero on any failure; no window, no tray icon. Later milestones add their checks (DESIGN §3)
- [x] Release exe attaches to the parent console for `--version`, `--help` and `--self-test` output
- [x] Test: each flag through the real exe; no test opens a window
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `LaunchDeck.exe --version` and `--self-test` from a terminal, against the release build
- [x] Docs: DESIGN §3 · README · CHANGELOG · CHECKLIST
- **Notes:** The self-test's checks run data folder → config → logging, because logging takes its redaction and levels from `config.toml`. Config at M0 reads `format` and `[log]` (with `[log.levels]`); a missing file means the defaults, and other sections are left for their milestones. Until the supervisor (M1), a plain run is the agent; until FEAT-0005 the agent starts, logs and exits. A usage or startup error with no console to print to is shown in a message box; `--self-test` never opens one. App check: in a real PowerShell tab, the release exe printed `--version`, every self-test line and the named unknown option. PowerShell doesn't wait for a GUI-subsystem exe, so lines from back-to-back runs interleave with the prompt; `| Out-Host` makes it wait (README, GOTCHAS).

### FEAT-0005 · The tray icon and a single instance
- **State:** In-Progress · **Spec:** docs/DESIGN.md §3, §5.5 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0004
- [x] Tray icon and menu (`Shell_NotifyIconW` and a popup menu, accepted by the owner in ADR-022; the item originally said `tray-icon` + `muda`): Open Settings (placeholder message for now), Pause all (no-op toggle until M1), Exit
- [x] Named mutex `Local\LaunchDeck`; a second launch hands over to the first instead of starting
- [ ] A dead run's tray icon is removed on the next start without relying on a GUID tied to the exe's path
- [ ] Hidden top-level window on the UI thread receives session and power broadcasts (logged in `activity`)
- [x] Test: the single-instance guard (tests that claim it take turns)
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: the menu works; a second launch doesn't add a second icon; after killing the process the old icon is gone on the next start; release build idles under 15 MB private working set and ~0 % CPU in Task Manager
- [x] Docs: DESIGN §5.5 · README · CHANGELOG · CHECKLIST
- **Notes:** Open boxes: (1) the dead-icon removal is written but never ran for real: on this PC (build 26300) Explorer had already dropped a killed run's icon within 0.7 s, so there was nothing to remove; it needs a Windows build where ghost icons persist (Windows 10). (2) Session broadcasts were seen (Win+L logged "session locked" and "session unlocked"), but sleep and resume were not exercised, since that means putting the owner's PC to sleep. App check, release build on a scratch `--data-dir`: the owner checked the tooltip, the menu, Pause All (tick and "(paused)" tooltip), Open Settings and Exit by hand, and the log recorded each; a second launch exited 0 with one process left and the first logging the handover; idle for 60 s: 2.20 MB private, 11.83 MB working set, 0.0 ms CPU, 3 threads (measured with `Get-Process`, not by eye in Task Manager). Dead icon: after `Stop-Process -Force`, Explorer on this PC (build 26300) had already dropped the icon within 0.7 s (`NIM_MODIFY` from another process failed on it, while the same call succeeds on a live icon), so the next start found nothing to remove; the clean-up still runs, and the old icon was gone. The single-instance test uses its own mutex name, so it never collides with a running app. Tests never run the agent, which owns a window.

### FEAT-0006 · Spike: VeraCrypt mount and dismount from a non-elevated process
- **State:** Completed · **Spec:** docs/DESIGN.md §5.3, §5.6 (spike 1) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0001
- [x] Create a small test container with VeraCrypt (test password only, never a real one)
- [x] Mount it with `VeraCrypt.exe /q /s /v ... /l ... /p ...` from a medium-integrity process; dismount with `/d`
- [x] Record exit codes for success, wrong password, letter taken, already mounted
- [ ] If mounting needs admin rights: register an on-demand task with **Run with highest privileges** (one UAC prompt), start it from the unelevated process through the Task Scheduler API with no prompt, and mount from it; confirm the drive letter is visible in the user's unelevated Explorer; record what happens when the exe path no longer matches the task (ADR-020). *Dropped by the owner's decision on 2026-12-14 (ADR-023), so it stays unticked: the task was registered and run, but Explorer visibility, the exe-path mismatch and "no prompt after setup" were not checked. What was checked instead: installed VeraCrypt mounts unelevated with no prompt.*
- [ ] Check whether VeraCrypt 1.26 mounts a TrueCrypt-format volume, and find the last VeraCrypt version with TrueCrypt mode (`/tc`) and how to read its version from the exe (ADR-008 amendment)
- [x] Test: the behaviour table, recorded in the ADR
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: each case done by hand
- [x] Docs: ADR in DECISIONS (amends ADR-008, ADR-020) · DESIGN §5.3 · CHANGELOG · CHECKLIST
- **Notes:** spike-1 run of 2026-12-14, recorded in ADR-023 (Proposed):
  - With the owner's portable 1.24-Update7, every mount and dismount from an unelevated process prompted UAC (the owner approved each), and the exit code was 0 whatever happened.
  - Elevated, through a highest-privileges task: wrong password, taken letter and missing file gave exit 1, and "already mounted" gave 0.
  - The task box stays open: the owner saw "some" prompts while the task runs went by and couldn't place them, and the drive was checked from the unelevated shell, not Explorer. The task then turned out to be a silent elevation route, so the owner dropped it for **installed** VeraCrypt (1.26.31), and it was removed.
  - 2026-12-15: the owner installed 1.26.31. The table, repeated unelevated, gave 0 UAC prompts (counted by watching `consent.exe`) and real exit codes; ADR-023 is Accepted and ADR-020 Superseded.
  - 2026-12-15: with 1.26.31 installed, the owner's portable 1.24 failed on the throwaway container ("An incompatible version of the VeraCrypt driver is currently running"). Their daily `.bat` mounts are affected; ROADMAP question 15 asks what to do. This check is why the TrueCrypt box stays open.
  - Question 15 answered (owner, 2026-12-15): install 1.25.9. The owner swapped 1.26.31 for 1.25.9 (signatures checked). The table repeated with it gave 0 prompts, the same exit codes, and `/tc` accepted without a dialog. The version is read from `VS_FIXEDFILEINFO` (1.25.9.0; the string is only `1.25`).
  - **Closed by the owner on 2026-12-15 with two boxes open**, which stay unticked: the helper-task box (dropped, ADR-023) and the TrueCrypt box. The owner deferred the TrueCrypt check ("defer the /tc") to FEAT-0015. What *was* measured: 1.26 rejects `/tc` with a modal dialog, and 1.25.9 accepts it.
  - Deferred, the TrueCrypt box, for one check: a real TrueCrypt-format volume mounted with `/tc` under 1.25.9 (no throwaway TrueCrypt volume here). 1.26 rejects `/tc` with a modal dialog. The exe version is read from `FileVersion` (1.24-Update7, 1.26.31). The owner uses `/tc` daily with 1.24, but with no TrueCrypt test volume and no 1.25.9 here, the exact cut-off isn't checked on this PC.
  - Gate run 2026-12-15 on this branch (the spike changed no code).

### FEAT-0007 · Spike: how exposed is VeraCrypt's `/p` password
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.6 (spike 2), §14 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0006
- [x] From a second same-user process, read the VeraCrypt process command line while it mounts
- [x] Measure how long the process (and so the password) is visible
- [ ] Try the alternatives: keyfile-only volumes, the `/p` omitted with a keyfile, and anything newer VeraCrypt versions offer
- [x] Test: the measurements, recorded in the ADR
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: by hand, with Process Explorer or `Get-CimInstance Win32_Process` showing the command line
- [x] Docs: ADR in DECISIONS · PROPOSAL §8 risk row · DESIGN §5.3, §14 · CHANGELOG · CHECKLIST
- **Notes:** spike-2 run of 2026-12-15, recorded in ADR-024 (Proposed):
  - **Measured:** installed 1.25.9 on the spike-1 test containers. The password was readable for the whole process life: 1.53 s for a mount, 12.75 s for a wrong password. The watcher was an unelevated same-user poller using `NtQueryInformationProcess` with `PROCESS_QUERY_LIMITED_INFORMATION`, every 4.4 ms, which is what the App box's tools read too; it reported booleans only.
  - **Alternatives:** a keyfile-only container mounted with `/k … /tryemptypass y` and no `/p` (exit 0), and also with a named pipe as the keyfile path (exit 0; the key was served once to the started `VeraCrypt.exe`).
  - The alternatives box stays open: "anything newer VeraCrypt versions offer" wasn't checked, because 1.26 is no longer installed.
  - **Persistence:** command-line auditing is off and there is no Sysmon on this PC.
  - **Decided (owner, 2026-12-15):** option 2, a pipe keyfile with a `/p` fallback; ADR-024 is Accepted. Gate run 2026-12-15 (the spike changed no code).

### FEAT-0008 · Spike: connecting a share with a credential saved in Credential Manager
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.2, §5.6 (spike 3) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0001
- [x] `WNetAddConnection2W` with `NULL` user and password to a share whose server has a saved domain credential
- [ ] The same with a generic credential, read with `CredReadW` and passed explicitly
- [ ] Record the error codes for no credential, wrong credential, server unreachable, and an existing connection with other credentials (`ERROR_SESSION_CREDENTIAL_CONFLICT`)
- [x] Test: the behaviour table, recorded in the ADR
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: each case by hand against a real share
- [x] Docs: ADR in DECISIONS (amends ADR-006) · DESIGN §5.2 · CHANGELOG · CHECKLIST
- **Notes:** spike-3 run of 2026-12-15 against the owner's share on another PC (saved `Domain Password` credential), recorded in ADR-025:
  - NULL credentials connected in 0.04 s; `CredReadW` returned 0 password bytes. Wrong credential (a made-up user) gave 1326, unreachable gave 67 after 42 s, and other credentials while connected gave 1219. Disconnect was clean, and the test folder was created, read back and removed.
  - The error-code box stays open: "no credential" wasn't tried, because it would make a failed logon with the owner's account on their PC.
  - The generic-credential box stays open: that fallback isn't needed (the domain path works) and wasn't tried.
  - One failed logon with the owner's real account was made, by a script bug (a user name with an empty password), before the trap was found; it's recorded in GOTCHAS.
  - Gate run 2026-12-15 (the spike changed no code).

### FEAT-0009 · Spike: are file-change notifications reliable on an SMB share
- **State:** In-Progress · **Spec:** docs/DESIGN.md §8.6, §5.6 (spike 4) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0001
- [x] `notify` watcher on a local folder and on a UNC share
- [x] From another machine: create, modify, rename and delete 1,000 files; count events received and missed
- [x] Drop the network for 30 s mid-run and see what the watcher reports afterwards
- [x] Test: the counts, recorded in the ADR, with the polling-verification default they justify
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: the run by hand
- [x] Docs: ADR in DECISIONS · DESIGN §8.6 · CHANGELOG · CHECKLIST
- **Notes:** spike-4 run of 2026-12-15, recorded in ADR-026 (Accepted by the owner 2026-12-15):
  - Setup: `notify` 8.2.2, outside the workspace, on the owner's share on another PC.
  - 1,000 of 1,000 events for every kind, from a local folder, through SMB from this PC, and on the serving PC itself; no errors or rescans.
  - After the serving PC's network was off for ~30 s, the watcher received nothing ever again (0 of 112 later changes over two runs) and reported no error.
  - Not checked: a drop on this PC's side, sleep on the serving PC, a NAS, a notification-buffer overflow.
  - The empty test folder on the share was left for the owner to delete (their PowerShell window held it open).
  - Gate run 2026-12-15 (the spike changed no code).

### FEAT-0010 · Spike: mouse hook and `SendInput` across DPI, monitors and elevation
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.4, §5.6 (spike 5) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0001
- [x] `WH_MOUSE_LL` on a dedicated thread with its own message loop; record clicks with position, monitor and DPI
- [ ] Replay with `SendInput` (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`) at 100 % and 150 %, and on a second monitor left of the primary (negative coordinates)
- [x] Replay against an elevated window and record what UIPI does
- [x] Test: recorded vs replayed coordinates, recorded in the ADR
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: by hand, on screen
- [x] Docs: ADR in DECISIONS (amends ADR-014) · DESIGN §5.4 · CHANGELOG · CHECKLIST
- **Notes:** spike-5 run of 2026-12-15 with a probe outside the workspace, recorded in ADR-027 (Accepted by the owner 2026-12-15):
  - Recording: the hook and the window agreed on every click at 100 % and 150 %.
  - Replay as a per-monitor-aware v2 process: 5 of 5 exact at both scales. As a DPI-unaware process at 150 %: 0 of 5.
  - UIPI: with elevated Task Manager in front, every injected event was dropped (even a move), `SendInput` still returned success, and the hook saw nothing. Reading the integrity level of the window under a point works unelevated.
  - The replay box stays open: 100 % and 150 % were done, but the second-monitor (negative coordinates) case wasn't, because only one display was connected at a time.
  - The owner switched monitors mid-run (3840 × 2160 to 1920 × 1080); runs from before the switch were discarded, apart from the lesson they gave.
  - The first unguarded replay sent four clicks to the Claude app window behind the probe. The probe then got a guard, and the lesson is in GOTCHAS.
  - Gate run 2026-12-15 (the spike changed no code).

### FEAT-0011 · Spike: tray-balloon notifications without an AppUserModelID
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.5, §5.6 (spike 6) · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0005
- [x] `Shell_NotifyIcon` with `NIF_INFO` from the portable exe with no AUMID registered
- [x] Check it shows as a toast, lands in the notification centre, and that a click reaches the agent
- [x] Check behaviour under Focus Assist / Do Not Disturb
- [x] Test: what showed on which Windows build, recorded in the ADR
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: by hand on Windows 11 and on Windows 10 22H2 (both supported, ADR-019; if no Windows 10 machine or VM is available, record that check as not made)
- [x] Docs: ADR in DECISIONS (amends ADR-013) · DESIGN §5.5 · CHANGELOG · CHECKLIST
- **Notes:** spike-6 run of 2026-12-15 on Windows 11 build 26300, with the owner watching, recorded in ADR-028 (Accepted by the owner 2026-12-15):
  - The toast showed with the app icon for ~6.5 s and stayed in the notification centre.
  - A click on the toast reached the probe. A click on the notification-centre entry did not.
  - Under Do not disturb the balloon was closed within 0.1 s and not kept.
  - Windows created a `NotifyIconGeneratedAumid_<hash>` key per exe path by itself.
  - The App box stays open: Windows 10 22H2 wasn't checked (no machine or VM here), at the owner's choice to test on Windows 11 only.
  - The very first balloon was dropped at once with Do not disturb off. It wasn't reproduced and its cause isn't isolated.
  - Gate run 2026-12-15 (the spike changed no code).

### FEAT-0012 · CI/CD on Forgejo and the GitHub mirror
- **State:** In-Progress · **Spec:** docs/CI-CD.md · ADR-021 · **Milestone:** M0
- **Branch:** feat/m0-ci-cd
- [x] `.forgejo/workflows/ci.yml` and `release.yml`; `.github/workflows/ci.yml` (Windows + Linux) and `release.yml`
- [x] Release scripts adapted from the sibling projects: `next-release`, `update-version`, `changelog-section`, `build-and-package`, `verify-release`, `push-to-mirror`, `sync-from-github`, `make-notices`; new `ci-preflight` and `smoke-test`
- [x] Publishing off until the repository variable `LD_RELEASES` is `on` (ROADMAP Q14)
- [x] Test: a grep of the new files finds no sibling project's URL, account, key name or path
- [x] Test: every script parses; the release planner's Pester tests pass locally; both workflow files' YAML parses
- [x] Test: `scripts/smoke-test.ps1` against a real release build (needs FEAT-0001's exe)
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: first branch green on both forges; with publishing on, one release published, verified and mirrored (needs the repositories, the key and the secrets: docs/CI-CD.md setup guide)
- [x] Docs: docs/CI-CD.md · keys/README.md · ADR-021 · DESIGN §16 · ROADMAP Q14 · CHANGELOG · CHECKLIST · README · rules (git, docs-and-release) · CLAUDE.md
- **Notes:** The owner asked for this item directly on 2026-12-14, ahead of the M0 go-ahead. On 2026-12-14 `feat/m0-ci-cd` ran green on both forges and was merged; GitHub CI on `main` was green too, with the Rust steps skipped (no `Cargo.toml`). The App box stays open for the publishing half. Forgejo shows `::notice::`/`::warning::` lines only in step logs, not as annotations, so the guide now names the step to open. Packaging needs `THIRD_PARTY_NOTICES.md`, generated with `scripts/make-notices.ps1` once FEAT-0001 has a `Cargo.lock`.
  - 2026-12-15: since FEAT-0001 the workflows run their Rust steps. GitHub CI on `feat/m0-foundation` (`ff210fb`) ran fmt, clippy, the tests, `cargo deny`, the release build and the smoke test on Windows, and clippy and the tests on Linux, all green. The smoke test also passed locally against the release exe on 2026-12-15. The Gate box was reworded from "no code yet" to the gate it now runs.

### CR-0001 · The executable is named `LaunchDeck.exe`
- **State:** Completed · **Spec:** docs/DESIGN.md §3, §16, §17 · ADR-021 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Source:** the owner, 2026-12-14
- **Depends on:** FEAT-0001
- [x] `[[bin]] name = "LaunchDeck"` in `apps/launchdeck`; the Cargo package stays `launchdeck`, so `cargo run -p launchdeck` is unchanged
- [x] Every script, workflow, release asset, doc and rule that names `launchdeck.exe` names `LaunchDeck.exe` (ADR-021's asset list included); the portable zip, manifest and checksum file names are unchanged
- [x] Test: no tracked file outside the changelog's history names `launchdeck.exe`; `scripts/smoke-test.ps1` passes on `target/release/LaunchDeck.exe`
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `cargo build --release -p launchdeck` produces `target/release/LaunchDeck.exe`; `--version` from a terminal
- [x] Docs: ADR-021 amendment · DESIGN §3, §16, §17 · README · CI-CD.md · rules · CHANGELOG · CHECKLIST
- **Notes:** Changes the release-asset contract (ADR-021) before any release exists, which is the only time it is free: once the M5 updater ships, renaming an asset breaks every installed copy. Windows file names ignore case, so `Stop-Process -Name launchdeck` and the single-instance mutex are unaffected; release download URLs do not ignore case. Verified: the leftover grep excluded only `docs/CHANGELOG.md`, the ledger's own history and ADR-021's amendment note.

---

### FEAT-0014 · The Launch Deck icon on the exe, the tray and the README
- **State:** Completed · **Spec:** docs/DESIGN.md §5.5 · **Milestone:** M0
- **Branch:** feat/m0-foundation
- **Depends on:** FEAT-0005
- [x] The owner's 512 px PNG moved to `assets/icon/launchdeck.png`; `scripts/make-icons.py` builds `LaunchDeck.ico` (16, 20, 24, 32, 40, 48, 64, 128, 256 px; the margin cropped, sizes ≤ 32 px lightly sharpened), `launchdeck-128.png` and `LaunchDeck.res`
- [x] `LaunchDeck.exe` carries the icon as resource 1 (`apps/launchdeck/build.rs`, Windows MSVC only)
- [x] The tray loads it at the small-icon size for the DPI, falling back to the stock icon
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: the release exe's icon loads at 16, 20, 24, 32 and 256 px from the file; the running agent showed the new icon in the tray (screenshot at 100 % scaling)
- [x] Docs: DESIGN §5.5 · README · CHANGELOG
- **Notes:** Asked for by the owner on 2026-12-14. At 16 and 20 px the artwork reads as a colourful tile, and its small glyphs only show from 32 px; a simplified small-size drawing would be the owner's call. Not checked: the tray at 150 % and 200 % scaling.

## v0.0.2 — Planned

Milestone M1 — job engine, vault, secure mounts, script macros, supervisor.
Started by the owner on 2026-12-15 while M0 (v0.0.1) is still open, on `feat/m1-job-engine`, cut from `feat/m0-foundation`; nothing from M1 reaches `main` until M0 closes. Exit criteria: docs/ROADMAP.md → M1.

### FEAT-0017 · M1's new dependencies, in one ADR
- **State:** Completed · **Spec:** docs/DECISIONS.md · ADR-022 (the M0 precedent) · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0001
- [x] ADR-029 lists every new crate with version and licence: argon2, chacha20poly1305, secrecy, zeroize, rusqlite (bundled), and a cron and time-zone crate for DST
- [x] The owner approves ADR-029 before any of them is added
- [x] `cargo deny check` stays green with them
- [x] Test: `cargo deny check` and `cargo tree -d` show no banned or duplicate crate
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — `--self-test` still passes, and the release exe stays under the 12 MB budget (DESIGN §15)
- [x] Docs: ADR-029 · DESIGN §2 table · CHANGELOG
- **Notes:** ADR-029 drafted 2026-12-15 (Proposed): `croner` replaced by an own cron parser on `jiff`, because `croner` pulls in `chrono`, which RustSec marks unmaintained. Checked in a scratch project with the workspace's `deny.toml` and release profile: `cargo deny` passes, and the exe is 2.6 MB with all the crates linked. The owner accepted ADR-029 on 2026-12-15. The remaining boxes close as each crate lands in the item that first uses it (FEAT-0019, FEAT-0023, FEAT-0025; FEAT-0018 needed none of them). 2026-12-16: `argon2`, `chacha20poly1305`, `getrandom`, `zeroize` and `secrecy` landed with FEAT-0019; `cargo deny check` passes, and `cargo tree -d` shows no duplicate they added (the two it lists, `syn` 2/3 and `winnow` 0.7/1.0, were already in the lock file). The exe-size check waits for `jiff` and `rusqlite`. 2026-12-17: `jiff` 1.1 landed with FEAT-0023 in `launchdeck-core` and the app; `cargo deny check` passes and `cargo tree -d` shows no new duplicate. 2026-12-18: `rusqlite` 0.44 (`bundled`) landed with FEAT-0025, the last of ADR-029's crates. `cargo deny check` passes; `cargo tree -d` lists only `syn` 2/3 and `winnow` 0.7/1.0, as before; the gate is green (205 tests); the release exe is **5.28 MB** against the 12 MB budget and its `--self-test` passes. ADR-029's scratch-project figure of 2.6 MB was low: the real exe was 2.45 MB before SQLite and is 5.28 MB with it. Completed 2026-12-18.

### FEAT-0018 · The job model, `jobs.toml` loading and the dependency graph
- **State:** Completed · **Spec:** docs/DESIGN.md §4, §10 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0001
- [x] The job model in `launchdeck-core`: id, name, kind (mount, share, script), triggers, conditions, `depends_on`, enabled
- [x] `config.toml` and `jobs.toml` load with serde; every error names the file, line and column (DESIGN §10.4)
- [x] Path tokens (`{LD_DRIVE}`, `{LD_DATA}`, `{LD_EXE_DIR}`, `{USERPROFILE}`, `{DESKTOP}`) are expanded
- [x] The dependency graph by id: a cycle or a missing id is a validation error naming the jobs
- [x] Test: valid and broken fixtures (bad TOML, a Windows path in a basic string, a cycle, a missing dependency); assert each message names the file and line
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a broken `jobs.toml` makes `--self-test` fail naming the line; a valid one with a mount, a share and a script loads
- [x] Docs: DESIGN §4, §10 · CHANGELOG · CHECKLIST
- **Notes:** Done 2026-12-15. The M1 fields are pinned in `docs/specs/jobs.md`, written first. Following DESIGN §4.1 and §7, a share is `kind = "mount"` with `target = "share"` and a script is `kind = "macro.script"`. Later kinds (`sync`, `macro.input`, `macro.keepawake`) and triggers (`realtime`, `hotkey`, `on_event`) are refused with the milestone that adds them, never dropped. Errors found after parsing (an unknown or duplicate id, a cycle, a misspelt path token, a field of another kind) carry the line and column through `toml::Spanned`. Path tokens are checked at load, and `paths::expand` (tested) turns them into paths. Nothing calls it yet: filling the token values, `{DESKTOP}` included, is a box in FEAT-0024. A cycle through `depends_on` and `after` triggers is refused, because an `after` loop would re-run forever. Only the retry delay is per job; the counts stay fixed (DESIGN §4.4). Schedule strings are only checked for being non-empty; FEAT-0023 parses them. `config.toml` loading was already M0's; its syntax and type errors name the file, line and column (column now asserted). One exception: an unknown category in `[log.levels]` is found by the app after parsing and names the file but not the line; `[retry]` and `[vault]` belong to their items. Ids aren't generated here: the settings app does that (M3). No new crate was needed. App check on `./tmp-data` with made-up paths: three jobs load in `--self-test` and in the agent's log ("3 jobs"); a cycle fails both with `jobs.toml, line 30, column 15: depends_on makes a cycle: j-mount → j-share → j-script → j-mount`.

### FEAT-0019 · The vault format and crypto
- **State:** Completed · **Spec:** docs/DESIGN.md §6 · docs/specs/vault.md (written first) · ADR-005 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0017
- [x] `docs/specs/vault.md` first: the byte layout, KDF parameters, nonce rules and format version, reviewed by the owner before any code
- [x] `launchdeck-vault` joins the workspace: create, unlock, lock, change the master password, and the recovery key
- [x] A fresh random nonce on every save; temp file, flush, rename; `.bak` kept
- [x] Secrets are `secrecy` types; the vault key lives in `Zeroizing` and is zeroized on lock
- [x] A wrong password gets a backoff, never a lock-out that deletes or corrupts anything
- [x] Test: round trip, wrong-password rejection, a tampered header and a tampered body detected, re-wrap after a password change, `.bak` recovery after an interrupted save
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — `--self-test` round-trips a vault in memory; a vault created on disk unlocks after a restart
- [x] Docs: docs/specs/vault.md · DESIGN §6 · CHANGELOG · CHECKLIST
- **Notes:** Anything §6 leaves open (auto-lock timing, how the recovery key is shown) goes to ROADMAP as Q16 onward, not into code. 2026-12-16: `docs/specs/vault.md` drafted with ADR-030 (Proposed) and ROADMAP Q16–Q19, approved by the owner on 2026-12-16 with ADR-030 and the proposed answers to Q16–Q19. Argon2id timed on the owner's PC (i7-1360P, release build): 64 MiB × 3 passes 0.10 s, 256 MiB × 4 passes 0.49 s, 19 MiB × 1 pass 0.01 s. 2026-12-16: `launchdeck-vault` built to the spec: format 1, the two wraps, save with `.tmp` and `.bak`, crash recovery, password change, recovery key, entries, and the wrong-password `Backoff` (tested here; FEAT-0020 has the box for using it in the unlock window). 22 tests, including every header byte flipped, crash recovery at each save step, and the committed fixture `tests/fixtures/format1.ldv` (made by `examples/make_fixture.rs`). `--self-test` round-trips a vault in memory. **App box open:** a vault created on disk and unlocked after a restart needs the unlock window (FEAT-0020, Q19), because a secret can't go on the command line. **Gate:** one run of the test step failed first. The cause: `the_file_holds_no_secret_in_clear` looked for the 2-byte entry ids `c1` and `t1` in random ciphertext, which matched by chance 11 times in 200 runs. It now checks only markers of 6 bytes or more and passed 200 runs; the gate keeps its log. The `rust-reviewer` pass found one must-fix, a failed password change that changed the header in memory (so the next save wrote a vault nothing could open), and four should-fixes: the size limit was checked only after reading the whole file, recovery stopped at `.tmp`'s wrong password instead of trying `.bak`, the `[[remembered_pc]]` list (now a FEAT-0020 box), and recovery re-wrote `.tmp` instead of renaming it. All are fixed, with tests. The recovery key now opens a vault only through `open_with_recovery_key`, which sets a new password (Q18). Argon2 is built optimised in dev builds (root `Cargo.toml`); unoptimised, the vault tests took 39 s instead of 4 s. **App check, 2026-12-16:** a vault created on disk through FEAT-0020's window opened again after an agent restart, through this PC's saved key (the restart reads `vault.ldv` and decrypts its body); `--self-test` passed in the gate.

### FEAT-0020 · Unlock on this PC (DPAPI), the unlock window and auto-lock
- **State:** In-Progress · **Spec:** docs/DESIGN.md §6 · ADR-016 · ROADMAP Q20–Q24 · ADR-031 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0019
- [x] DPAPI wraps the vault key (not the password) for this Windows user on this PC, through `launchdeck-platform-win`
- [x] A PC with no wrap asks for the master password once; the user can forget a PC
- [x] A minimal unlock window on the agent's UI thread that never blocks it
- [x] Every password attempt goes through `launchdeck_vault::Backoff`; the window shows the remaining wait and never locks anything out
- [x] The body's `[[remembered_pc]]` list (docs/specs/vault.md §4.4): `RawBody` gains it as an optional table, so format 1 bodies with and without it both open
- [x] Auto-lock as DESIGN §6 says (Q20, Q21); locking zeroizes the key; a tray Lock Vault stays locked until Unlock Vault…
- [x] The window shows at start only when a job uses a vault entry; otherwise the tray offers Create Vault… or Unlock Vault… (Q22); the process is per-monitor DPI aware before the first window
- [ ] Test: wrap and unwrap round trip; a wrap from another user or PC is refused; lock clears the key
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — first start asks once; a restart unlocks without asking; Lock Vault from the tray locks it
- [ ] Docs: DESIGN §6 · CHANGELOG · CHECKLIST
- **Notes:** Tests written and passing: the wrap round trip, a wrap made for another PC (other entropy) and a tampered wrap refused, lock drops the key and records who locked it, the start (Q22, Q23) and re-unlock (Q20) decisions, creating never overwrites a vault. The Test box stays open because a wrap from *another Windows user* can't be tested on this machine (one account; no second logon, as agreed); the other-PC case is tested by changing the entropy. "Forget a PC" is unticking **Remember on This PC** while unlocking, which deletes this PC's saved key and its list entry; forgetting *another* PC from the list needs the Vault page (M3). The "vault locked" tray state is the tooltip only; its own icon comes with the tray-state icons. The App check needs the owner at the screen: the first run on 2026-12-16 found the PC locked (the vault log shows `at start: AskToCreate`), so nothing was looked at. **App check, 2026-12-16, debug build on `./tmp-data`:** the first start showed Create the Vault; two passwords that didn't match gave "The two passwords don't match" and cleared both fields; matching `test-password-…` fixtures created the vault and its DPAPI file, then the recovery-key window kept Done greyed until its box was ticked. A restart unlocked without a window (`at start: OnThisPc`, "vault unlocked on this PC without asking"). The owner chose Lock Vault in the tray (logged "vault locked: Lock Vault chosen") and then Exit ("exit chosen", "agent stopped", the process gone). A search of every file under `tmp-data` for the password and the recovery key found nothing. **Not checked:** Unlock Vault… with the password after a tray lock (no unlock line in the log), the menu items' greyed states and the "(vault locked)" tooltip (the owner clicked; nothing was looked at), and the windows at 150 % and 200 % DPI (this monitor only). **App check, 2026-12-22, debug build on `tmp-data/unlock-check` (light theme, a test vault with no saved key), with the owner; from the logs:** with no job using the vault the start asked nothing (`at start: Nothing`); the unlock window, opened through `--vault-add`, refused a wrong master password and then unlocked (3 entries), and this PC's key file was written; a restart unlocked without asking (`at start: OnThisPc`). After a tray Lock Vault, **Unlock Vault…** with the password unlocked (06:49:26), which closes the check left open on 2026-12-16. An unlock with **Remember on This PC** unticked deleted this PC's key file, and the next start, with one job using a vault secret, asked (`at start: AskToUnlock`); an unlock with it ticked wrote the key again and the restart after it didn't ask. No test password in any file of the folder. That ticks the "asks once; forget a PC" box. The owner asked why the field doesn't keep the typed password: it is never stored, by design (§6.4, Q20). **Still open:** the Test box (a wrap from another Windows user), and the windows at 150 % and 200 %.

### FEAT-0021 · The secret-leak test, in CI
- **State:** Completed · **Spec:** docs/DESIGN.md §18 · §13.4 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0019
- [x] A full self-test run with known `test-password-…` fixtures, then a search of every file under the data folder, every crash report and the captured output for them
- [x] Runs in CI on both forges; any hit fails the run
- [x] Test: the leak test itself, plus a deliberately leaking fixture that it catches
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — the test runs green against the real exe
- [x] Docs: DESIGN §18 · docs/CI-CD.md · CHANGELOG · CHECKLIST
- **Notes:** Built right after the vault so every later item runs under it. 2026-12-16: `apps/launchdeck/tests/secret_leak.rs` runs the real exe (`CARGO_BIN_EXE_LaunchDeck`) with `--self-test` on a fresh folder whose `config.toml` sets every log category to `trace`, then `--debug-panic` into the same folder so a real crash report is searched too, and searches every file under the folder plus both runs' stdout and stderr for the `test-password-` prefix (so new fixtures are covered), as UTF-8 and UTF-16LE. A hit names the place, byte offset and encoding, never the text. The second test plants the prefix in a nested UTF-8 log, a UTF-16LE crash file, a binary file, stdout, stderr and a copy of a real `activity.log`, and checks each is found and the report holds no secret. The self-test now starts logging before its vault round trip (it used to start it after, so nothing the vault path logged could have been caught), and the refused wrong password is logged at `debug` under `vault`, so one real error path is searched. **Mutation check:** making that line log the wrong password failed the test with `vault.log at byte 87 (UTF-8)`; reverted. The run today covers the self-test's paths only; later items' paths join as the self-test grows (DESIGN §3). It runs inside the existing `cargo test` step on both forges; the CI box waits for the GitHub run log to show it and for the owner to confirm Forgejo's. **App check, 2026-12-16:** the automated test doesn't reach the vault window, the worker, create, unlock or the recovery key, so three data folders where the agent really ran those today with a typed `test-password-…` fixture were searched the same way (UTF-8 and UTF-16LE): `tmp-data` (7 files: created, unlocked on this PC, locked from the tray, Exit), and the scratch folders `theme-data` (7 files: created with a recovery key) and `theme-light` (5 files: create cancelled). No hit in any file. `--debug-panic` doesn't claim the single-instance mutex (only the agent does), so a running agent can't make the test flaky. The self-test's failure message masks the prefix before printing its output. **CI:** GitHub run 49769524486 (commit `20f5297`) passed, and its log shows both tests `... ok` in the Windows job; Forgejo's run for `20f5297` passed too (confirmed by the owner, 2026-12-16). The CHECKLIST row stays In-Progress until perf-smoke (FEAT-0032) joins it.

### FEAT-0022 · The child-process helper: Job Object, no window, timeout, captured output
- **State:** Completed · **Spec:** docs/DESIGN.md §5, §9.1 · rules/threads-and-scheduling.md · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0001
- [x] One spawn helper in `launchdeck-platform-win`; nothing else calls `std::process::Command::new`
- [x] Every child goes into a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
- [x] `CREATE_NO_WINDOW` unless the job asks for `visible` or `minimized`
- [x] A timeout (default 10 min for scripts) kills the whole tree
- [x] stdout and stderr captured on their own threads, the last 64 KiB kept, with an encoding fallback
- [x] Environment additions go to the child only
- [x] Test: a child that spawns a grandchild is killed with it on timeout and on agent exit; a chatty child doesn't deadlock; output encoding fallback
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a `cmd /c echo` script job runs and its output shows in the run record
- [x] Docs: DESIGN §5, §9.1 · CHANGELOG
- **Notes:** 2026-12-17: `launchdeck_platform_win::child::run` is the helper. It starts the child suspended, puts it in a Job Object with kill-on-close and only then lets it run, so nothing the child starts can be outside the job. It waits for the exit or the timeout, ends the job, and returns the exit code (or `TimedOut`) with the last 64 KiB of stdout and of stderr, each read on its own thread; text is UTF-8 where the bytes are UTF-8, otherwise the OEM code page. Window modes: hidden is `CREATE_NO_WINDOW`; visible and minimized get a console of their own, minimized with `SW_SHOWMINNOACTIVE`. Errors name the program only, never an argument or the environment, and `ChildSpec` has no `Debug`. Children start one at a time behind a lock (docs/GOTCHAS.md, Script Macros and Child Processes). The 10-minute default is the job model's (`launchdeck-core`, FEAT-0018); the helper applies whatever timeout it is given. No new crate: two more `windows` features, and `tempfile` as a dev-dependency (already in the lock file). **Tests** (10 in `child.rs`, 2 in `apps/launchdeck/tests/one_spawn_helper.rs`): output and exit code; environment additions reach the child and not the test process; the working folder; a child writing about 100 KiB to both streams at once finishes and only the end is kept; `cmd` and the `ping` it starts are both gone after a 2 s timeout; the same tree is gone after a stand-in agent (a second copy of the test binary) is killed; a missing program is named without its arguments; the encoding fallback; and a search of every `src` folder that fails on a `Command::new` outside the helper. **Mutation check:** with the job assignment removed, both tree tests failed ("cmd or ping outlived the agent", and the timeout test at 60 s); restored. **Gate, 2026-12-17:** all five green, 121 tests; `--self-test` has a new `macro` check that runs `cmd /c echo` through the helper, and it also passed on the release exe (2.45 MB). **App box open:** there is no runner and no run record until FEAT-0024 and FEAT-0025, so a script *job* can't run in the agent yet; the box closes with them. **Not built here:** cancelling a run in progress (FEAT-0024's runner needs it; the helper has no cancel yet), writing output line by line to the `macro` log (FEAT-0028), and `runas` (FEAT-0028). **Not checked:** `visible` and `minimized` on screen; nothing uses them until FEAT-0028. **Open question:** ROADMAP Q26, whether a program a script leaves running may outlive the script; today it is stopped when the script ends. The advisor wasn't available in this session; the `rust-reviewer` pass stood in before the commit. **Review, 2026-12-17:** one must-fix, a child that failed to join its job was left suspended while the error said it was stopped (now killed and waited for); also fixed: a failed `TerminateJobObject` could make `run` outlast its timeout (now an error, and dropping the job stops the tree), an interrupted read ended capture early, a failed OEM conversion gave empty text instead of lossy UTF-8, and the agent-death test now kills its stand-in before any assert. Gate green again afterwards. **For FEAT-0026:** `args` is a plain `OsString`, so VeraCrypt's `/p` would pass through unprotected memory on its way to the command line; decide there between a secret-typed argument slot and an accepted exception in ADR-024. And check whether ending the job when `VeraCrypt.exe` exits stops a VeraCrypt background task the user has turned on (the mount version of Q26). **For FEAT-0028:** a `visible` or `minimized` console script shows an empty window, because its output goes to the pipes.
  - 2026-12-18: **App box closed with FEAT-0028.** In the agent on a scratch data folder a `cmd` job's `echo` ran and its output is in the run record. Since ADR-034 one child is deliberately outside a Job Object: the program of a job that says `detach = true` (`child::start_detached`); and a run as admin is started by Windows, not by the helper.

### FEAT-0023 · The scheduler: timer heap, schedules and cron, conditions, catch-up
- **State:** Completed · **Spec:** docs/DESIGN.md §4.1–§4.3 · docs/specs/scheduler.md (written first) · ROADMAP Q27–Q32 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0018
- [x] A min-heap of `(next_due, job_id)` on its own thread, waiting on a condition variable with a bounded timeout; the clock is re-checked on every wake
- [x] Every schedule type and cron; DST, month ends and time-zone changes
- [x] Conditions (`on_ac_power`, `path_exists`, `host_reachable`, `idle_for`) checked when a trigger fires; a false one records `skipped`
- [x] Missed schedules follow `catch_up` (run once, staggered, or skip); never once per missed slot
- [x] Re-plan after resume, a clock change and a time-zone change
- [x] Test: planning across DST, month ends and cron; catch-up; conditions recorded as `skipped`
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a job due every minute runs on time; the agent shows no wake-ups between due times
- [x] Docs: DESIGN §4 · CHANGELOG · CHECKLIST
- **Notes:** 2026-12-17: DESIGN §4.2 gives each schedule form one line, which leaves user-visible behaviour open, so `docs/specs/scheduler.md` was drafted first, with ROADMAP questions 27–32 (what `every` counts from, `monthly 31`, daylight saving, catch-up across a restart, `network_name`, the longest sleep). The owner answered all six as proposed on 2026-12-17, and the spec is accepted. Already known to stay open after this item: catch-up after the PC was off needs the run history (FEAT-0025, Q30), "runs" in the App box needs the runner (FEAT-0024; until then a fired trigger is a log line), and `skipped` is recorded in the `scheduler` log until the run history exists. **Built, 2026-12-17:** `launchdeck-core` has `schedule.rs` (the five forms, the cron parser, and the next due time in a time zone), `scheduler.rs` (`Planner`, which is all the logic and is given the time on every call, and the `scheduler` thread round it) and `conditions.rs`; `jobs.toml` now holds parsed schedules, reports a bad one at its line and column, and refuses `network_name` (FEAT-0035). `launchdeck-platform-win` gained `system.rs` (mains power, idle time, the Desktop folder) and the tray passes on `WM_TIMECHANGE`. The agent starts the scheduler, tells it about Pause All, resume and clock changes, and one `runner-0` thread checks each fired trigger's conditions. `jiff` 1.1 joined `launchdeck-core` and the app (ADR-029); `cargo deny check` passes and `cargo tree -d` lists no new duplicate. **What the ticked boxes rest on:** 31 new tests in `launchdeck-core` (154 in the workspace). Schedules: every form and 36 refused expressions with their hints; cron lists, ranges, steps, names and the day-of-month-or-weekday rule; a leap day found eight years ahead; `monthly 31` and `last`; New York's 2026 changes (a skipped time is due once when the clocks go forward, a repeated time the first time only, `every` stays evenly spaced on the 23- and 25-hour days); a schedule following its time zone. Planner: nothing early and nothing twice; file order; a little late is fired late; four hours asleep gives one catch-up run per job 10 s apart, `skip` gives none, and a second clock notice keeps the gap; a clock set back and a new time zone plan again; paused times are dropped. Thread: with an hour to go it reads the clock once and no more in 300 ms, fires after a resume notice, and with nothing planned waits for messages only. Conditions: each reason, what Windows doesn't know, and a real TCP listener. **`skipped` and catch-up, as the owner decided:** a skipped run is a `scheduler` log line until the run history exists (FEAT-0025), and catch-up after the PC was *off* arrives with it (Q30); catch-up after a sleep is built. A time reached more than 60 s late counts as missed (`LATE_GRACE`, now in the spec §5.1): the hourly wake or the timer can find a slept-over time before Windows' resume notice does. **App check, 2026-12-17, debug build, a scratch data folder with four jobs:** the plan was logged at start with local times (Windows' zone was found, UTC+8), and `monthly 31` named the months it skips. At 23:09:00 and 23:10:00 the two `every 1m` jobs and the `cron * * * * *` job fired 7 ms and 15 ms late; the job whose `path_exists` folder is missing was logged `skipped: <data>\not-here doesn't exist` (redacted), and the one needing the logs folder and mains power passed. **App box open:** nothing *runs* until FEAT-0024 (a fired trigger says what would run), and "no wake-ups between due times" was shown only by the thread test, not measured in Task Manager. **Not checked in the app:** Pause All, a real sleep and resume, and a real clock or time-zone change (they need the owner at the PC); `host_reachable` against a real host; `idle_for` and battery. **Done early for FEAT-0024:** the agent fills the path tokens, `{DESKTOP}` from `SHGetKnownFolderPath`, because `path_exists` needs them. The advisor wasn't available; the `rust-reviewer` pass stood in. **Review, 2026-12-17:** two must-fixes. `jiff` keeps Windows' time zone for five minutes, so a plan rebuilt just after a zone change could use the old zone (the cache is now reset before each read, and the zone is compared on every wake). A panic on the `scheduler` or `runner-0` thread left an agent that looked alive and ran nothing (it now ends the process with exit code 101 after the crash report; not exercised by a test, since it would end the test process). Also fixed: `every` of a day or more misbehaved and is refused at load (ROADMAP question 33, open); a guard against a next time that isn't later than now, which would have spun the thread; `host_reachable` given a path is refused at load; Exit no longer waits for the runner's whole queue; `daily at09:00` is refused; an unreadable Windows time zone is logged as an error instead of silently becoming UTC; the thread tests wait for the first wake instead of assuming 300 ms is enough; a Lord Howe Island (30-minute) clock change is tested. Gate green afterwards, 156 tests, and the agent fired on the minute again (23:20:00, 8 ms late; it logged the zone it found). **Known limit, in the spec §4.6:** with Windows' automatic daylight-saving adjustment turned off, schedules still follow the zone's daylight saving. **Not fixed:** the name lookup of `host_reachable` isn't inside its 2 s (spec §5.3 says so).
  - **App box closed 2026-12-21** (debug build, scratch folder `tmp-data\app-check`, with the startup jobs of FEAT-0026, 0027 and 0030's check): a `cmd` job on `every 1m` ran at 17:11:00 and 17:12:00, fired 9 ms and 15 ms late, exit code 0 each time. Wake-ups measured with Windows' per-thread context-switch counters on the idle agent over 40 s between two due times: 0 on the scheduler, the runners and every other thread except the UI thread, which woke about once every 5 s for the supervisor heartbeat timer (ADR-036, by design); CPU 0.17 s since start, private working set 3.9 MB. Still not seen in the app: Pause All, a real sleep and resume, a real clock or time-zone change, `host_reachable` against a real host, `idle_for` and battery (all tested). Completed 2026-12-21.

### FEAT-0024 · The runner pool and the retry policy
- **State:** Completed · **Spec:** docs/DESIGN.md §4.4 · §3 · docs/specs/runner.md (written first) · ROADMAP Q34–Q39 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0023
- [x] A runner pool of 2–4 named threads; job kinds return a `RunOutcome` and never time or retry themselves
- [x] Retries: 3 scheduled, startup, `after` and `on_event`; 5 real time; 0 manual and hotkey
- [x] Retries belong to one slot; pending retries are dropped and logged when the next slot arrives
- [x] Only retryable failures retry; a config error, a wrong password or a guard stop never does
- [x] Dependencies gate the run; one that failed for good records `blocked`, naming it
- [x] Path tokens (the values are already filled, `{DESKTOP}` included, since FEAT-0023 needed them for `path_exists`; expanding each job's paths before a run is still to do): the agent fills `TokenValues` before a run and expands each path with `paths::expand`; `{DESKTOP}` comes from `SHGetKnownFolderPath` in `launchdeck-platform-win` (a redirected desktop isn't `%USERPROFILE%\Desktop`)
- [x] Test: retry counting per trigger kind and per slot, non-retryable failures, `blocked`
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a failing script job retries 3 times and stops; a manual run doesn't retry
- [x] Docs: DESIGN §4 · CHANGELOG · CHECKLIST
- **Notes:** 2026-12-18: DESIGN §4.3–§4.5 left six user-visible points open, so `docs/specs/runner.md` was written and the owner answered ROADMAP questions 34–39, all as proposed. **Built:** `launchdeck-core` has `runs.rs` (`Runs`: one run of a job at a time, the dependency gate, the retry counts and timers, `after` triggers, Pause All; it is told the time and never reads a clock) and `runner.rs` (the pool, `runner-1` on, two to four threads by the PC's processors); the scheduler thread owns `Runs` beside the plan and sleeps until the earlier of the next due time and the next retry. `config.toml` gained `[retry]` with the two delays, and DESIGN §10.3 lost the two counts it showed (question 36). `Job::expanded` fills every path of a job before an attempt. The child-process helper gained `Cancel`, which Exit sets, so the agent never waits for a script's timeout. `crossbeam-channel` joined `launchdeck-core` (it was already in the workspace). **What runs:** an inline `cmd` command, so the retry policy can be seen at work. Every other runtime, vault values in the environment and run-as-admin (FEAT-0028) and both mount kinds (FEAT-0026, FEAT-0027) end at once as a failure that isn't retried, naming the item. A script's output is captured but written nowhere yet (FEAT-0028). Nothing fires `at_startup` (FEAT-0029). **What the ticked boxes rest on:** 28 new tests (182 in the workspace). `Runs`: 4 attempts for schedule, startup, `after` and `on_event`, 6 for real time, 1 for manual and hotkey, each retry not a second early; the job's own delay and the config's; non-retryable, skipped, stopped and cancelled runs not retried; the next slot dropping two pending retries and counting afresh; a second trigger while running dropped; a dependency that never ran, one in flight, one that failed for good (named, and blocking down the chain); two jobs due together run in dependency order whatever the file order; a mount counting once it succeeded; `after` for each outcome; Pause All; a clock set back. Scheduler thread: a manual run gets one attempt, a scheduled failure a retry 60 s on, and the thread sleeps until it. Pool: three runs at once on three named threads, every outcome handed back. Helper: a cancel stops the tree, and stays set. Config: the delays, and a count refused. Loader: every path expanded. **App check, 2026-12-18, debug build, scratch data folder, `[retry] scheduled_delay = "10s"`, seven jobs due every minute, two slots watched:** `exit 3` ran at :00, :10, :20 and :30 and then "failed for good after 4 attempts (no retries left)"; the job depending on it logged "waiting" at :00 and "blocked" at :30, naming it; its `after = failure` job ran at :30; `exit 7` with `final_codes = [7]` failed for good after 1 attempt; a `python` job failed at once naming FEAT-0028; a job running `ping` for minutes kept its second slot from starting ("its earlier run is still going"); sending the agent a close message ended it and its `ping` within 4 s, with a `cancelled` line. **App box open:** "a manual run doesn't retry" can't be done in the app, because nothing starts a manual run until FEAT-0036 (question 39); it rests on the unit and thread tests. Also not checked in the app: Pause All, the default 60 s delay, tray **Exit** by hand (the close message takes the same path), and a job waiting for a dependency across a restart. The advisor wasn't available; the `rust-reviewer` pass stood in. **Review, 2026-12-18:** two must-fixes. Pausing dropped a waiting run and then looked at the runs waiting on *it*, which could start one on the dependency's older outcome while paused (every pending run now ends before any waiter is looked at, and nothing passes the gate by itself while paused). Exit still worked through the runs already queued, checking their conditions and starting their scripts (a cancelled agent now starts nothing: the runner and the helper both check first). Also fixed: `cmd /c` stripped the outer quotes of a command with more than two (now `/d /s /c "…"`, which also skips AutoRun); a run whose retries Pause All dropped was logged as "no retries left"; a job firing twice in one wake logged a false "still going"; a disabled job's `after` trigger and a dependency on a disabled job logged misleading lines; a dismount job counted as a mount for dependants; an oversized delay retried at once; the pool test could flake. The exit-code, timeout, quoting, skip and cancel paths of the runner got tests, which run real `cmd` children. Gate green afterwards, and the agent run was repeated with the same result. **Left as specified:** a retry doesn't go through the dependency gate again, so it can run while its dependency is running anew (runner.md §4.2). **App box closed 2026-12-18** with FEAT-0036's check: a job run from the tray's Run Job menu failed once and logged "a run started by hand isn't retried"; the three retries were seen on 2026-12-18 as above. Tray Exit by hand cancelled a running script within 0.1 s. Still not seen in the app: Pause All with runs pending, and the default 60 s delay (both tested). Completed 2026-12-18.

### FEAT-0025 · Run history in the state database
- **State:** Completed · **Spec:** docs/specs/history.md (written first) · docs/DESIGN.md §4.5, §13.2 · ADR-007 · ADR-033 · ROADMAP Q40–Q46 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0017, FEAT-0024
- [x] `state\launchdeck.db` (rusqlite, bundled) with a schema version; writes batched in transactions
- [x] Every run recorded: job, trigger, start, end, outcome, retry number, the last 64 KiB of output, redacted
- [x] Retention as DESIGN says; output of successful runs emptied after 7 days (Q41)
- [x] A run cut off by a crash becomes a failure at the next start (Q42); a damaged database is set aside, a newer one refused (Q43)
- [x] Catch-up after the PC was off: a job that missed a time while Launch Deck wasn't running runs once at start (Q30, Q46)
- [x] Test: the schema migrates from empty; records round-trip; output is redacted
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — runs of the jobs above appear in the database with the right outcomes
- [x] Docs: DESIGN §4.5, §13 · CHANGELOG · CHECKLIST
- **Notes:** Started 2026-12-18. `docs/specs/history.md` written first; the owner answered questions 40–46 the same day (all as proposed) and accepted ADR-033 (the `history` thread). Three boxes added from those answers. **Built, 2026-12-18:** `launchdeck-core/src/history.rs` (the database, the `history` thread, retention, baselines), `[history] keep_days`, `Planner::catch_up_since`, and in the agent the runner records each attempt (start, then end with redacted summary, error and output), the scheduler's `blocked` becomes a row, and `--self-test` looks at the database read-only. **Tests (21 new, 205 in the workspace):** the schema from empty, a round trip, retries sharing a run, a run cut off, a newer database refused and left byte for byte, a damaged one set aside (a junk file, and one torn past its first page), retention and the once-a-day rule, baselines, the planner's catch-up, and through the real runner a script's row with its output redacted. **App, 2026-12-18** (debug build, scratch data folder, five jobs due every minute, `scheduled_delay = "10s"`): rows for success, a failure with three retries in one run, skipped and blocked; output stored as `home is <home>`; after `taskkill /F` mid-run the next start logged "1 run was still going when Launch Deck last stopped; recorded as failed" and the row says so; after being off over a due time each job caught up once, 10 s apart; with `user_version` set to 2 the agent exited naming the file and both versions and left it as it was; a junk file was renamed `launchdeck.db.damaged-20261218-103605` with an error line; `--self-test` on the folder of a running agent reported "version 1" and changed nothing. The release exe is 5.28 MB (budget 12 MB). **Review (`rust-reviewer`), 2026-12-18, fixed:** a pruned row brought its time back as missed (the baseline is now kept in `jobs_seen`); damage past the header made the agent exit at every start (now set aside at whichever start-up step finds it); a failed retention pass was logged as lost records; a failed rename could leave an old `-wal` beside a new database (the database is renamed last, and never over an existing file); `--self-test` could set aside or upgrade the real database (now read-only); the upgrade takes the write lock first; a retry whose earlier attempt was lost no longer joins an older run. **Left, known:** a row's time is the attempt's start, not its planned time; a clock that once ran far ahead leaves rows dated in the future, which hold catch-up back and are never pruned; WAL isn't supported by SQLite on a network share, so a data folder on a share is untested; a job that has already run at its normal time after start still gets its staggered catch-up run (as after a sleep); the stamp in a set-aside name is UTC; the tray says nothing when a database is set aside (no tray error state yet). Not seen in the app: retention after 90 days and the 7-day output rule (tested), an upgrade (there is only version 1).

### FEAT-0026 · VeraCrypt mount jobs
- **State:** In-Progress · **Spec:** docs/specs/mounts.md · docs/DESIGN.md §5.3, §7 · ADR-008, ADR-023, ADR-024 · ROADMAP Q47, Q48 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0019, FEAT-0022, FEAT-0024
- [ ] Mounts run the installed VeraCrypt, unelevated; a portable VeraCrypt is allowed but judged by the volume appearing, never by its exit code
- [x] Idempotent: a volume already mounted is success, so a resumed startup never mounts twice
- [x] `/tc` only after reading the chosen exe's file version (`VS_FIXEDFILEINFO`) shows TrueCrypt mode exists (1.25.9 or earlier)
- [x] A keyfile container gets its key over a one-time pipe: random name, first instance only, current-user DACL, served once to the VeraCrypt PID Launch Deck started, closed when it exits
- [x] `/p` only for a container that keeps a password; redacted to `/p ***` everywhere; the process is waited on
- [x] Clear errors for a wrong password, a letter in use and a missing file; dismount on exit
- [x] Test: against test containers only: mount, already mounted, wrong password, letter in use, missing file, pipe keyfile, dismount; the pipe refuses a second client and a wrong PID
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a test container mounts at startup on T: with no prompt and dismounts on exit
- [x] Docs: DESIGN §5.3, §7 · CHANGELOG · CHECKLIST
- **Notes:** Mount tests use only test containers created by the test, on T: or U:, with `test-password-…` fixtures; never N:, K:, V: or the owner's real volumes. 2026-12-18: DESIGN §5.3 and §7 left the steps and texts open, so `docs/specs/mounts.md` was written and the owner answered ROADMAP questions 47 (a locked vault: wait while asking, then `blocked`) and 48 (Exit dismounts **every** VeraCrypt volume on the PC). **Built:** `launchdeck-core/src/mount.rs` (the decisions before and after the call, the arguments, the redacted line; no Windows code), `launchdeck-platform-win` `veracrypt.rs` (finding the exe, its version, what a letter holds) and `keypipe.rs` (the one-time pipe, on a short-lived `keyfile-pipe` thread), `ChildSpec::secret_args` and `on_start` in the child helper, and in the app `mounts.rs` (the run, and dismount on Exit) and `vault_desk.rs` (a runner asks the UI thread, which keeps the vault, and waits). `RunOutcome::Blocked`, `[general] dismount_on_exit`, log category `mount`, and state database version 2 with a `mounts` table (a version 1 database is upgraded at start). No new crate; three more `windows` features. **Tests:** 32 new in the gate (237), and 5 more that need installed VeraCrypt and a free T: and U:, marked `#[ignore]` and run by hand with `-- --ignored` (all 5 passed, twice, 2026-12-18): exit codes and letters for mount, same file at another letter, taken letter, wrong password, missing file, busy and plain dismount, dismount all; VeraCrypt reading the keyfile from the pipe, and a wrong keyfile and no keyfile refused; a password with a space, a quote and a backslash arriving whole; the app's whole mount run (missing file retried, taken letter, locked vault `blocked`, no vault, no entry, wrong password, mounted, already mounted, same container at another letter, unrecognised volume refused, dismount job busy then done then nothing to do, the serial remembered in the database); a keyfile mount with no key file on disk, and Exit's dismount leaving a busy volume. In the gate: the pipe serving once, refusing a second client and a wrong PID. They stop before doing anything if T: or U: is in use or any VeraCrypt volume is mounted, and again before each "dismount all" if a volume other than theirs has appeared. **Gate, 2026-12-18:** all five green. **App check, 2026-12-18** (debug build, scratch data folder, two test containers and a scratch vault made for it): see "What is implemented" in the spec; in short, a password container at T: and a keyfile container at U: mounted with no prompt in under 2 s, "already mounted" a minute later and after a restart, Exit dismounted both and left a busy one with an error, a locked vault with its window open made the runs wait and closing it ended them `blocked`; no test password in any file of the data folder. **Two boxes stay open.** *Box 1:* the installed half is done; **portable mode was never run**, because only one VeraCrypt can be on a PC and 1.25.9 is installed here. The review suspects it can't work yet: the copy a portable VeraCrypt starts as administrator may join the run's Job Object and be stopped with it. It needs a PC without VeraCrypt installed. *App:* nothing fires `at_startup` until FEAT-0029, so the mount was seen from a one-minute schedule, not at startup; and a vault entry can only be made with the developer example `apps/launchdeck/examples/make_test_vault.rs` until FEAT-0033. **Also not seen:** a real TrueCrypt volume, VeraCrypt 1.26 (`/tc` refused by unit test only), Lock Vault from the tray before a due mount (unit test only). **To know:** Exit dismounts hand-mounted VeraCrypt volumes even when no mount job exists (question 48); logoff and shutdown dismount nothing yet (FEAT-0029); `[general]` doesn't refuse unknown keys yet; a volume Windows can't read (ext4) mounts once and is then refused, as is a container mounted by hand before Launch Deck ever mounted it. README still says "VeraCrypt 1.26 or later" under planned requirements, which doesn't fit question 15; left for the owner. The advisor wasn't available; the `rust-reviewer` pass stood in. **Review, 2026-12-18:** one must-fix, the PIM (a vault value) was written to `mount.log` (now `/pim ***`, tested). Also fixed: a slip that took `#[cfg(windows)]` off a module; the real-VeraCrypt tests now re-check before each "dismount all"; a dismount job with nothing at its letter no longer needs VeraCrypt to be found. **Left open by the review:** the password's unwiped copies inside the agent on the way to the command line (ROADMAP question 49, new); portable mode in the Job Object (above).
  - **App box closed 2026-12-21** (debug build, scratch folder `tmp-data\app-check`, a new 10 MB test container and the `make_test_vault` vault with this PC's saved key): with `at_startup`, the container mounted on T: at start with no prompt (983 ms, and 819 ms on a second start), a script depending on it listed T:, and tray **Exit** chosen by the owner dismounted T: (392 ms and 290 ms). No `test-password` text anywhere under the data folder. **Still open:** box 1, portable mode (needs a PC without VeraCrypt installed); FEAT-0015 for a real TrueCrypt volume.

### FEAT-0027 · Network share jobs
- **State:** Completed · **Spec:** docs/specs/shares.md · docs/DESIGN.md §5.2, §7 · ADR-006, ADR-025 · ROADMAP Q50, Q51 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0024
- [x] A TCP 445 reachability check with a 2 s timeout before connecting
- [x] `WNetAddConnection2W` with a null `PCWSTR` for user and password (never an empty string), `CONNECT_TEMPORARY`, never a persistent mapping
- [x] Never passes a user name of its own
- [x] Messages for 1219 (another account already connected), 1326 and 5 (the saved credential was rejected), and 67 and 53 (not reachable)
- [x] Disconnect on exit
- [x] Test: error mapping; the null-pointer call shape; unreachable fails within the reachability timeout
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a share job connects to the owner's share at startup and disconnects on exit
- [x] Docs: DESIGN §5.2 · CHANGELOG · CHECKLIST
- **Notes:** No logon attempts with a made-up or partial credential against the owner's PCs (FEAT-0008). 2026-12-18: DESIGN §5.2 left the steps and texts open, so `docs/specs/shares.md` was written and the owner answered ROADMAP questions 50 (Exit disconnects only what Launch Deck's share jobs connected) and 51 (with no saved credential, connect anyway; a rejection isn't retried). **Built:** `launchdeck-core/src/share.rs` (what the letter and Windows' connection list mean before a connect, every Windows code as a message and whether it is retried; no Windows code), `launchdeck-platform-win/src/share.rs` (`WNetAddConnection2W` with null credentials and `CONNECT_TEMPORARY`, `WNetCancelConnection2W` never forced, the connection list), `apps/launchdeck/src/shares.rs` (the run, the TCP 445 check with `std::net`, the list for Exit). No new crate, thread, config key or table; one more `windows` feature. **Tests:** 16 new (253 in the gate): the call's user and password are null pointers and its flag is `CONNECT_TEMPORARY`, with no local name when there is no letter; every code in the spec's table with its text and retry class, and an unknown code giving Windows' sentence; already connected with and without a letter, a letter at another share, a letter something else holds (refused in under a second, nothing sent); `192.0.2.1` given up within 3 s; nothing to disconnect; Exit leaving a letter that now holds another share. No test connects a share or logs on anywhere; one sends a TCP connection attempt to `192.0.2.1`, a documentation address. **Gate, 2026-12-18:** all five green. **App check, 2026-12-18** (debug build, scratch data folders; the share was named by the owner for this, with no letter): see "What is implemented" in the spec. The owner's share connected in 7 and 12 ms with Windows' saved credential and no prompt, a script job depending on it read its root, a minute later it was "already connected", Exit disconnected it and `net use` was empty; a server that is off was given up after 2 s per attempt, retried three times and failed for good. **The App box stays open** for one word: nothing fires `at_startup` until FEAT-0029, so the connect was seen from a one-minute schedule, not at startup. **Not seen, only tested:** a share at a drive letter, each refusal by Windows (making one needs a wrong credential against a real server), open files at Exit, a disconnect job disconnecting something. The advisor wasn't available; the `rust-reviewer` pass stood in. **Review, 2026-12-18:** one must-fix: eight more codes are logon rejections (expired, disabled, locked out and the like) and were retried, which would have made four refused logons per run; they are now not retried, with Windows' own sentence. Also fixed: Exit now checks that a letter still holds the share Launch Deck connected there; IPv4 is tried first in the reachability check; Exit during the check ends the run before Windows is asked to connect; a provider's extended error (1208) gives the provider's text; a path with no server is refused; a failed connection listing is logged; the timeout test no longer goes on to a connect. **Left open by the review:** a wrong credential on a scheduled job means one refused logon per scheduled time (ROADMAP question 52, new); the check is always TCP 445, so non-SMB paths such as `\\wsl$` are reported unreachable; a disconnect job with a letter disconnects whatever is at that letter, as the spec says. **One slip:** a lint run of mine overlapped with another project's CI build on this PC's runner for about a minute; both went through.
  - **App box closed 2026-12-21** (debug build, scratch folder `tmp-data\app-check`): with `at_startup` and no letter, the owner's share connected at start with Windows' saved credential and no prompt (903 ms, then 4 ms on a second start), and a startup job depending on it ran after it. In a clean run, tray **Exit** chosen by the owner logged "disconnected" and `net use` was empty. In the run before, where I killed the agent after the connect, the restarted agent found the share already connected and left it at Exit, as spec §4.6 says; I disconnected that one by hand. Still not seen in the app: a share at a drive letter, each refusal by Windows, open files at Exit, a disconnect job (all tested). Completed 2026-12-21.

### FEAT-0028 · Script macros: runtimes and interpreter resolution
- **State:** Completed · **Spec:** docs/specs/scripts.md · docs/DESIGN.md §9.1 · ADR-034 · ROADMAP Q26, Q53, Q54 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0022, FEAT-0024
- [x] `launchdeck-macro` joins the workspace: every runtime in §9.1, with interpreter resolution
- [x] Scripts run through the FEAT-0022 helper, with the job's timeout and captured output
- [x] "Run as admin" goes through `runas`, and the UAC prompt shows every time
- [x] Test: interpreter resolution for each runtime; a timeout kills the tree; output capture
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — one script per runtime that is installed here runs from a job; missing runtimes give a clear error
- [x] Docs: DESIGN §9.1 · CHANGELOG · CHECKLIST
- **Notes:** 2026-12-18: the owner answered three questions first: a program may be left running with `detach = true` (Q26, ADR-034); a locked vault is handled as for mounts (Q53); `run_as_admin` with `env` or `secret_env` is refused (Q54). The spec is docs/specs/scripts.md.
  - **Built.** `launchdeck-macro` (new, no Windows code) finds the interpreter (job, `runtimes\`, `PATH`; Windows PowerShell also in its Windows folder) and builds the command for each runtime. The runner gets `secret_env` values from the vault desk, masks them in the output, writes `macro.log`, starts a `detach` job through `child::start_detached` and a `run_as_admin` job through `elevated::run` (`ShellExecuteExW`, `runas`). At start, each enabled script job without its interpreter is warned about.
  - **Tests.** Lookup order and arguments per runtime against a made-up folder tree (11 in `launchdeck-macro`); in the runner, real runs of a batch file (arguments, own folder, an argument that tries to run a command), Windows PowerShell, a vault value reaching the script and masked, each vault refusal, a detached program outliving its run, a missing interpreter and a missing script. The timeout test (FEAT-0022's `a_timeout_stops_the_whole_tree`, and the runner's) is unchanged. One test is ignored because it needs Python, Node.js, Java and PowerShell 7 installed; run by hand here on 2026-12-18 it passed.
  - **App check, 2026-12-18**, scratch data folder, twelve jobs on `every 1m` (nothing fires `at_startup` until FEAT-0029): cmd, batch, Windows PowerShell 5, PowerShell 7, Python (`py.exe`), Node.js, Java's single-file source, a cargo project, an exe (`whoami /upn`, exit code 1 listed as success) and a custom template each ran and their output is in the history and `macro.log`; the cmd job printed its vault value and the history holds `cmd got plain and ***`; the job with a missing interpreter was warned about at start and failed once, not retried, naming the path; the detached `ping` was still running after Exit. No `test-password` text anywhere under the data folder.
  - **Review (`rust-reviewer`), fixed before the commit:** a `.bat`/`.cmd` started as admin under another runtime (`exe`, `custom`) got its arguments unchecked, so one could have run as a command, elevated; the check now goes by the started file's extension. Masking missed the end of a value at the start of cut output, a value a code page shows differently, and a value that starts with another; all three are masked now. A lookup test used a Windows path separator and would have failed on the Linux CI job. A test wrote to the real temp folder. The placeholder assertion "FEAT-0028 isn't built" in the runner's timeout test was removed with the placeholder.
  - **Gate, 2026-12-18, after the review fixes:** fmt, clippy, 280 tests passed (6 ignored: 5 need VeraCrypt, 1 needs the installed runtimes and passed by hand), deny, self-test, all exit 0.
  - **Known and left:** Exit waits while a UAC prompt is open (question 55). The rules files still say every child runs in a Job Object with a timeout; ADR-034 and §4.6 are the two exceptions, and the rules are the owner's to edit.
  - **Open: the run-as-admin box.** The code path up to the prompt is tested only for "nothing is asked once exiting"; a test can't open a UAC prompt, and answering one is the owner's. To check: a job with `run_as_admin = true` shows the prompt on every run, Yes runs it and records the exit code, No records "the UAC prompt was declined".
  - Not built here: checking the interpreter when a job is saved (the settings app, M3).
  - **Run-as-admin box closed 2026-12-21** (debug build, scratch folder `tmp-data\admin-check`, one `batch` job with `run_as_admin = true` whose file runs `net session` and exits 0 only when elevated, 9 otherwise): the owner started it twice from the tray's Run Job menu. A UAC prompt showed both times. Answered Yes, `admin.bat (as admin) exited with code 0 after 1918 ms` and the run was `success`, so it ran elevated; answered No, `the UAC prompt was declined` and the run failed for good after 1 attempt, not retried. Not seen in the app: a scheduled run as admin, the timeout, and Exit while the prompt is open (question 55). Completed 2026-12-21.

### FEAT-0029 · The startup sequence, the startup journal and Start with Windows
- **State:** In-Progress · **Spec:** docs/specs/startup.md · docs/DESIGN.md §12 · ADR-004 · ADR-035 · ROADMAP Q56, Q57, Q58 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0024, FEAT-0026, FEAT-0027
- [x] The startup sequence of §12, recorded step by step in the startup journal under the data folder
- [x] **Start with Windows** writes the single HKCU `Run` value through `launchdeck-platform-win`, refreshes it on each launch, and deletes it when turned off
- [x] A missing `Run` key is treated as "nothing set"
- [x] Test: the journal resumes after an interruption; autostart against a test registry key path only
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: `--data-dir ./tmp-data` — turning Start with Windows on and off adds and removes the value; a logon runs the startup jobs in order
- [x] Docs: DESIGN §12 · CHANGELOG · CHECKLIST
- **Notes:** 2026-12-19: the owner answered three questions first: startup jobs run at every start (Q56), logoff and shutdown do what Exit does (Q57), and a copy with the option off deletes only its own `Run` value (Q58). The spec is docs/specs/startup.md; the journal's format and writer are ADR-035.
  - **Built.** `launchdeck-core::startup` (the journal, the plan for a start, the `Run` value's decision); the scheduler triggers the startup jobs as one batch and plans the catch-up runs only when the last has ended for good; the `history` thread writes the journal; `launchdeck-platform-win::autostart` reads, writes and deletes the value and reads Task Manager's disabled mark; `--autostart` waits `start_delay`; `WM_ENDSESSION` does Exit's work inside the handler. `[general]` now refuses unknown keys.
  - **Tests.** The plan for every kind of journal found; the journal written whole and read back, and through the history thread; a damaged journal; the `Run` value's decision table; the scheduler's sequence (dependency order, catch-up held, a resumed `done` job satisfying a dependency, a failed and a blocked job ending the sequence, no catch-up for a job that ran on time meanwhile); the registry against `HKCU\Software\LaunchDeckTest\…` only, removed afterwards; the logon's name.
  - **Gate, 2026-12-19, after the review fixes:** fmt, clippy, 299 tests passed (6 ignored as before), deny, self-test, all exit 0.
  - **App check, 2026-12-19**, scratch data folder, with the owner's leave to write the real `Run` value: four startup jobs ran in dependency order though listed otherwise, and one with a missing interpreter failed once; the agent was killed while the last was running, the journal stayed open with it `running`, and the next start ran only that job; Exit closed the journal and the start after it ran all of them again; `--autostart` waited its 3 s first; the real `Run` value was written with `--data-dir`, replaced when a copy of the exe ran from another folder, left alone by the first copy with the option off, and removed by its own copy. The value is gone again and no test key is left.
  - **Open: the App box.** "A logon runs the startup jobs in order" was not checked: it needs a logoff and logon of the owner's session, as does the end-of-session dismount. To check: set `start_with_windows = true`, log off and on; the jobs should run after `start_delay`, and volumes mounted before the logoff should be dismounted by it.
  - **Review (`rust-reviewer`), fixed before the commit:** a startup job that was skipped was journalled as `done` and would have satisfied a dependency after a restart (now its own state, `skipped`); a data folder ending in a backslash broke the `Run` value's quoting; the logon's name fell back to the id alone when Windows gave no logon time; nothing logged at the session's end was flushed; a job that ran on time during the sequence got a second, catch-up run; "this exe with another data folder" counted as this copy's value.
  - **Known and left:** `WM_ENDSESSION` while the tray menu is open is handled only after the menu closes (spec §10); question 59 (a startup job waiting for the vault holds back every catch-up run).

### FEAT-0030 · The supervisor: heartbeat, restart with backoff, safe mode
- **State:** Completed · **Spec:** docs/specs/supervisor.md · docs/DESIGN.md §12 · ADR-002, ADR-011, ADR-036 · ROADMAP Q60–Q63 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0029
- [x] `launchdeck-supervisor` joins the workspace; `LaunchDeck.exe` with no flags spawns `--agent` and does nothing else
- [x] A heartbeat every 5 s over its own pipe (question 60, ADR-036, in place of the IPC pipe); a missed heartbeat is a hang
- [x] Restart after a crash or hang with backoff 1, 2, 5, 10, 30 s
- [x] Three crashes in two minutes means safe mode, not another restart
- [x] A restart resumes from the startup journal without mounting twice
- [x] Crash reports under `crash/`, redacted, with no minidump; at most one restart notice per 10 minutes
- [x] Test: a test agent that panics, hangs and exits on command: restart, backoff, hang detection, safe mode, resume
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — killing the agent mid-startup restarts it and resumes; three quick crashes show the safe-mode tray state
- [x] Docs: DESIGN §12 · CHANGELOG · CHECKLIST
- **Notes:** 2026-12-19. Test: the decision logic is tested in `launchdeck-supervisor` with a scripted agent that panics (exit 101), crashes, hangs, stops on purpose and asks to leave safe mode, on a pretend clock; the app tests that a panic gets no second report; resume itself is FEAT-0029's journal, tested there, and was seen here in the running app; `watch` is tested with real `cmd` child processes that write, stay silent, or are joined by a stranger on the pipe. Gate: 320 passed, 6 ignored. App, on a scratch folder with four startup jobs: killing the agent mid-sequence restarted it after 1 s and the sequence went on with only the unfinished job; three kills within two minutes started safe mode (backoff 1, 2, 5 s; the third restart showed no notice, inside the 10-minute gap); a frozen agent (`NtSuspendProcess`) was ended after 30 s with a "stopped answering" crash report and restarted after 10 s; the owner saw the badge, the tooltip, the two menu lines, Leave Safe Mode starting a normal agent, and Exit ending both processes; no `Run` value written. **Not checked:** the resume with a mount job in the sequence ("without mounting twice") — a mount is idempotent since FEAT-0026, but no container was mounted in this check.
  - **Resume with a mount, 2026-12-21** (debug build, scratch folder `tmp-data\app-check`, four startup jobs: a mount of a test container on T:, the owner's share, a script on T: and a 25 s script after both): the mount and the share succeeded, and I killed the agent (`Stop-Process -Force`) during the startup jobs. The supervisor wrote a crash report and restarted it after 1 s, and the new agent logged "2 of 4 startup jobs still to run" and ran only those; `mount.log` has no second mount and T: stayed mounted throughout. Completed 2026-12-21.

### FEAT-0031 · The daily error digest and per-job failure notifications
- **State:** Completed · **Spec:** docs/specs/notifications.md · docs/DESIGN.md §13.3 · ADR-013, ADR-028, ADR-037 · ROADMAP Q64–Q67 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0025
- [x] The digest at start and daily at 09:00 (Q13); nothing to report means no notification
- [x] Opt-in per-job failure notices, rate-limited
- [x] `NOTIFYICON_VERSION_4`; a click on the toast opens the page it's about (the placeholder until M3)
- [x] A timeout within 0.5 s of showing counts as suppressed: logged, not repeated
- [x] News never lives only in a notification: the tray keeps its "error since you last looked" state
- [x] Test: digest content and timing; rate limits; the suppression rule
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a failing job produces the digest toast and the tray error state; Do not disturb leaves the tray state in place
- [x] Docs: DESIGN §13.3 · CHANGELOG · CHECKLIST
- **Notes:** Built 2026-12-19 from the owner's answers (ROADMAP Q64–Q67) and `docs/specs/notifications.md`. **Tests (new):** the digest's grouping by day and type, attempts, "and N more", a quiet yesterday left out and nothing since the last digest; the next digest time across a year end and a DST change (by reusing the daily schedule); one notice per job per hour, counting what it held back; `notify.toml` round trip and a damaged file set aside; the failed runs of the history (last attempt, failure or stopped, interrupted ones by start time); `[notify]` defaults and a bad time; the error badge's corner; the 0.5 s suppression rule; the notice text and the bounded feed. **Gate, 2026-12-19:** all five commands exit 0, 339 passed / 6 ignored. **App, debug build, scratch folder, 2026-12-19:** a startup job with `exit 3` failed for good after 4 attempts and showed its own notice; the start's digest said "nothing to report" (nothing yet); the daily digest fired at the set minute (21:07) and `notify.toml` kept the time; after a restart the start's digest named the two failures since. The hourly limit held back three later notices (logged). The owner saw the red badge and the tooltip, and with Do not disturb on ran a failing job: no toast, the badge stayed. A toast click reached the agent (logged; the "looked at" time saved); the failures box was seen by the owner when opened by a tray double-click (sent to the agent's window by me, as the shell does), and the badge went. **Not seen:** a "suppressed" line: under Do not disturb Windows 11 put the balloon quietly in the notification centre with no early timeout, so the 0.5 s rule is tested but wasn't triggered live. One Open Settings click from the owner's menu didn't reach the agent (nothing logged; no menu or box open afterwards); the same handler then worked from a double-click, and Run Job from the same menu worked minutes before, so the cause wasn't found. BUG-0001 was found by this item's gate. **Review (`rust-reviewer`), 2026-12-19:** no must-fix. Fixed: a doc comment left on the wrong function; the failed-runs query now narrows by `started_at` (indexed, a week before `since`) before its per-run subquery; a notice's error is redacted as the history stores it, since Windows keeps toasts; spec §9 and §4.4 corrected (the feed uses `UiEvent::Wake`; the start's error state reads the last 48 h); ADR-037 notes the write on the UI thread. Filed: the lost menu click as BUG-0002. Left: a `digest_time` in a DST gap rests on the daily schedule's own tests; a notice's error is cut at 255 characters without an ellipsis; the restart notice at start replaces that start's digest (the badge keeps the news). Completed 2026-12-19, with BUG-0002 open.

### FEAT-0032 · The perf-smoke tool and the budgets in CI
- **State:** Completed · **Spec:** docs/DESIGN.md §15 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0024
- [x] `tools/perf-smoke` runs the agent with a fixed `jobs.toml` (10 jobs, vault unlocked) for 60 s
- [x] Samples the private working set and CPU time; fails above budget + 20 %
- [x] Runs in CI on a release build
- [x] Test: the tool's sampling; a deliberately busy agent fails it
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — the agent idles under 20 MB and 0.2 % CPU with no wake-ups except the 5 s heartbeat
- [x] Docs: DESIGN §15 · docs/CI-CD.md · CHANGELOG · CHECKLIST
- **Notes:** Owner's answers (2026-12-20): the tool starts `LaunchDeck.exe` through the supervisor, so the heartbeat counts; only the agent is judged, and the supervisor's numbers are printed; the busy case is a spinning stand-in (`perf-smoke --spin`), so the shipped exe has no test code; it runs on both forges. The jobs are 10 `cmd` scripts, 8 scheduled six hours ahead with `catch_up = "skip"` and 2 manual. The vault is made with a this-PC key (ADR-016), and the tool waits for the agent's "vault unlocked on this PC without asking" line (at most 60 s), then 15 s more. CPU is a share of four cores' time over the window, and MB are MiB. The tool also fails if the HKCU `Run` value changed. Tests: `launchdeck-platform-win` `process::tests` (own memory and CPU seen, a child found by its parent, a gone process is an error); `perf-smoke` lib tests (four-core share, the 20 % margin, which limit failed) and `tests/budget.rs` (the jobs load through `launchdeck_core::jobs::parse`, the set-up folder has the vault and this PC's key and a non-empty folder is refused, a spinning process measured at more than 10 % fails on CPU). Gate on 2026-12-20: fmt, clippy, 348 tests passed / 6 ignored, deny, self-test. App: a release build on `./tmp-data/perf` measured 2.7 MB peak and 15 ms CPU in 60 s (0.007 %); the supervisor 1.7 MB. An earlier run's numbers matched Windows' own counters (`Get-Process`, `Win32_PerfRawData_PerfProc_Process`). Wake-ups, from per-thread context switches over 60 s: the scheduler, runner, history and log threads 0; the UI thread 41 when supervised and 0 with `--agent` alone, so all of it is the heartbeat. Unnamed Windows thread-pool threads appeared and ended in both runs; what starts them wasn't found. CI for `c408a62`: Forgejo run 53 (session 0) measured the agent at 2.5 MB and 0 ms in 60 s, the supervisor 1.6 MB; GitHub run 50579137973, after a re-run (its first attempt failed earlier, at BUG-0003), 2.3 MB and 15 ms (0.007 %), the supervisor 1.4 MB. Both within budget.

### FEAT-0033 · Add a vault entry before the settings app: `--vault-add`
- **State:** Completed · **Spec:** docs/DESIGN.md §6.2 · docs/specs/vault.md §3 · ROADMAP Q19, Q22 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0020
- [x] `LaunchDeck.exe --vault-add` finds the running agent and hands over (like a second launch); the agent opens its own add-entry window, so no secret crosses processes
- [x] The window adds a `container` (volume, password and/or keyfile read from a file, PIM, hash, notes) or a `generic_secret`; secrets are read into zeroizing buffers and the controls cleared after
- [x] With no agent running, `--vault-add` says so and exits non-zero
- [x] Test: the entry built from the window's fields; a keyfile over 1 MiB refused; hand-over message sent
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — add a test container entry (test password fixture, test keyfile), restart, and the entry is there
- [x] Docs: DESIGN §3 · §6.2 · CHANGELOG · CHECKLIST
- **Notes:** Owner's answers (2026-12-20): a locked or missing vault opens the unlock (or create) window first, then the add window; an id already used is refused and the window stays open (changing an entry is the M3 Vault page's, not a bug here); a container's password is typed twice; the hash is a dropdown. Hashes offered: Any (the field left out, VeraCrypt tries each), SHA-512, SHA-256, Whirlpool, Streebog, as VeraCrypt 1.25.9's command-line help and release notes list them; RIPEMD-160 is left out because 1.26 dropped it, and BLAKE2s because 1.25.9's docs don't list it.
  - Built: `WM_VAULT_ADD`, posted with no payload by `tray::hand_over_vault_add` (which also lets the agent take the foreground); `UiEvent::VaultAdd`; the vault window's add mode (`vault_window::open_add_entry`, `NewEntry`, Browse through the shell's file dialog, for which `tray::run` now initialises COM on the UI thread); `apps/launchdeck/src/vault_add.rs` (`prepare` checks the fields on the UI thread; `add_entry` reads the keyfile in one bounded read, checks the id against the vault, puts and saves on the vault worker, and takes the entry out again if the save fails). Locking the vault closes the add window. While the worker has the vault, runs asking for an entry wait.
  - Secrets: passwords, the value and notes are read into zeroizing buffers and become `SecretString`s; the fields keep what was typed until the window closes (on save, cancel or a lock), so a refusal doesn't make the user retype everything; mismatched passwords are cleared at once. The keyfile becomes a `SecretSlice` sized exactly.
  - Tests: `vault_add::tests` (field checks; a container with its keyfile, PIM and hash saved and read back; 1 MiB kept, 1 MiB + 1 refused, a missing keyfile refused, nothing written; an id already used refused with the first entry kept; a failed save leaves the vault unchanged); `cli` (`--vault-add`, refused with `--data-dir`, `--safe-mode` or another mode); `tray::tests::a_hand_over_with_no_window_to_take_it_says_so` (a class nothing registers, so a running agent is never posted to).
  - **Test box left open:** the hand-over is tested only where no window takes it, and the entry is tested from a `NewEntry` built in code, not read from the window (`vault_window::new_entry`). Both need a window, which a test may not open (testing.md); both were checked in the app. Closing the box as it stands needs the owner's word, or a change request narrowing it.
  - "Controls cleared after" means when the window closes: on a save, a cancel or a lock, the window and its fields are destroyed. Until then a refused entry keeps what was typed, except mismatched passwords, cleared at once, and the fields an entry-type switch hides, cleared when hidden.
  - The review (2026-12-20) found and these were fixed: the keyfile buffer grew while reading, which would leave freed copies of the key (now sized for the most it reads); a keyfile path that isn't a plain file (a pipe, a folder) is refused before it's opened, so the worker can't block holding the vault; a `--vault-add` arriving while a save ran after its window closed was dropped (now opens after the save); a worker that couldn't start closed the window with no word (now it says so, and the vault is locked).
  - An entry's volume path is shown as typed and takes no `{LD_DRIVE}`: mounts use the job's `volume` (which does), not the entry's.
  - Docs: DESIGN §3 has the flag; §6.2 needed no change, since the add window is described in docs/specs/vault.md §3 and its hashes in §4.4.
  - Gate on 2026-12-20, after the app-check and review fixes: fmt, clippy, 355 tests passed / 6 ignored, deny, self-test.
  - App on `./tmp-data/vault-add` (debug build, under the supervisor): `--vault-add` with no agent printed the message and exited 1; with the agent it exited 0 and the create window opened (no vault yet), and after the owner created the vault the add window followed. An empty id was refused (owner). Checked by me: an id with nothing else refused ("a password, a keyfile or both"); the 1 MiB + 1 keyfile refused, with the message now fully shown; a keyfile-only container (`T:\test.hc`, `test.key`, PIM 485) saved, logged as "vault entry added: test-container"; the same id refused as already used; Cancel closed the window; after a restart the vault unlocked with 1 entry; no `test-password` in any log. Fixed on the way: the status line cut off a long keyfile path's message (now cut in the middle and given three lines).
  - **Open (App box):** a container with a test password typed twice, and the mismatch refusal, in the running app (a password field can only be typed by a person); the light theme and 150 %; Lock Vault while the add window is open.
  - **App box closed 2026-12-21** (debug build, scratch folder `tmp-data\vault-add-pw`, `theme = "light"`, a `make_test_vault` vault unlocked on this PC): `--vault-add` from a shell opened the add window. The owner typed `test-password-pw-check` and a different confirmation: refused, logged "The two passwords don't match. Type them again.". Typed twice alike with the keyfile `tmp-data\vault-add-keys\test.key` chosen through Browse: logged "vault entry added: test-pw-container". The window opened again, and Lock Vault from the tray closed it ("the add-entry window closed because the vault locked"). After a restart the vault unlocked with 4 entries (3 + 1). No `test-password` text in any file under the data folder. The window was shown in the light theme and the owner raised nothing; 150 % is left for FEAT-0034's check.
  - **Test box closed on the owner's word, 2026-12-21:** the parts a test can't reach without a window (the hand-over reaching a running agent, and `vault_window::new_entry` reading the fields) stand on the app checks of 2026-12-20 and 2026-12-21; the rest is covered by `vault_add::tests`, `cli` and `tray::tests`. Completed 2026-12-21.

### FEAT-0034 · Dark, Light and System themes for the vault windows and the tray menu
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.5 · §10.3 · ROADMAP Q25 · ADR-032 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0020
- [x] `[ui] theme = "dark" | "light" | "system"` in `config.toml`, **dark** by default; an unknown value is a config error naming the file
- [x] Dark: the vault windows get a dark title bar (DWM), dark background, labels, fields and checkbox text, and owner-drawn buttons; the tray menu's items are owner-drawn on a dark background
- [ ] Light keeps Windows' own look; High Contrast always keeps Windows' colours, whatever the setting
- [x] System follows Windows' app mode, read at start and again on `WM_SETTINGCHANGE`, without polling; open windows change with it
- [x] Only documented Win32 calls (Q25); the theme is a UI-thread setting with no Win32 call inside a state closure
- [x] Test: the setting parses with its default; the choice resolves to dark or Windows' look for each setting, app mode and High Contrast
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: `--data-dir ./tmp-data` — each theme on the create, unlock and recovery-key windows and on the tray menu (greyed and ticked items too); `system` follows a switch in Windows Settings while a window is open; 150 % DPI
- [ ] Docs: DESIGN §5.5 · §10.3 · ROADMAP Q25 · ADR-032 · CHANGELOG · CHECKLIST
- **Notes:** Asked for by the owner on 2026-12-16 while FEAT-0020 was open; not on the M1 roadmap list, filed under M1 on the same branch at the owner's choice. The settings app (M3) will offer the same setting as a dropdown. **Checked so far, 2026-12-16, debug build on fresh scratch folders (the same `jobs.toml` as `tmp-data`, so the create window opens at start):** `dark` (the default) gave a dark title bar, background, labels, fields and checkboxes, owner-drawn Create and Cancel with the accent border on Create, and the mismatch line in light text; the recovery-key window was dark, with Done greyed until the box was ticked. `light` looked exactly like Windows' own window. `system` came out dark with Windows in dark app mode (logged `theme System: dark`). The first dark run showed the fields and checkboxes vanish after a moment: the window lacked `WS_CLIPCHILDREN`, so the background fill covered them; fixed. Gate green after the fix (106 tests). After the advisor's check: menu items are inserted with `InsertMenuItemW` and keep their text while owner-drawn (a new test reads all six labels back from the dark menu), and the button type changes through `BM_SETSTYLE`; gate green again (107 tests), the dark window drew correctly again, and Enter with Cancel focused (checked: focus id 2, still `BS_OWNERDRAW`) closed the window instead of submitting. **With the owner, 2026-12-16, `tmp-data` with `theme = "system"` (Windows dark):** the log shows Pause All (`pause all: true`), Lock Vault (`vault locked: Lock Vault chosen`), Open Settings and Exit all chosen from the drawn menu, and the agent stopped; no unlock line, so Unlock Vault… with the password was not reached; the owner reported that the dark menu (separator, hover, the Pause All tick, greyed items) and the switch of an open window to Light and back all looked right. **Not yet checked:** High Contrast (so the Light/High Contrast box stays open), 150 %/200 % DPI, and Unlock Vault… with the password after a tray lock (FEAT-0020's open check). **2026-12-20:** with the code, tests and docs done, the remaining checks were set up on scratch folders (`theme-light`, `theme-unlock`, `theme-system`); the light create window was seen to look like Windows' own; the owner chose to go on without the rest, so High Contrast, 150 %, `system` following a switch, and the recovery-key, unlock and add windows in light stay unchecked, and the Light/High Contrast and App boxes stay open. **2026-12-22, `tmp-data/theme-check` with `theme = "light"`, no vault, with the owner:** the log shows "theme Light: Windows' own look", the vault created with a recovery key, the recovery key confirmed and the add window closed without saving; the owner reports the create, recovery-key and add windows and the tray menu all looked like Windows' own. The owner then reported the unlock window right, but the log showed no Lock Vault and no unlock (the only later menu use closed with nothing chosen), so the unlock window in light is not counted as seen. The owner chose to skip 150 % and High Contrast. **Still not checked:** High Contrast, 150 %/200 %, and the unlock window in light. **Docs box:** DESIGN §5.5 and §10.3, ROADMAP Q25, ADR-032 and the CHANGELOG line are in place; it stays open only because CHECKLIST has no line for the theme yet, which is added once the App box closes. **2026-12-22, later, `tmp-data/unlock-check` (light):** the unlock window was seen in light by the owner and the log shows its unlocks, wrong passwords included, so only High Contrast and 150 %/200 % are left for the App box.

### FEAT-0036 · The tray's Run Job menu
- **State:** Completed · **Spec:** docs/DESIGN.md §5.5 · .claude/rules/ui.md · docs/specs/runner.md · ROADMAP Q39 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0024, FEAT-0034
- [x] **Run Job ▸** in the tray menu lists the enabled jobs by name, in `jobs.toml` order; with none it is disabled, not hidden
- [x] Choosing one sends a manual trigger to the scheduler; the UI thread never waits for the run
- [x] The submenu follows the theme (owner-drawn in dark, ADR-032), and a long job name is cut in the middle
- [x] Test: the menu's items from a job list; the event carries the job's id
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a failing job run from the menu is tried once and not retried; a job that is still running says so in the log; dark and light, 100 % and 150 %
- [x] Docs: DESIGN §5.5 · CHANGELOG · CHECKLIST
- **Notes:** Filed 2026-12-18 from ROADMAP question 39: FEAT-0024 built manual runs in the engine, and nothing in the app can start one until this menu exists (`--run` waits for the IPC pipe). Closing it also closes the manual half of FEAT-0024's App box. **Built, 2026-12-18:** `tray.rs` has the **Run Job** item with a submenu of the enabled jobs (`Ui::set_jobs`, set once when the tray is ready), `UiEvent::RunJob` with the job's id, and `job_label`, which cuts a name over 48 characters in the middle and doubles `&`; the agent sends `Message::Trigger` with `Manual`, a push and a notify, so the UI thread doesn't wait. In a dark menu the submenu's items are owner-drawn like the rest, and the item draws its own `›` and fences its rectangle off (`ExcludeClipRect`), because Windows draws a submenu's arrow itself afterwards, in a colour that doesn't show on the dark background. **Tests (4 new, 185 in the workspace; none opens a window):** the submenu's labels and ids in order in both themes, the greyed item with no submenu for an empty list, the middle cut, and the id behind a chosen item. **Review (`rust-reviewer`), 2026-12-18:** no must-fix; fixed a submenu handle left behind if its insert failed, and the labels kept after the menu closed. Left: a name with `&` is measured one character wide of what is drawn; the cut is by character, not grapheme; with hundreds of jobs Windows' own scroll arrows would be light in a dark menu (not seen); the chosen item is looked up in the live list, which can't change while the menu is open today (jobs are loaded once) but must be a snapshot once jobs can be reloaded (M3). **Open boxes:** the second, the theme and the App box all need the menu used on screen, which I can't do: nobody has yet clicked it. So "choosing one sends a manual trigger" is built and the id lookup is tested, but the path from a click to a run hasn't been seen, nor the dark submenu, the arrow, light mode or 150 %. **Used on screen by the owner, 2026-12-18** (debug build, scratch data folder, three enabled jobs and one disabled); what follows is what the logs show, not what the menu looked like. Each click logged "run job chosen in the tray" with the job's id and the run started within 11 ms: `j-fail` was tried once and ended "failed for good after 1 attempt (a run started by hand isn't retried): exit code 3"; the job with the 79-character name ran and succeeded; the one-minute job started and Exit cancelled it within 0.1 s. That closes the second box. **Still open:** the one-minute job was chosen once, not twice, so the "still going" line wasn't seen from the menu; and the logs can't say how the submenu looked. The owner's word, 2026-12-18: the submenu was dark and readable. Not confirmed: the single arrow on Run Job, the name cut in the middle and the single `&`. Not checked: the light theme and 150 %. So the theme box and the App box stay open. **Second check by the owner, 2026-12-18, dark theme:** the one-minute job chosen four times in a minute ran once, and each later click logged "not started (manual): its earlier run is still going"; the first run then ended in success. The owner reports the single arrow on Run Job, the name cut in the middle, the single `&` and 150 % all right (the log shows the tray icon re-added twice during the check, as a scaling change does). **Left:** the light theme. FEAT-0024's App box: its manual half (one attempt, no retry) is now seen; its other parts are as its own Notes say. **Light theme, owner, 2026-12-18:** the agent restarted with `theme = "light"` (log: "theme Light: Windows' own look"); the owner reports the menu and submenu right. Every box is ticked: Completed 2026-12-18. The looks are the owner's report; the runs are from the logs.

### FEAT-0015 · Check: a real TrueCrypt volume mounts with `/tc` under installed VeraCrypt 1.25.9
- **State:** Pending · **Spec:** docs/DESIGN.md §5.3 · ADR-023 · **Milestone:** M1
- **Depends on:** FEAT-0006
- [ ] A TrueCrypt-format volume mounts unelevated through installed 1.25.9 with `/tc /q /s`, with no UAC prompt; record its exit code and time
- [ ] The same volume without `/tc` fails (exit 1), so a job that forgets `truecrypt = true` gets a clear error
- [ ] Test: the result, recorded in ADR-023
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: by hand, on a throwaway TrueCrypt volume, or on one of the owner's volumes mounted by the owner
- [ ] Docs: ADR-023 · DESIGN §5.3 · CHANGELOG · CHECKLIST
- **Notes:** Deferred from FEAT-0006 by the owner on 2026-12-15. VeraCrypt can't create TrueCrypt-format volumes, so a test volume needs TrueCrypt itself, or the check is made by the owner on a real volume. Only `/tc` acceptance (1.25.9) and its rejection (1.26) were measured in M0.

### BUG-0001 · The scheduler thread wakes with nothing to do after a spurious wake-up
- **State:** Completed · **Spec:** docs/specs/scheduler.md · DESIGN §4, §15 (no wake-ups between due times) · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Source:** the gate, 2026-12-19: `with_nothing_planned_the_thread_waits_for_messages_only` failed once ("it kept waking", 3 clock reads instead of 2), with no change to the scheduler
- [x] Test: `a_wake_with_nothing_in_the_inbox_keeps_waiting` notifies the condition variable with an empty inbox; before the fix the timed wait returned after 51 ms of 400
- [x] Fix: `Shared::wait` uses `wait_timeout_while` / `wait_while` on an empty inbox, so only a message or the time ends a wait
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: n/a beyond the gate: an extra wake-up isn't visible, only counted. The fixed scheduler ran FEAT-0031's app check (a startup job with its retries, manual runs, the daily digest) with nothing out of place
- [x] Docs: CHANGELOG · GOTCHAS
- **Notes:** `Condvar::wait` and `wait_timeout` may return with no notify (std documents spurious wake-ups). The thread then read the clock and planned again with nothing due: harmless for runs, but a wake-up the budget forbids (DESIGN §15), and the existing test caught it now and then. **Gate, 2026-12-19:** all five commands exit 0 (339 passed / 6 ignored). Completed 2026-12-19.

### BUG-0002 · An Open Settings click from the tray menu didn't reach the agent once
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.5 · docs/specs/notifications.md · ADR-028 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Source:** FEAT-0031's app check, 2026-12-19
- [ ] Test: reproduce it: Open Settings from the menu, repeated, with the log open; first find the conditions
- [ ] Fix
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: `--data-dir ./tmp-data`: Open Settings from the menu opens the box every time
- [ ] Docs: CHANGELOG · GOTCHAS
- **Notes:** The owner chose Open Settings once and nothing was logged ("open settings" is logged at once by the handler), and afterwards no menu and no box of the agent's was open. Minutes before, Run Job from the same menu worked, and minutes after, a double-click posted to the agent's window opened the box. Suspects (guesses): the right-click path is new in FEAT-0031 (`NOTIFYICON_VERSION_4`, `WM_CONTEXTMENU`, `WM_RBUTTONUP` no longer handled), and `add_icon` ignores the result of `NIM_SETVERSION`: if the shell refused version 4, a right-click would come as `WM_RBUTTONUP` and open nothing, though Run Job worked from the same icon. Or the menu closed without a choice. `launchdeck-platform-win` has no logging, so a refused version can't be logged there without a new dependency (ADR); it can be handed to the agent instead.
  - **2026-12-21, logging added so the next occurrence names its case:** the tray hands the agent a `UiEvent` when the shell refuses `NIM_SETVERSION` (logged "the shell refused the tray icon's version 4…") and one every time the menu closes, saying whether an item was chosen and whether `SetForegroundWindow` brought the window forward (logged "tray menu: …"). No new dependency: the agent logs them. A reproduction run on `tmp-data\bug-0002` (owner, 2026-12-21): version 4 accepted; ten Open Settings choices, each logged as chosen with the window forward and followed by "open settings", and the owner saw the box open all ten times. The bug didn't reproduce. Gate green with the logging (355 passed / 6 ignored); the Gate box waits for the fix. **Open:** Test until it recurs with the log in place; then the Fix and App boxes.

### BUG-0003 · The drive-letter share test took over 1 s on GitHub's hosted runner
- **State:** In-Progress · **Spec:** docs/DESIGN.md §5.2 · ADR-025 · **Milestone:** M1
- **Branch:** feat/m1-job-engine
- **Source:** GitHub CI run 50579137973 for `c408a62`, 2026-12-20
- [ ] Test: find which case it was: the letter check was slow, or `\\192.0.2.1` was asked after all (the reachability wait is 2 s)
- [ ] Fix
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] CI: green on both forges
- [ ] Docs: CHANGELOG · GOTCHAS
- **Notes:** `shares::tests::a_letter_something_else_holds_is_refused_before_any_server_is_asked` (`apps/launchdeck/src/shares.rs`) failed on `assert!(started.elapsed() < Duration::from_secs(1))`, the test's proof that no server was asked. It passes locally, on Forgejo, and on every earlier GitHub run. The assert prints neither the time nor the outcome, and it comes before the outcome checks, so the failure can't say which case it was. Changing the test needs the owner's OK. The failed job was re-run on 2026-12-20 and passed, so the failure doesn't reproduce on demand.
  - **2026-12-20, the test now says which case (owner's choice, keeping the 1 s bound):** the outcome is checked first, and the timing assert comes last and prints the time in ms. The refusal (`share::before` → `Refuse`) returns before `reachable` is called, so an outcome of "is in use by" proves no server was asked; a failure of the time alone then means the letter check (`veracrypt::letter`) and Windows' connection list (`wnet::connections`) were slow on that runner. GitHub's log of the failed attempt gives no per-test time: the test ran in parallel with process-spawning tests (PowerShell, timeouts), and its outcome wasn't reached. Gate green after the change (355 passed / 6 ignored). **Open:** the Test box until a run shows the case; then the Fix, which is the owner's call if it's only the time (the bound is a test property, not the product's).

## Backlog

### FEAT-0013 · The exe carries its update source, and release verification checks it
- **State:** Pending · **Spec:** docs/DESIGN.md §16 · ADR-021 · **Milestone:** M5
- [ ] The updater reads `LAUNCHDECK_RELEASE_REPO` at build time (`option_env!`) and embeds `[launchdeck-update-source=<repo url>]` in the exe
- [ ] Remove `-SkipBakedSource` from both release workflows
- [ ] Test: a build with and without the variable; `verify-release.ps1` fails on an exe built for the other forge
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: a release from each forge verifies with the check on
- [ ] Docs: DESIGN §16 · docs/CI-CD.md · CHANGELOG

### FEAT-0016 · Import FreeFileSync batch jobs as Launch Deck sync jobs
- **State:** Pending · **Spec:** docs/DESIGN.md §11 (import), §8.2, §8.3 · **Milestone:** M3
- **Depends on:** the M2 sync engine and the M3 Jobs page (their items are filed when those milestones start)
- [ ] Read `.ffs_batch` files (XML format 23): the folder pair, compare variant, ignore time shift, sync direction (both the `Differences` and the `Changes` form), deletion policy, include and exclude filters, size filters, and the error retry count and delay
- [ ] Group batch files with the same source and the same filters into one job with several targets; a `.cmd` wrapper that calls them can be given as the grouping instead
- [ ] Map: a one-way mirror → `mode = "mirror"`; `TimeAndSize` → `detect = "metadata"`; `IgnoreTimeShift` → `ignore_time_shift = true`; filters → globs. `RecycleBin` and `Permanent` deletion both become versions, and the review says so
- [ ] Anything it can't map (two-way, a versioning folder, a post-sync command, email, a batch with more than one pair) is listed on the review, never silently dropped
- [ ] The review shows every job with its source, targets and filters, and every imported job arrives **disabled** (DESIGN §14)
- [ ] Test: hand-written `.ffs_batch` fixtures with made-up paths (both XML forms, include and exclude filters, one the importer can't map); assert the resulting `jobs.toml`
- [ ] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [ ] App: `--data-dir ./tmp-data` — import the owner's set (28 `.cmd`, 174 `.ffs_batch`) and check the review screen; no run against real targets
- [ ] Docs: DESIGN §11, §8.3 · ADR for the XML parser dependency · README · CHANGELOG · CHECKLIST
- **Notes:** Asked for by the owner on 2026-12-15, to replace their FreeFileSync setup.
  - What the owner's set uses: 174 batch files outside `ARCHIVE`. All compare by time and size with ignore time shift, and each has one folder pair. 162 are mirrors in the `Differences` form with Recycle Bin deletion; 12 use the `Changes` form with permanent deletion. 131 have an include list, and 32 have excludes. Sources are on K: and D:; targets are on N:, V:, K:, D:, E: and two shares.
  - Their `.cmd` wrappers stop every target when one is missing. Launch Deck checks each target on its own (§8.4).
  - The owner's real files are never copied into the repository as fixtures.

### FEAT-0035 · The `network_name` condition
- **State:** Completed · **Spec:** docs/DESIGN.md §4.3 · docs/specs/scheduler.md §5.3 · ROADMAP Q31
- **Branch:** feat/m1-job-engine
- **Depends on:** FEAT-0023
- [x] The connected networks' names from Windows' network list, in `launchdeck-platform-win`
- [x] The condition is true when one of them matches, ignoring case; `jobs.toml` accepts `network_name` again
- [x] Test: the rule over a fake probe; the loader accepts the key
- [x] Gate: fmt · clippy -D warnings · test --workspace --locked -j 4 · deny check · --self-test
- [x] App: `--data-dir ./tmp-data` — a job with the current network's name fires, and one with another name is `skipped`
- [x] Docs: DESIGN §4.3 · docs/specs/jobs.md · docs/specs/scheduler.md · CHANGELOG
- **Notes:** Filed 2026-12-17 from ROADMAP question 31: until this is built, a job that sets `network_name` is refused at load rather than loaded with a condition nothing checks. **Built 2026-12-22**, on `feat/m1-job-engine` at the owner's choice (backlog, not on the M1 list). The owner decided: the name is the profile name Windows' network list shows, not the Wi-Fi SSID; when Windows doesn't give the list the run is `skipped`; the loader test that asserted the refusal is replaced by one that the key loads and an empty name is refused. `system::network_names()` asks `INetworkListManager` for the connected networks, with COM set up and taken down around the call on the runner thread; one new `windows` feature, no new dependency, no ADR. **Tests:** the rule over a fake probe (a match in another case, another network, no network, no list, part of a name), the loader, and the Windows call made twice on one thread. **Gate:** fmt, clippy, 357 tests passed (6 ignored as before), deny, self-test, all exit 0. **App check, debug build on `tmp-data/network-check`:** a startup job naming this PC's Wi-Fi in another case ran, one naming the connected VPN (Tailscale) ran, and one naming another network was `skipped`, its reason listing the connected networks. **Review (`rust-reviewer`):** no must-fix. Left as they are: a failed list gives no error code in the log; one network whose name can't be read drops the whole list (the run is skipped); a name with a space at its end loads and never matches; the platform test depends on the PC's networks and passes when there is no list; the skip reason puts every connected network's name into the log and the run history (kept: the owner's choice, 2026-12-22, because it makes a mistyped name easy to spot).

Milestones M1–M5 are filed with `/milestone M<n> start` when they begin.
