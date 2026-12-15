# Security and privacy rules

Before changing anything here, read these DESIGN sections:

- [§14](../../docs/DESIGN.md#14-security-model), the security model
- [§6](../../docs/DESIGN.md#6-vault), the vault
- [§8.4](../../docs/DESIGN.md#84-transfer-and-safety), sync safety
- [§13.4](../../docs/DESIGN.md#134-privacy), log privacy

Launch Deck holds the passwords to the user's encrypted containers, runs their
scripts and writes into their folders. Its security surface is three things:
**secrets, destructive file operations, and what it launches**. It has no
accounts and no cloud.

## Portability

- **All app data goes under `LaunchDeckData/`** beside the exe (DESIGN §10.2).
  Nothing is written outside it. Never use `%APPDATA%`, `%LOCALAPPDATA%`,
  `%TEMP%` or `Documents`.
- **If `LaunchDeckData/` isn't writable**, show a clear error and exit without
  touching anything. There is no fallback location (DESIGN §10.1).
- **The one exception: the single HKCU `Run` value** for "Start with Windows".
  - It is written through `launchdeck-platform-win`, and only while the option
    is on.
  - It is refreshed on each launch, so a moved portable folder still starts.
  - It is deleted when the option is turned off.
- **Any other write outside the folder needs the owner's decision and an ADR
  first.** No other registry key, no scheduled task, ever — not even a
  persistent drive mapping (`HKCU\Network`).
- **Launch Deck never elevates for a mount (ADR-023).** Installed VeraCrypt
  mounts unelevated with no prompt. A portable VeraCrypt elevates itself with
  a UAC prompt on every call; Launch Deck doesn't help it, and judges the
  outcome by the volume appearing, never by its exit code.
  - Never build a route that runs anything elevated without a prompt. An
    elevated task that runs an exe from the portable folder is a silent
    elevation route for any program running as the user (spike 1).
  - Never pass `/tc` to a VeraCrypt without TrueCrypt mode: 1.26 answers with
    a modal dialog and the run hangs.
- **The agent and every script stay unelevated.** A script's "run as admin"
  goes through `runas` and shows UAC every time.
- **The sync engine's writes are the user's data, not app data.** Its
  per-target `.launchdeck/` folder (marker and versions) lives on the target
  the user chose.
- **Paths in `config.toml`, `jobs.toml` and `macros/`** are relative to the
  data folder where they point inside it, and use `{LD_DRIVE}` where they
  point at the exe's drive (DESIGN §10.4).
- **Never commit `LaunchDeckData/` or `tmp-data/`.**

## Secrets

- **The vault is the only place a secret lives at rest.**
  - Argon2id derives a key-encryption key, which wraps a random vault key.
  - The body is encrypted with XChaCha20-Poly1305, with the header as
    associated data (DESIGN §6.1, ADR-005).
  - Never change a KDF parameter, a nonce rule or the format without an ADR
    and a format-version bump.
- **A fresh random nonce on every save.** Write to a temp file, flush, then
  rename. Keep `.bak`.
- **In memory**, secrets are `secrecy` types and the vault key is zeroized on
  lock. The settings process never receives the vault key. It receives an
  entry's secret only when the user clicks **Show** (DESIGN §6.4).
- **A secret never reaches** any of these:
  - a log line (any category, any level)
  - a crash report
  - `config.toml` / `jobs.toml`
  - an export, except the still-encrypted vault file when the user ticks it
  - an error message
  - a test assertion message
  - the IPC log
- **Handing a secret to a child process.** Use stdin, an environment
  variable or a one-time pipe where the program allows (DESIGN §5.3,
  ADR-024).
  - **A keyfile container gets its key over a pipe.** The pipe has a random
    name, is first-instance-only, and has a current-user-only DACL. It
    serves the bytes once, only to the `VeraCrypt.exe` Launch Deck started
    (client PID check), and closes when VeraCrypt exits.
  - **VeraCrypt's `/p` is the one exception**, used only for a container
    that keeps a password. Any same-user process can read it for the whole
    run (spike 2), so:
    - its command line is redacted (`/p ***`) everywhere Launch Deck logs or
      shows it
    - the process is waited on and not kept alive
    - the Mounts page marks the container and explains how to switch it to
      a keyfile.
- **Network passwords are never stored by Launch Deck** (ADR-006).
  - Windows Credential Manager holds them.
  - `WNetAddConnection2W` is called with `NULL` credentials, so Windows
    applies the saved one.
  - Never read a credential's password into Launch Deck unless the spike's
    generic-credential fallback is in use. Even then, it stays a `secrecy`
    type and is never logged.
- **A wrong master password** gets a backoff, never a lock-out that deletes or
  corrupts anything. A forgotten one is unrecoverable, and the UI says so
  before the vault is created.
- **DPAPI "unlock on this PC" is the default** (ADR-016). It wraps the vault
  key, not the password, for one Windows user on one PC. A PC with no wrap
  asks for the master password once. It never replaces the master password,
  the Vault page states the trade-off, and the user can forget a PC.
- **TrueCrypt mode only with a VeraCrypt that has it.** Check the chosen
  `VeraCrypt.exe` version before passing `/tc`, and warn that an old VeraCrypt
  lacks later security fixes (ADR-008 amendment).
- **No secrets in the repository.** Only `keys/minisign.pub` and
  `keys/README.md` are ever committed. Test passwords are obvious fixtures
  (`test-password-…`) that are used only in tests.

## Sync never loses a file

DESIGN §8.4. These guards are requirements, and a change that weakens one is a
must-fix finding:

1. **Target identity marker.** A target without its
   `.launchdeck/target.toml` (or with another job's id) **stops** the run.
   This covers a wrong disk at the same letter, an unmounted container, or a
   share mapped to an empty folder.
2. **Empty-source guard.** A source that is missing or empty, when the state
   DB says it had files, stops the run. A missing source is never "everything
   was deleted".
3. **Mass-deletion guard.** A plan over `max_delete_percent` or
   `max_delete_count` stops and asks. Real-time and retry runs never bypass
   it.
4. **Versions, not destruction.** Deleted and overwritten files on a target
   move to `.launchdeck/versions/`. Nothing in the sync engine calls a plain
   delete on user data.
5. **Atomic writes.** Copy to `.ldtmp`, flush, then rename. An interrupted
   pass leaves only `.ldtmp` files, and the next pass removes them.
6. **Plan before apply.** A dry run shows exactly what apply would do, from
   the same plan.
7. **Two-way conflicts.** A file changed on one side and deleted on the other
   is always **kept**, whatever the policy.

## Launching things

- **Scripts run only because the user configured them.** There are no remote
  job sources, and a job is never created from the content of a file Launch
  Deck syncs.
- **Every child process:**
  - is spawned through the `launchdeck-platform-win` helper
  - runs inside a Job Object with kill-on-close
  - uses `CREATE_NO_WINDOW` unless the job says `visible`
  - has a timeout
- **Elevation is never silent.** A script's "Run as admin" goes through
  `runas`, and the UAC prompt shows every time. Nothing has an unattended
  elevated route (ADR-023).
- **Imported settings (`.ldpack`):**
  - The import shows every job, command and path before anything is enabled.
  - Every imported job arrives **disabled**.
  - Zip entries are normalised, with `..`, absolute paths, drive letters and
    device names rejected (zip-slip).
  - Size limits apply before extraction.
- **Input macros are mouse only.** No keyboard hook and no keystroke
  recording (ADR-014). The recorder runs only while the user has started it,
  and the overlay shows that it is recording.

## Network

- **The only outbound traffic** is reachability checks and file I/O to shares
  the user configured, plus the update check (M5). HTTPS only for the update
  check.
- **No telemetry**, no analytics, no crash upload.

## Logs and crash reports

- **Where they go.** Logs go under `LaunchDeckData/logs/` and crash reports
  under `crash/` (DESIGN §12.3, §13).
- **Redaction.** With `redact = true`, the user profile becomes `<home>`, the
  data folder becomes `<data>`, and the exe folder becomes `<app>`. Mount
  command lines are always redacted.
- **No minidumps by default.** A minidump of the agent could contain the
  unlocked vault key.
- **Logs and crash reports stay local.** "Export logs" builds a redacted zip,
  which the user attaches themselves.

## Supply chain and release

- **`cargo deny check`** is part of the gate and runs in CI
  ([testing.md](testing.md)).
- **Crypto crates are RustCrypto ones** (`argon2`, `chacha20poly1305`) at
  pinned major versions. Swapping one needs an ADR.
- **Release assets** ship with SHA-256 checksums and a minisign signature. The
  updater verifies both before the supervisor replaces the exe (DESIGN §16).
