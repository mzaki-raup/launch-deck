# GOTCHAS.md

Known mistakes and their fixes. Read the section for your area before starting
work, and add new entries under the matching heading.

An entry names the trap in bold, then gives the symptom as it actually
appeared, then the fix. A section with no entries says so; do not invent one to
fill it.

The entries below were carried over from the owner's sibling projects
(Zenith Desklet, and through it OmniToaster and HyperStack) on this same
machine and toolchain. They are kept because they are true of this Windows box,
this Rust edition and the kind of app Launch Deck is (portable, tray-resident,
supervised, egui settings). Entries about code Launch Deck does not have
(widgets, skins, the dock, fonts) were left behind. Where an entry names
another project's file or id, that is where it was learned.

Things the design already expects to bite — VeraCrypt's `/p` password, saved
domain credentials that can't be read back, change notifications over SMB, UIPI
against elevated windows — are M0 spikes in DESIGN §5.6, not gotchas. They earn
an entry here once a spike or a bug actually shows the symptom.

## Git, Merges and Releases
- **Commit gates must check exit codes.** `cargo clippy ... | grep ... ; git commit` committed code with lint errors. Use `cargo clippy ... >/dev/null 2>&1 && git commit`, not a check on printed output.
- **A merge resolution and its commit must be one `&&` chain, and the marker count a hard gate inside it.** A resolution script died, the `;` after it let `git add && git commit && git push` run anyway, and a merge with `<<<<<<<` in `CHANGELOG.md` reached `main`. Shape: `resolve && test "$(grep -c '^<<<<<<<\|^=======\|^>>>>>>>' docs/CHANGELOG.md)" = 0 && git commit …`.
- **Never read a push's result through `| tail -1`.** A push is a gate: check its exit code and `git log -1 origin/main` after it.
- **Never use `--no-verify` or `--no-gpg-sign`.** If GPG signing fails, fix the agent; don't bypass it.
- **Two GnuPG installations share one `~/.gnupg` here.** The MSYS `gpg` on the Git Bash PATH can't read the keyboxd key store and reports `No secret key`, which looks like a lost key and is not. Only `C:\Program Files\GnuPG\bin\gpg.exe` sees the keys, and it is what `gpg.program` points git at. Probe signing with that full path.
- **CHANGELOG conflict markers.** A merge left `<<<<<<<`, `=======` and `>>>>>>>` in the changelog for five releases. Run `grep -n '^<<<<<<<\|^=======\|^>>>>>>>' docs/CHANGELOG.md` before any merge commit. Never keep "both" sides: released sections belong to the release workflow.
- **The commit type decides whether a change ships and whether anyone is told.** `docs`, `chore`, `refactor`, `test`, `ci`, `style` and `build` produce no release-note line; a user-visible change under one of them ships silently. A change to anything a user sees is `fix:` or `feat:`.
- **A subject on a merge commit never reaches the release notes** (they are built with `--no-merges`). Keep a merge commit a plain merge and put the substance in its own commit.

## Release Pipeline and Updater
- **A `version` on a `path` dependency breaks the first minor release and nothing before it.** A caret requirement accepts every patch bump, so `{ version = "0.4.0", path = "…" }` survived until the workspace moved to 0.5.0 and the release build died with `failed to select a version for the requirement`. Never put both on one dependency; a manifest test fails the gate on it (FEAT-0001).
- **A signed fixture must not be line-ending-normalised.** `* text=auto eol=lf` turned a CRLF `manifest.json` into LF and broke its signature on a fresh checkout. Mark signed or hashed fixtures `-text` in `.gitattributes` and check with `git ls-files --eol`.
- **A file a script copies "if it exists" ships without it for as long as nobody notices.** `THIRD_PARTY_NOTICES.md` was missing from 33 releases. A required member of the zip makes the packaging script throw when absent.
- **`cargo install cargo-about` installs nothing unless you ask for its `cli` feature.** It is `cargo install cargo-about --locked --features cli`. Its notices must ignore the workspace's own crates (`private = { ignore = true }`).
- **A pipeline step that "skips when unconfigured" and exits 0 is indistinguishable from one that works.** Make a skip visible in the run summary, and an error once the thing has been configured.
- **Have the signing key and `keys/minisign.pub` in place before the first `feat:` reaches `main`**, or every push re-attempts the same release and fails at signing.
- **Forgejo shows no annotations and no step summary.** A `::notice::` or `::warning::` line, or anything written to `$GITHUB_STEP_SUMMARY`, shows on GitHub's run page but on Forgejo is only a line in that step's log. So a Forgejo release that stopped on purpose looks like a plain green run. Docs that say "check the run summary" must name the step log to open on Forgejo (FEAT-0012).
- **An out-of-memory CI failure looks like a code failure** (`could not compile <crate>`, the crate merely unlucky). If CI runs on this machine, check nothing else was building first, and pass `-j 4` in CI too.

## Patch Scripts and Text Editing
- **A scripted edit that finds its start with the first match can delete everything up to the real one.** A replace from "the first `err(&THREE.replace(`" to a later marker removed six tests that began the same way, and the suite still passed, with fewer tests. Assert that the start text occurs exactly once, and compare the test count before and after (FEAT-0023).
- **Anchor an insert on the whole heading line.** `s.index("## Backlog")` matched the backticked mention of `` `## Backlog` `` in TASKS.md's Format section, and the new task version landed mid-sentence. Search for `"\n## Backlog\n"` instead (M1 start).
- **An idempotency check of "new text present" fails when the new text contains the old.** A guard like `if new in s and old not in s: skip` never skips such a pair, so a rerun inserts it again (a README banner was added twice). Guard on a marker that only the new text has, and copy the marker out of the replacement text rather than typing it again: a marker typed as `Spike 2 (ADR-024)` never matched the written `Spike 2 (ADR-024, Proposed)`, so the rerun failed. Run every patch script twice before committing. A lookup that runs before the skip check ("find the line that starts with …") must tolerate the line being gone already, or the rerun fails there.
- **Any double-quoted shell string eats backticks, not only heredocs.** `python -c "...`code`..."` ran each backtick span as a command and blanked it, and the script still printed "updated". Use the Edit or Write tool for anything containing backticks or `$`; if a script is unavoidable, write it to a file and run that.
- **Heredocs.** Use `<<'EOF'` (quoted). An unquoted heredoc expands `` `backticks` `` and `$name`. The Bash tool can also refuse a long quoted heredoc ("unexpected EOF"); write the script to a file instead.
- **Python on Windows writes CRLF.** `open(p, 'w')` turns `\n` into `\r\n`, so a patched LF file comes back with every line changed. Open with `newline=''`; fix a damaged file with `sed -i 's/\r$//'`.
- **Unicode escapes in Python.** `\u{b7}` in a Python string is an error. Put the character itself in the text, or use the editing tool.
- **Windows paths in Python and TOML.** Use raw strings in Python (`r"C:\Users\..."`) and single-quoted literal strings in TOML (`path = 'C:\Users\...'`). A double-quoted TOML string processes `\U`, and an invalid escape fails the whole file with only a "TOML parse error". `jobs.toml` is full of user paths, so this will happen to users too — the loader's error must name the file and line.
- **A patch script and the commit after it must be chained with `&&`.** On separate lines of one shell call, a patch that failed its own assertion and wrote nothing was followed by `git add -A && git commit`, which committed the change without its ledger and changelog updates (CR-0001). Chain them, or run them as separate calls and read the first one's result.
- **`cargo fmt` between two scripted edits changes the text the second one looks for.** A patch written against the file as typed failed on the reformatted file (a call split over lines, a long `add(...)` broken up). Run the whole patch before `cargo fmt`, or read the formatted text first and patch that (FEAT-0020).
- **`grep -c` the markers after any re-run.** Make each patch step idempotent and test for a marker that exists only after that step; re-running a half-applied patch has duplicated whole functions.

## Windows Environment and Build
- **A system DLL's file version isn't the Windows version.** `kernel32.dll` on Windows 11 build 26100 reports `6.2.26100.x`; don't assert a major of 10 in a test of version reading.
- **PowerShell doesn't wait for a GUI-subsystem exe.** `.\LaunchDeck.exe --self-test` returns the prompt at once, the exe's lines arrive after it, and back-to-back runs interleave; `$LASTEXITCODE` isn't set either. Pipe it (`| Out-Host`) to wait, or use `Start-Process -Wait -PassThru` for the exit code, as the CI scripts do.
- **Paging file exhaustion.** `cargo test --workspace` can fail with "the paging file is too small" (os error 1455), then "found invalid metadata files" on every later run. Delete `target/debug` and use `-j 4`.
- **`LNK1140: limit exceeded for program database`.** Usually a full disk or an oversized PDB, not code. Check free space first; delete `target/debug/incremental`. Don't set `CARGO_PROFILE_DEV_DEBUG=0` on the command line — it changes every fingerprint and rebuilds everything.
- **Release build fails with "Access is denied".** A running exe keeps its own file locked. `Stop-Process -Name launchdeck -Force` first; with the supervisor and settings app there may be several processes.
- **The CI runner (if it is a service) is LocalSystem, whose HKCU has no `Run` subkey.** Registry code that assumes the Run key exists works on every developer account and fails only on CI. Treat a missing key as "nothing set" and create it on write.
- **PowerShell variable names ignore case.** `$P` and `$p` are one variable; a load script that stored processes in `$hogs` beside a `-Hogs` parameter left 32 busy loops running for an hour. Give variables names that differ by more than case, and check `Get-Process` after any load test.
- **`pwsh -File script.ps1 -At a,b` passes one string, not an array.** Use `-Command` for array parameters. (Launch Deck's PowerShell runner builds argument lists — DESIGN §9.1 — so this applies to user scripts too.)

## Build and Dependency Gotchas (Rust)
- **jiff 1.x renamed `Zoned`.** It is `ZonedDateTime`, and `to_zoned` is `to_zoned_datetime`; examples written for jiff 0.x don't compile. For "the next HH:MM in this zone", reuse `Schedule::Daily(..).next_after`, which already handles DST (FEAT-0031).
- **CI runs `cargo deny check`, and its result does not depend on the branch.** A new RustSec advisory can turn yesterday's green branch red. Run it in the gate; the fix is usually `cargo update -p <crate>`, and say whether the code reaches the vulnerable path.
- **A dependency's default features can fail `cargo deny` on a licence.** `egui`'s default `default_fonts` brought the Ubuntu font under a licence not on the allow list. Use `default-features = false` rather than an allow-list entry (ADR-009).
- **Edition 2024 reserved keyword.** `gen` fails to parse; name it `generate`.
- **Argon2 in a debug build is about ten times slower.** The vault tests took 39 s, and a debug `--self-test` paid it too. The root `Cargo.toml` builds `argon2` and `blake2` with `opt-level = 3` in dev builds; keep it.
- **Items after a test module.** Appending functions after `#[cfg(test)] mod tests` fails clippy. Insert before the test module.
- **A running app makes `cargo test` test the previous build, and it reports green.** The only sign is one `Access is denied (os error 5)` line in the build log. Stop the app before testing, and treat any "Access is denied" from cargo as "these results are from the last build".
- **Setting `[workspace.package] version` back to one already built leaves a stale exe**; `touch` the binary's `main.rs` and rebuild.
- **A test must never open a window.** CI as a service in session 0 can't show one, and a test that blocks on it hangs the run until it is cancelled. Every test that runs the exe passes a flag that stops before any window.

## Clippy and Lints
- **Don't let lints pile up.** Fix them, or use a scoped `#[allow(...)]` with a reason. Never a crate-wide allow.
- **Clippy must pass with `-D warnings` on every crate, including Linux.** Only `launchdeck-platform-win` may hold Windows-only code.

## Tray, Startup and Supervisor
- **`NOTIFYICON_VERSION_4` changes the tray's messages.** The event moves to the low word of `lParam`, and a right-click arrives as `WM_CONTEXTMENU` as well as `WM_RBUTTONUP`; opening the menu on both opens it twice. Handle `WM_CONTEXTMENU` only (FEAT-0031).
- **Under Do not disturb, Windows 11 may not time a balloon out at all.** In FEAT-0031's check the balloon went quietly to the notification centre, with no `NIN_BALLOONTIMEOUT` and so no "suppressed" log line; the tray badge is what carries the news.
- **A pipe client that comes and goes before the server listens breaks `ConnectNamedPipe` with `ERROR_NO_DATA`.** Treated as a failure, the heartbeat pipe stayed shut, so the real agent could never connect and was "hung" 30 s later. Disconnect and listen again (FEAT-0030).
- **A timer handled through the busy-handler queue stops while the tray menu is open.** `TrackPopupMenu` runs inside a handler, so a deferred `WM_TIMER` waits for the menu to close; a heartbeat sent that way makes an open menu look like a hang. Handle the heartbeat timer before the busy check: it touches no state (FEAT-0030).
- **An agent the supervisor started holds no single-instance mutex.** The supervisor holds it, so once the supervisor is killed the name is free and a new start runs a second agent on the same data folder. When the heartbeat finds the supervisor gone, the agent takes the mutex itself (FEAT-0030).
- **A safe mode that clears every trigger also empties the list of scheduled jobs.** Passed to the run history, that list resets the baselines, and the times missed in safe mode are forgotten. Take the list before clearing the triggers (FEAT-0030).
- **Logoff and shutdown never reach the code after the message loop.** Windows sends `WM_ENDSESSION` and ends the process when the handler returns; `WM_CLOSE`, `WM_DESTROY` and whatever follows `tray::run` don't happen. Do the leaving work inside the handler, and ask for the time with `ShutdownBlockReasonCreate` (FEAT-0029).
- **A logon id (LUID) is only unique until the PC restarts.** Ids are handed out in order from boot, so the same number comes back after a restart. To tell one logon from another, pair it with the logon time from `LsaGetLogonSessionData` (FEAT-0029).
- **A relative `--data-dir` in a `Run` value points nowhere.** Windows starts the exe with another current folder. Write the whole path (`std::path::absolute`, not `canonicalize`, which adds `\\?\`) (FEAT-0029).
- **A job that succeeded before a restart "never ran" in the new agent.** The dependency gate keeps its state in memory, so a resumed startup sequence must tell it which jobs were done, or their dependants are blocked (FEAT-0029).
- **Windows draws a submenu's arrow itself, after `WM_DRAWITEM`,** in its own menu-text colour, which doesn't show on a dark owner-drawn menu. Draw your own and call `ExcludeClipRect` on the item's rectangle before returning, so Windows' arrow is clipped away. A submenu the parent never got attached to must be destroyed by hand (FEAT-0036).
- **A click in the notification centre never reaches a tray app.** Only a click on the toast while it's up sends `NIN_BALLOONUSERCLICK` (with `NOTIFYICON_VERSION_4`). Never put news only in a notification (FEAT-0011, ADR-028).
- **A suppressed balloon still reports `NIN_BALLOONSHOW`.** Under Do not disturb, `NIN_BALLOONTIMEOUT` follows within 0.1 s; treat a timeout within 0.5 s as "not seen" (FEAT-0011).
- **A tray GUID is tied to the exe's path, which a portable app does not keep.** Windows refuses the GUID from a moved exe. Record the icon's window instead and delete that window's icons on the next start, checking `IsWindow` first.
- **Broadcast messages never reach a message-only window.** `WM_TIMECHANGE`, `WM_POWERBROADCAST` and `WM_SETTINGCHANGE` go to top-level windows; an `HWND_MESSAGE` window waits for ever without an error. Use a hidden zero-sized `WS_POPUP` top-level window for system events — the scheduler's re-plan after resume depends on it.
- **A Rust exe is a console program unless it says otherwise.** Set `#![windows_subsystem = "windows"]` for release builds only, attach to the parent console for `--version`/`--help`/`--self-test`, and show startup failures in a message box when there is no console.
- **Tests that claim a process-wide name must take turns.** Two tests claiming the single-instance mutex collide about one run in twenty. Serialise them; don't retry the run.
- **Redacting one folder is not redacting the user's paths.** A crash report replaced the data folder but the supervisor's log line held the exe's full path, which is the data folder's parent. Redact both, and test with the real exe path.
- **A hidden window may still be "visible".** A window parked off-screen at -32000 reads true from `IsWindowVisible`; check its rect.
- **A plain Win32 window gets Tab, Enter and Esc only through `IsDialogMessageW`.** Call it in the message loop for the window's root, and answer `DM_GETDEFID` with `DC_HASDEFID` and the main button's id, or Enter does nothing (FEAT-0020).
- **Never pass a pointer in a posted message's `lparam`.** Any process can post to a window that `FindWindowW` finds, so `Box::from_raw(lparam)` turns someone else's number into a free. Queue the payload on the UI thread and post a bare "look" message (FEAT-0020 review).
- **A menu or a message box re-enters the window procedure.** `TrackPopupMenu` and `MessageBoxW` run their own message loops and dispatch posted messages to the window whose handler opened them, so a second `&mut State` appears and the agent's handler runs inside itself. Defer our messages while a handler runs, and touch per-window state only in closures that make no Win32 calls (FEAT-0020 review). Once messages are deferred, never call `DestroyWindow` or open a modal box from inside a handler: `WM_DESTROY` gets deferred, finds the window gone, and `PostQuitMessage` never runs, so Exit hangs; post `WM_CLOSE` and a private "show it" message instead.
- **A window that paints its own background needs `WS_CLIPCHILDREN`.** The dark vault window filled its client area on `WM_ERASEBKGND`; without the style the fill covered its fields, labels and checkboxes the next time the parent alone was erased, and only the owner-drawn buttons survived. Windows' own background brush never showed it (FEAT-0034).
- **The first `ShowWindow` call takes the start-up show state.** Started with `Start-Process -WindowStyle Minimized` (or a shortcut set to Run: Minimized), the agent's first vault window opened minimized on the taskbar and looked missing. Start the agent normally when checking its windows (FEAT-0020 app check).
- **A window larger than 16,384 pixels in either direction can crash in the graphics driver** (`0xc000041d` in the Intel OpenGL driver, seen in an egui window). Clamp any window size that comes from outside — a saved settings-window size, the recorder overlay.

## Settings App (egui)
- **egui fixes a horizontal row's height when the row opens.** Set the field height before the row, or the label sits high.
- **A `Label`'s text is its accesskit value, not its label.** Read `value()` for labels and `label()` for buttons in tests.
- **egui can be driven through AccessKit / UI Automation** (Invoke, Toggle, RangeValue) for checks, but it can't scroll that way; use the real mouse wheel, arriving from a few pixels away each time.
- **`egui_kittest` reports bounds in physical pixels; panes are in points.** Divide by the scale before comparing, and prove a layout test can fail.
- **A page that builds its rows once must rebuild them when a setting changes which rows exist**, not only when the data changes.

## Scheduler and Jobs
- **An interrupted run has no `ended_at`.** A query for failures by end time misses every run cut short by a crash; use `COALESCE(ended_at, started_at)` (FEAT-0031).
- **A condition variable can wake with nothing to do.** `Condvar::wait` and `wait_timeout` may return spuriously, so a waiter that treats every return as "something happened" wakes when nothing is due, and a test that counts clock reads fails now and then. Wait with `wait_while` / `wait_timeout_while` on the real condition (BUG-0001).
- **Ending one pending run re-examines the runs waiting on it.** When several must end together (Pause All), end them all first and release waiters afterwards; released one at a time, a waiter is judged against its dependency's previous outcome and can start (found in review, FEAT-0024).
- **Jobs due at the same moment must all be in flight before any is gated.** Gated one by one in `jobs.toml` order, a job listed before its dependency finds it "not run yet" and is blocked, though both were due together. `Runs::trigger_all` accepts the whole batch first (FEAT-0024).
- **A slept-over time can be found before Windows says the PC woke.** The scheduler's own timer, or its hourly wake, may run first, so "missed" can't depend on the resume notice. Any due time reached more than 60 s late is a missed time and follows `catch_up` (FEAT-0023).
- **A clock time in a daylight-saving gap needs the moment of the jump, which `jiff` doesn't hand out directly.** Take the later reading (`AmbiguousTimestamp::later`), then the transition just before it (`TimeZone::preceding`), asked from one second later so a time exactly at the start of the gap still finds its own jump (FEAT-0023).
- **`jiff` keeps Windows' time zone for five minutes.** `TimeZone::system()` right after a zone change returns the old zone, and a plan rebuilt then stays wrong until the next clock notice. Call `jiff::tz::reset_system_time_zone_cache()` before reading it (found in review, FEAT-0023).
- **A panic on a worker thread doesn't end the process.** The hook writes the crash report and the thread just dies, leaving a tray icon and a scheduler that never fires again. Threads the agent can't do without hold an `ExitOnPanic` guard (found in review, FEAT-0023).
- **`jiff` 1.x renamed `Zoned` to `ZonedDateTime`**, and `to_zoned` to `to_zoned_datetime`. Older examples don't compile (FEAT-0023).
- **A path token must start with a capital letter.** The first token rule (capitals, digits and `_` inside braces) read `D:\{2026}\` as a misspelt token and refused a legal folder name. Windows names can hold braces, so a token is `{` + a capital letter + capitals, digits or `_` + `}`, and anything else is part of the name.
- **Keep `jobs.toml` flat for serde.** `#[serde(tag)]`, `untagged` and `flatten` buffer the input, which throws away `Spanned` positions and silently turns off `deny_unknown_fields`. Read one flat table per job with `deny_unknown_fields`, then check the fields per kind.

## Vault and Secrets
- **A lock that arrives during an unlock must win.** The KDF takes half a second; a Windows lock or sleep in that time found the vault still locked and did nothing, and the unlock then landed behind the lock screen. Count lock requests and drop a result that started before the latest one (FEAT-0020 review).
- **A struct with `ZeroizeOnDrop` can't use `..Default::default()`.** It implements `Drop`, so struct-update syntax is error E0509. Build it from `default()` and assign the fields one by one.
- **Don't put the flags byte in a key wrap's associated data.** Adding a recovery key flips it, and re-sealing the password wrap needs the password KEK, which a DPAPI unlock never has. The body's seal covers the whole header anyway (docs/specs/vault.md §4.2).
- **Build a changed vault header aside and swap it in only when every step worked.** `rewrap_password` set the salt and KDF parameters before deriving the key; a failed derive left them in memory, and the next save wrote a vault no credential opened, then a second save pushed the good copy out of `.bak`.
- **A folder where `vault.ldv` should be doesn't make a save fail.** The save renames `vault.ldv` to `.bak`, and a folder renames as well as a file; the test then "failed to fail". Give the vault a path whose folder doesn't exist instead (FEAT-0033).
- **A status line that can name a path needs room, or the reason is cut off.** The add window's refusal of a long keyfile path stopped at "…too-big.key is". Cut the path in the middle (`tray::shorten_middle`) and give the line three lines (FEAT-0033).
- **A `toml` parse error quotes the text around it.** In the decrypted vault body that's a secret, so keep only the line number.

## Secure Mounts and Network Shares
- **NULL is not an empty string for `WNetAddConnection2W`.** `""` as user and password is an explicit empty credential and gets `ERROR_ACCESS_DENIED`; a null pointer makes Windows apply the saved credential. PowerShell sends `""` for `$null` to a .NET `string` parameter (use `[NullString]::Value`), which is how spike 3 first got a false "saved credentials don't work". In Rust, pass a null `PCWSTR` (FEAT-0008).
- **A logon rejection has many codes, not only 1326.** 1327, 1330, 1331, 1793, 1907, 1909, 1385 and 1272 are the server refusing the account too. Sending "anything else" to the retried arm would make four refused logons per run and feed a lockout (FEAT-0027's review).
- **`getaddrinfo` comes before any connect timeout.** `TcpStream::connect_timeout` bounds the connection only; resolving a LAN name took 1 to 3 s here and is not bounded by us. And sort IPv4 first, or one dead IPv6 address uses the whole timeout.
- **Remember a connection by letter *and* share.** "Disconnect U: on Exit" would take whatever the user has put at U: since.
- **VeraCrypt's exit code alone says little.** Installed 1.25.9: mounting a container that is already mounted elsewhere exits 0 and mounts nothing; a taken letter, a wrong password and a missing file all exit 1; `/d T` with nothing at T: exits 1 but `/d` with nothing mounted at all exits 0; a portable copy always exits 0. Judge by what the letter holds before and after (`QueryDosDeviceW` gives `\Device\VeraCryptVolumeT`), and use the code only to tell "refused" from "did nothing" (FEAT-0026).
- **VeraCrypt's uninstall entry has an empty `InstallLocation`.** Take the folder from `UninstallString` instead. Its version string is `1.25` for 1.25.9; the numeric `VS_FIXEDFILEINFO` has all of it.
- **A wrong password takes VeraCrypt about 7.5 s to refuse, a missing password 0.1 s.** A test that means "the wrong key doesn't open it" must give a wrong key; with none it passes for the wrong reason.
- **`cmd /c type \\.\pipe\x` opens the pipe twice** and fails with "All pipe instances are busy" on a one-instance pipe. `sort < pipe`, `more < pipe` and `findstr "^" < pipe` open it once. VeraCrypt opens a `/k` pipe once.
- **PowerShell turns `$null` into `""` for `FindWindowW`'s title too**, so the window isn't found; `[NullString]::Value` again.
- **Never pass a user name with a NULL password to make Windows "use the saved one".** It uses the session's default password instead, and the server records a failed logon for that account (FEAT-0008).
- Nothing recorded yet.

## Sync Engine
- **A `notify` watcher on a share dies silently after a network drop.** No error, no rescan flag, an open channel, and never another event (spike 4, ADR-026). Never trust a quiet watcher on a UNC path: keep the verification scan and re-create the watcher on network change and resume (FEAT-0009).
- Nothing recorded yet.

## Script Macros and Child Processes
- **`cmd /c <command>` strips the command's first and last quote** when it has more than two, so `"C:\Program Files\x.exe" --out "D:\a b"` breaks. Pass `/s /c "<command>"`: cmd then strips exactly the pair you added. `/d` keeps the user's AutoRun out of every job (found in review, FEAT-0024).
- **A closed queue is still drained.** Runner threads looping over a channel finish everything already in it after the senders are gone, so Exit must be checked before each run starts, not only inside the wait (found in review, FEAT-0024).
- **Exit can't wait for a script.** Joining a runner thread waits for its child, up to the script's timeout (10 minutes by default). The helper waits on a cancel event beside the process, and Exit sets it before the runners are joined (FEAT-0024).
- **A child must join its Job Object before it runs.** Assigning it after a normal start leaves a moment in which it can start a process outside the job, which then survives a timeout. Start it with `CREATE_SUSPENDED`, assign, then resume its main thread (`ChildExt::main_thread_handle`). `child::run` does this; never spawn another way (FEAT-0022).
- **Two threads starting children at once hand each child the other's pipes.** Pipe ends are inheritable while a child is being created, so a run's output then stays open until the *other* child exits, and the run looks hung. `child::run` starts one child at a time behind a lock of its own, whatever the standard library does inside `spawn` (not checked: the toolchain has no `rust-src`); it covers only spawns that go through the helper, so keep every spawn inside it (FEAT-0022).
- **A program the script left running holds the output pipes open.** Reading to the end of the pipe would wait for it. `child::run` ends the job when the script exits, before collecting output (FEAT-0022, ROADMAP question 26).
- **A child that couldn't join its job isn't stopped by closing the job.** Dropping a `std::process::Child` doesn't stop it either, so it would stay suspended for good. Kill and wait for it on that one error path (found in review, FEAT-0022).
- **`Command::env` copies a secret into plain memory.** The standard library keeps the environment in ordinary buffers that are freed but never zeroized, and the same goes for an argument. Short of calling `CreateProcessW` directly there is no way round it; the copy lives only for the spawn (FEAT-0022).
- **A batch file's arguments are parsed by `cmd.exe`, not by the usual rules.** `a.bat "x" & del y` runs `del`. Start the `.bat` itself with `std::process::Command`, which escapes for cmd and refuses what it can't make safe; never build a `cmd /c file.bat args` line by hand. An elevated start (`ShellExecuteExW`) has no such escaping, so an argument holding `" & | < > ^ % !` is refused there (FEAT-0028).
- **An unelevated process can't stop an elevated one.** `TerminateProcess` and a Job Object both fail with access denied on what `runas` started. An elevated run's timeout can only be reported; it is not retried, because a retry would start a second copy beside the first (FEAT-0028).
- **`ShellExecuteExW` gives no process handle unless asked.** Without `SEE_MASK_NOCLOSEPROCESS` `hProcess` is null and there is nothing to wait on; with it, the handle must be closed. A declined UAC prompt is `ERROR_CANCELLED` (1223), not a failure to start (FEAT-0028).
- **A script prints what it was given.** A vault value in `secret_env` shows up in the captured output the moment the script echoes it. Mask every value the run was given before the output reaches the history or a log; redaction of paths doesn't cover it (FEAT-0028).
- **To test that a process tree is gone, have it hold a file.** `cmd /c ping -n 60 127.0.0.1 > file` keeps the file undeletable while `cmd` or `ping` lives, so the test needs no process ids. Check the test fails with the job assignment removed (FEAT-0022).

## Input Macros
- **`SendInput` reports success for input UIPI dropped.** While an elevated window is in the foreground, every injected event is discarded, moves included, and the return value still counts them all. Verify with `GetCursorPos` after each move (FEAT-0010, ADR-027).
- **A DPI-unaware process gets the hook's points in physical pixels but works in scaled pixels everywhere else.** At 150 % its replay misses by 1.5× and is clamped to the scaled screen. The agent must be per-monitor-aware v2 before any window exists (FEAT-0010).
- **Replaying real input without checking the window under the point clicks whatever is there.** A spike replay hit the Claude app window behind its probe, because the recording included a title-bar drag. Anything that injects input confirms `WindowFromPoint` first (FEAT-0010).
- Nothing recorded yet.

## Logging
- **Redaction that matches case leaks Windows paths.** `D:\Tools` and `d:\tools` are one folder, and a path can reach a line in either form (typed on a command line, or canonicalized). Match without ASCII case, and test with a different drive-letter case (FEAT-0003).
- **Dropping a `tracing-appender` guard is not a flush you can rely on.** It waits about 1.1 s and returns silently; a self-test that read the log right after failed 4 runs in 20 under load. Wait for the line with a bounded loop.
- **A test that unwraps a process-wide `init()` is order-dependent.** `tracing`'s global subscriber and any `OnceLock` are claimed by one test thread; the others get "already initialised". Tolerate a sibling having initialised first and assert the resulting state, or build a local instance.

## Storage and Config
- **A value read from rows that retention deletes must be kept somewhere that isn't pruned.** Catch-up took each job's last scheduled run from the `runs` table; once the row was 90 days old and deleted, the time it stood for counted as missed again, and a yearly job would have run again every 90 days. The baseline is now written to `jobs_seen` at start (FEAT-0025).
- **`PRAGMA user_version` reads only SQLite's 100-byte header.** A database torn anywhere else opens fine and fails at the first real statement, so "is it damaged?" has to be asked of every start-up statement, not only of the open (FEAT-0025).
- **Set a database aside WAL first, database last, and never onto an existing name.** A new database beside another one's `-wal` is how SQLite files get corrupted, and `rename` on Windows replaces its target (FEAT-0025).
- **A health check must not open the state database for writing.** `--self-test` may run on the data folder of a live agent, and of a newer one; it opens read-only (FEAT-0025).
- **`fs::canonicalize` on Windows returns a `\\?\` path, and it leaks** into logs and error messages. Strip it for anything stored or shown, but keep it past the 260-character limit.
- **Stripping `\\?\` breaks every `starts_with` against a canonicalized path.** Strip both sides or neither; a test must cover a path that already exists, not only one that doesn't. The sync engine's "is this inside the source" checks are exactly this.
- **Prove a folder writable by writing to it, with a probe name unique per call.** A fixed probe name made two threads resolving at once report "Access is denied" (os error 5) as "not writable". Use `<name>-<pid>-<counter>` and delete it on success.
- **serde reads a struct from a JSON array as well as from an object**, and `deny_unknown_fields` doesn't stop it. Where a field must be a table or object, check the shape first.

## Testing
- **A test must not assume the account has a Desktop.** The Forgejo runner is a Windows service, and its account has no Desktop folder, so `SHGetKnownFolderPath(FOLDERID_Desktop)` fails there while it works locally and on GitHub. A test of a per-user folder accepts "none". Forgejo CI was red for three pushes over this; its log is public at `<repo>/actions/runs/<n>/jobs/0/logs`, so read it after every push (FEAT-0023).
- **A flaky test is a failure you have not localised yet.** The first red run was the honest one.
- **Never assert that a short byte string is absent from ciphertext.** The vault's leak test looked for the 2-byte ids `c1` and `t1` in a kilobyte of random bytes, and failed 11 times in 200 runs. Look for markers of 6 bytes or more.
- **Keep the gate's output in a file, not `/dev/null`.** The run that showed that flake threw its output away, and finding it took 200 targeted runs. Keep each step's output in the scratchpad until the commit.
- **`cargo test --workspace` stops at the first failing test binary**, hiding every later one. Re-run with `--no-fail-fast` before reading the summary.
- **A finding made with a broken tool is a finding about the tool.** A resize script that reused a variable (PowerShell ignores case) asked for 65,535-pixel windows and "found" a crash. Print what the tool actually did before reporting what the app did.
- **A test's HTTP server that serves one connection at a time can time out the next request**, only sometimes, when the client holds a keep-alive connection. Serve each connection on its own thread. (Relevant to the updater's tests.)
- **The CI runner sees different monitors from the desk.** Assert what Windows guarantees in every session, not what this desk shows — input-macro tests check the `SendInput` call list, not the screen.
