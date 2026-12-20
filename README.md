<p align="center"><img src="assets/icon/launchdeck-128.png" width="128" height="128" alt="Launch Deck icon"></p>

# Launch Deck

Launch Deck is a portable, tray-resident automation utility for Windows,
written in Rust. At logon it unlocks your VeraCrypt containers with passwords
kept in its own encrypted vault, connects your network shares with the
credentials Windows already stores, keeps folders in sync between local
drives, containers and shares, and runs your scripts and mouse macros on a
schedule, in real time or at startup. All of its data lives in a
`LaunchDeckData/` folder next to the executable.

**Status: milestone M0** (foundation and platform spikes) is under way. The
Cargo workspace builds, but the app does nothing useful yet. What is planned, and how far it has got, is in
[docs/ROADMAP.md](docs/ROADMAP.md) and [docs/CHECKLIST.md](docs/CHECKLIST.md).

## What it will do

- **Secure start:** mount VeraCrypt volumes at logon from an encrypted vault
  (Argon2id + XChaCha20-Poly1305). The vault opens with your master password
  once on each PC and then unlocks without asking there. Shares connect using
  Windows Credential Manager — Launch Deck never stores network passwords.
- **Sync** between folders, mounted containers and network shares: Mirror,
  Contribute, Backup and Two-way; whole folders, single files, file types or
  patterns; one source to many targets; scheduled or real time.
- **Sync you can trust:** dry-run previews, a guard against mass deletions, a
  check that the target is really the right disk, and deleted or overwritten
  files kept in a versions folder instead of being destroyed.
- **Script macros** in cmd, batch, PowerShell, Python, Node.js, Java, cargo or
  any interpreter you register — at startup, on a schedule, on a hotkey, after
  another job or when a folder changes — with timeouts and captured output.
- **Mouse macros:** record clicks, review every step's coordinates and timing
  in a table before saving, then play them once, on an interval or as an
  anti-idle clicker. A no-input "keep awake" mode too.
- **Retries:** 3 for a scheduled run, 5 for a real-time one, with a delay you
  set.
- **Logs by category, a run history, and a daily notice** listing what failed
  today and yesterday, by job type.
- **A supervisor** that restarts Launch Deck after a crash or a hang, falls back to a safe mode after a crash loop, and finishes any
  startup step that hadn't completed, without mounting anything twice.

## Portable

Everything lives in `LaunchDeckData/` beside the exe: settings, jobs, the
vault, sync state, run history and logs. Copy the folder (or carry it on a USB
stick) and your setup comes with it; paths on the stick itself follow it even
when its drive letter changes. The one thing written outside it is the HKCU
`Run` value for *Start with Windows*, and only while that option is on. If the
folder is not writable (for example under `Program Files`), Launch Deck says so
and exits rather than writing anywhere else.

## Documents

| Document | What it covers |
|---|---|
| [docs/PROPOSAL.md](docs/PROPOSAL.md) | Goals, non-goals, features, risks |
| [docs/DESIGN.md](docs/DESIGN.md) | Architecture, jobs and triggers, Windows platform layer, vault, secure mounts, sync engine, macros, data folder, settings app, supervisor, logging and digest, security model, performance budget |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Milestones M0–M5 and the open questions |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Architecture decision records |
| [docs/TASKS.md](docs/TASKS.md) | The work ledger |
| [docs/CHECKLIST.md](docs/CHECKLIST.md) | Milestone progress |
| [docs/CHANGELOG.md](docs/CHANGELOG.md) | What changed |
| [docs/GOTCHAS.md](docs/GOTCHAS.md) | Known traps and their fixes |
| [docs/CI-CD.md](docs/CI-CD.md) | CI on Forgejo and GitHub, releases, and the setup guide for keys and tokens |
| [keys/README.md](keys/README.md) | The release-signing key: making, storing and rotating it |
| [CLAUDE.md](CLAUDE.md) and [.claude/](.claude/README.md) | Instructions for Claude Code sessions working on this repository |

## Requirements (planned)

- Windows 11 or Windows 10 22H2, x64.
- [VeraCrypt](https://www.veracrypt.fr/) 1.26 or later for secure mounts,
  installed or portable.
- The script runtimes you want to use (Python, Node.js, Java, cargo,
  PowerShell 7), installed or on `PATH`.
- English only.

## Build and run (from M0)

From M0 the workspace exists. `--help` lists what works so far:

```powershell
cargo build --release -p launchdeck
```

```powershell
cargo run -p launchdeck -- --data-dir ./tmp-data
```

```powershell
cargo run -p launchdeck -- --self-test
```

That run puts Launch Deck in the tray; right-click its icon and choose **Exit**
to stop it. Always develop against a scratch `--data-dir`, so a real
`LaunchDeckData/` is never touched.

A release `LaunchDeck.exe` is a windowed program, so PowerShell doesn't wait for
it and its output can land after the next prompt. Pipe it to wait:

```powershell
.\LaunchDeck.exe --self-test | Out-Host
```

To add a container's password or keyfile, or a secret for scripts, to the
vault before the settings app exists, run this while Launch Deck is running.
It opens Launch Deck's own window for it; nothing secret goes on the command
line:

```powershell
.\LaunchDeck.exe --vault-add
```

To check the idle budget (DESIGN §15) on a release build, give `perf-smoke` a
folder that doesn't exist yet, inside `tmp-data` so git ignores it (delete it
before the next run). It runs for about 90 s, and needs no other Launch Deck
running in your session, since a second copy hands over to the first:

```powershell
cargo build --release -p launchdeck -p perf-smoke
```

```powershell
.\target\release\perf-smoke.exe --exe .\target\release\LaunchDeck.exe --data-dir .\tmp-data\perf
```

## Restrictions and non-goals

- No CRDT or Operational Transformation sync: those merge edits inside one
  document, not files between folders. Rolling-checksum delta transfer comes
  later (M5).
- Mouse macros only; no keyboard recording.
- Starts at user logon, not before it (no Windows service in v1).
- Drives VeraCrypt; doesn't replace it. TrueCrypt volumes need VeraCrypt
  1.25.9 or older installed (1.26 dropped TrueCrypt mode), and only one
  VeraCrypt version can run on a PC.
- Unattended mounts need VeraCrypt installed (its installer asks for admin
  rights once). A portable VeraCrypt works too, but shows a UAC prompt for
  every mount. Launch Deck itself and your scripts never run elevated.
- No cloud storage APIs; targets are paths.
- Windows only in v1.
- No telemetry, no analytics, no crash upload.

## Licence

MIT — see [LICENSE](LICENSE).
