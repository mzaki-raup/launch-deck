# Template — bug report

Hand this to `/bug`, or to `/task-new bug` to file it for a later version.
Save it anywhere outside the repo, or paste it. Either way it becomes a
`BUG-dddd` item in [docs/TASKS.md](../../docs/TASKS.md) with its own checklist.

The first three fields matter most; without them the fix is guesswork.

**Never paste a password, a vault value, or a real path to a vault or a
private folder.** Replace them with `<password>` or `<path>`.

```markdown
## Symptom

What you saw, in the words the app used. Paste the error text, the
notification, the run's row from History, the log lines
(`LaunchDeckData/logs/<category>.log`, starting with `error.log`), or the
crash report under `LaunchDeckData/crash/`.

## Steps

1. Started with `cargo run -p launchdeck -- --data-dir ./tmp-data` (or the
   packaged exe; give `launchdeck.exe --version`).
2. …
3. …

## Expected / actual

Expected: …
Actual: …

## Where

Job kind: mount (VeraCrypt / share) · sync · script macro · input macro ·
keep-awake · vault · none
Job name and its trigger: at startup · schedule · real time · hotkey · after ·
on event · manual
For sync: mode (mirror / contribute / backup / two-way), detect mode, source
and target types (local / mounted / UNC / mapped), and the outcome
(`success` / `warning` / `failure` / `stopped: …` / `blocked`)
For scripts: runtime and version, exit code, timeout
Settings page, if the problem is in the settings app: Dashboard · Jobs · Sync ·
Macros · Vault · Mounts & Shares · History · Logs · Startup & Recovery ·
Notifications · About
Were the tray, the supervisor or safe mode involved? …

## Environment

- Launch Deck version (`--version`, or the About page):
- Windows version and build (`winver`):
- VeraCrypt version, if a mount is involved:
- DPI scaling per monitor, and how many monitors (for input macros):
- Was the agent restarted by the supervisor? Was it in safe mode?
- Reproducible from a clean `--data-dir`? yes / no / didn't try

## Anything already known

Does `docs/GOTCHAS.md` mention it? Did it work in an earlier version? Which one?
```

## What the fix will do with this

`/bug` turns the report into a `BUG` item, then a failing test, then the
smallest fix. After that come the gate and the running-app check, then a
`docs/GOTCHAS.md` entry and a `docs/CHANGELOG.md` `fix:` line. The item's boxes
are ticked as each step actually passes.

A report that can't be reproduced is reported as such, not guessed at. A sync
stopped by a guard is checked against DESIGN §8.4 first: it may be the guard
doing its job.
