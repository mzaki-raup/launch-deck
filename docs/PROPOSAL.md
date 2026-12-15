# Launch Deck — Proposal

> Status: Draft v0.1 · 2026-12-13
> Companion docs: [DESIGN.md](DESIGN.md) (architecture and specs) · [ROADMAP.md](ROADMAP.md) (milestones, and the open questions with the owner's answers)
> Source idea: [../Ideas.md](../Ideas.md)

## 1. Summary

Launch Deck is a **portable, tray-resident automation utility for Windows, written in Rust**. It does three jobs that people normally stitch together from batch files, Task Scheduler entries and a sync tool:

- **Secure start.** At Windows logon it unlocks your encrypted containers (VeraCrypt) with passwords kept in its own encrypted vault, and connects the network shares you use with the credentials Windows already stores.
- **Sync.** It keeps files and folders in step between local folders, mounted secure containers and network shares: mirror, backup or two-way, one source to many targets, on a schedule or in real time.
- **Macros.** It runs your scripts (cmd, batch, PowerShell, Python, Node, Java, cargo and others) at startup, on a schedule or on a trigger, and it records and replays mouse macros such as an anti-idle clicker.

Everything (settings, vault, sync state, logs) lives in `LaunchDeckData\` next to the executable. Copy the folder and the exe to a USB stick or another PC and your setup goes with it.

## 2. Problem

Doing this today takes several tools, none of which know about the others:

- Mounting a VeraCrypt volume at logon means a script with the password in plain text, or typing it every time.
- Sync tools don't know that their target is an encrypted container that isn't mounted yet, or a share that isn't connected yet, so the first run after logon fails.
- Task Scheduler can run scripts, but failures are buried in its history, and nothing tells you that last night's backup failed.
- Macro and auto-click tools are separate apps, often closed source, and often heavier than the job needs.
- Most of these tools install themselves into the system, so they don't travel with a portable setup.

Launch Deck puts the chain in one small, portable process: **unlock → connect → sync → run**, with dependencies between the steps, retries, logs and a daily "what failed" notice.

## 3. Goals

| # | Goal | How we measure it |
|---|------|-------------------|
| G1 | **Lightweight** | Idle in the tray with 10 jobs configured: **< 20 MB RAM** (private working set), **< 0.2 % CPU** on a 4-core machine, **no GPU use**. No polling loop when nothing is due. |
| G2 | **Portable** | One `LaunchDeck.exe` plus `LaunchDeckData\`. No installer and no fallback data location. The only write outside the folder is the opt-in autostart entry (ADR-023 dropped the mount-helper task). VeraCrypt itself is installed by the user (ADR-023). |
| G3 | **Secrets stay secret** | Container passwords are stored only in the vault, encrypted with a key derived from the master password (Argon2id + XChaCha20-Poly1305). No secret is ever written to a log, a crash report, a config file or an export. Network passwords are never stored by Launch Deck at all; Windows Credential Manager keeps them. |
| G4 | **Unattended start** | With *Start with Windows* on: unlock, mount and connect finish within **10 s** of logon with no password prompt — the vault unlocks without asking on a PC where it has been opened once (decided, Q1). On a new PC the master password is asked once. Mounts need no prompt with installed VeraCrypt (ADR-023); a portable VeraCrypt prompts for UAC on each mount. |
| G5 | **Sync you can trust** | No silent data loss: deletions are versioned, not destroyed; a run that would delete more than a set share of the target stops and asks; every run can be previewed as a dry run first. |
| G6 | **Fails loudly, retries sensibly** | A failing scheduled run retries up to **3** times, a real-time one up to **5**, with a user-set delay. Every failure is logged, and a daily digest tells you about today's and yesterday's errors per job type. |
| G7 | **Resilient** | After a crash the supervisor restarts the agent in **< 2 s**, and any startup step that hadn't finished (for example a mount) runs again. A crash loop drops into safe mode instead of looping. |
| G8 | **Many script runtimes** | cmd, batch, PowerShell (5 and 7), Python, Node.js, Java, cargo and any other interpreter the user registers, with a timeout and captured output. |
| G9 | **Observable** | Logs by category (activity, error, sync, macro, mount, vault, scheduler, supervisor, ...) plus a run history per job, viewable in the settings app. Nothing is uploaded. |

## 4. Non-goals (v1)

- **CRDTs and Operational Transformation.** The idea lists them, but they solve a different problem: merging concurrent edits *inside* one document (a shared text, a JSON tree), with every editor running the algorithm. File sync between folders sees whole files changed by programs that know nothing about Launch Deck, so there is nothing for a CRDT or OT to merge. What two-way sync needs is a **state database and a conflict policy**, which v1 has (DESIGN §8.5). A per-format merge (for example a text merge for `.md` files) could come later; it would still not be CRDT or OT.
- **Rolling-checksum delta transfer in the first sync release.** It pays off only for large files that change a little, and over SMB the source of the remote blocks is the share itself, so a naive rsync costs a full read anyway. It comes in M5 as an opt-in, block-level delta against stored signatures (DESIGN §8.7).
- **Keyboard recording.** Recording keystrokes is keylogger behaviour: it captures passwords, and antivirus treats it as such. v1 records and replays the **mouse** only, as the idea describes. Decided (Q8): later versions may add typed "send keys" steps, never a keyboard recorder.
- **Running before logon.** That needs a Windows service, which needs an installer and admin rights. Launch Deck starts at user logon.
- **Its own encryption format for containers.** Launch Deck drives VeraCrypt; it does not replace it.
- **Cloud storage APIs** (OneDrive, Google Drive, S3). Targets are file-system paths: local, mounted, or UNC/mapped shares. A cloud folder that appears as a local path works as a local path.
- **macOS and Linux.** Platform code sits behind one crate, but v1 is Windows only.
- **Telemetry.** Nothing is ever uploaded.

## 5. Target platform

- **Windows 11 22H2+** and **Windows 10 22H2**, x64 (decided, Q10). English only (Q12).
- VeraCrypt 1.26+ installed separately (Launch Deck finds it, or the user points at a portable copy).
- Script runtimes installed separately; Launch Deck finds them on `PATH` or at a path the user sets.

## 6. Users

1. **Privacy-minded users** who keep work or personal data in VeraCrypt containers and want them mounted at logon without a password in a batch file.
2. **Home-lab and small-office users** who back up to a NAS or between drives and want to know when it fails.
3. **Power users** who automate their PC with scripts and want one place to schedule them, see their output and get told when they break.
4. **People with a portable toolkit** on a USB drive, who need their setup to work on whichever PC they plug into.

## 7. Feature overview

From [Ideas.md](../Ideas.md), plus suggestions.

**Core**

- Tray-resident background agent with a settings app opened on demand.
- **Start with Windows** (optional, per-user, no admin) and a **startup sequence**: unlock the vault → mount containers → connect shares → run startup jobs, in dependency order.
- **Supervisor** that restarts the agent after a crash or hang and resumes any unfinished startup step, with crash-loop detection and safe mode.
- **Jobs** of three kinds (mount, sync, macro), each with **triggers**: at startup, on a schedule, in real time (a file change), on a hotkey, after another job, or by hand.
- **Retry policy:** 3 attempts per scheduled run, 5 for real-time, with a user-set delay for each.
- **Logs** by category, a **run history** per job, and a **daily error digest** by job type for today and yesterday.

**Vault and secure mounts**

- A vault file in `LaunchDeckData\` holding container passwords and keyfile references, encrypted under the master password.
- Mount and dismount VeraCrypt volumes (file containers and partitions) at a chosen drive letter, with the options VeraCrypt's command line offers (read-only, removable, PIM, hash, keyfiles).
- Auto-dismount on exit and, optionally, on lock or sleep; a "dismount all" item in the tray.
- Network shares connected using credentials saved in Windows Credential Manager; Launch Deck never stores network passwords itself.

**Sync**

- **Modes:** Mirror (one-way, target becomes an exact copy), Contribute (one-way, nothing deleted on the target), Backup (Contribute plus versioned copies of overwritten files), Two-way (changes on either side, with a conflict policy).
- **Selection:** a whole folder, individual files, file types, or include/exclude patterns, with size and age filters.
- **One source to many targets** per job.
- **Change detection:** metadata (size and modified time), then content hash where metadata is ambiguous or the user asks for it, with a per-job state database so two-way sync knows what changed since last time.
- **Triggers:** a schedule per job, or real time (file-change notification, with a polling fallback for network shares).
- **Safety:** dry-run preview, mass-deletion guard, deleted and overwritten files kept in a versions folder with a retention period, atomic writes, and a check that the target is the right one (a mount that didn't happen must not turn a mirror into "delete everything").
- **Later (M5):** block-level delta for large files.

**Macros**

- **Script macros**: cmd, batch, PowerShell 5/7, Python, Node.js, Java (`.java` and `.jar`), cargo (`cargo run` / `cargo script`), plus any user-registered interpreter. Arguments, working folder, environment, timeout, "hidden" or "visible" console, and output captured to the log.
- **Input macros**: record mouse clicks (left, right, middle, double) at screen coordinates, with the delays between them; review and edit the steps in a table (coordinate, button, interval, repeat) before saving; play once, N times, on an interval, or until stopped.
- **Keep-awake / anti-idle**: an auto-clicker on an interval, or a no-input "keep the PC awake" mode that tells Windows not to sleep or lock.
- Global **stop hotkey** for any running input macro.

**Suggested extras** (Claude's suggestions, not in the original idea list)

- **Conditions** on any job: only on AC power, only when a path or host is reachable, only when the PC is idle, only on a given network.
- **Portable path tokens** (`{LD_DRIVE}`, `{LD_DATA}`, `{USERPROFILE}`) so jobs keep working when the USB drive gets a different letter.
- **Panic dismount**: one hotkey dismounts every container and stops every job.
- **Auto-lock the vault** after a period of inactivity, and on Windows lock.
- **Command line control**: `LaunchDeck.exe --run "<job>"` so other tools can trigger jobs.
- **Pause all** (for a presentation or a game), and **pause on battery** for sync.
- **Bandwidth limit** per sync job for slow links.
- **Run history export** to CSV.
- **Settings export and import** (without the vault, or with it, still encrypted).
- **Job templates**: "mount and back up", "mirror to NAS nightly", "keep awake while on AC".

## 8. Key risks

| Risk | Mitigation |
|------|------------|
| VeraCrypt mounting may need elevation, which the HKCU `Run` autostart cannot provide | **Settled by spike 1 (ADR-023):** installed VeraCrypt mounts unelevated with no prompt; portable VeraCrypt prompts on every mount. Launch Deck requires installed VeraCrypt for unattended mounts and never elevates itself. |
| The VeraCrypt command line takes the password as an argument, visible to other processes of the same user | **Measured (spike 2):** any program running as the user can read it for the whole VeraCrypt run (1.5 s for a mount, 12.8 s for a wrong password), and a PC that audits command lines (Windows auditing, Sysmon, EDR) logs it permanently. **Decided (ADR-024):** a volume switched to a keyfile is mounted with its keyfile served over a one-time named pipe, so nothing secret is on the command line; a volume that keeps a password uses `/p`, short-lived, waited on and redacted in logs, and the Mounts page marks it. |
| Unattended unlock and portability pull in opposite directions | Decided (Q1): unlock without asking is the default. The vault key is wrapped with Windows DPAPI per PC and user, so a copied folder asks for the master password once on each new PC and then unlocks silently there. The trade-off (anyone signed in as that user on that PC can use the vault) is stated in the Vault page, which can forget a PC. |
| A mirror to an unmounted or disconnected target deletes everything | Each target records a **target identity marker**; a target without its marker, or an empty source that was not empty last run, stops the job instead of syncing. Plus the mass-deletion guard and the versions folder. |
| File-change notifications are unreliable on network shares | **M0 spike.** Real-time jobs fall back to a periodic scan where the watcher can't be trusted, and the settings app says so. |
| Injected mouse input can't reach elevated windows (UIPI) and may be flagged by antivirus | Mouse only, no keyboard recording, no code injection, signed releases. The macro editor warns when the target window is elevated. |
| Secrets leak through logs or crash reports | Secrets live in `secrecy`/`zeroize` types that have no `Display`; the logger redacts command lines of mount processes; a test greps every log and crash report a test run produces for the test passwords. |
| Missed schedules while the PC was off produce a burst of runs at logon | One catch-up run per missed job at most, after the startup sequence, staggered, configurable per job (decided, Q4). |
| Scope creep from the length of the sync-algorithm list | v1 ships four sync modes with metadata/hash/state change detection. Delta comes in M5; CRDT/OT are non-goals with the reason written down. |

## 9. Success criteria for v1.0

- A fresh PC with the portable folder copied in: enter the master password once at logon, and containers mount, shares connect and startup jobs run, with nothing else to do.
- Mirror, Contribute, Backup and Two-way sync all pass the sync test matrix (DESIGN §18), including a target that is missing at run time, and none of them loses a file.
- A script that fails is retried as configured, logged with its output, and reported in the next daily digest.
- A mouse macro recorded, reviewed and saved plays back at the right coordinates on a 100 % and a 150 % display.
- Killing the agent mid-startup brings it back within 2 s and finishes the startup sequence without mounting anything twice.
- Goals G1–G9 are met and measured in CI with a perf smoke test.
