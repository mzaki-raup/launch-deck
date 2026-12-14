# Rust rules

## Shape of a change

- **Smallest change that works.** No speculative features, no abstractions for
  single-use code, no refactors of working code, and no dependency upgrades
  unless the change requires them.
- **Surgical edits.**
  - Don't touch adjacent code, comments or formatting.
  - Match the surrounding style.
  - Remove only the imports and functions *your* change made unused.
  - Mention unrelated dead code, but don't delete it.
- Every changed line must trace to the request.

## Language and crate rules

- **Edition 2024.** `gen` is a reserved keyword, so name the identifier
  `generate`.
- **Errors.**
  - Return `Result` and propagate with `?`.
  - Avoid `unwrap()`/`expect()` outside tests. Where one is unavoidable, use
    `expect("invariant")`.
  - Library errors are typed with `thiserror`; `anyhow` is allowed only in
    `apps/launchdeck`.
  - An error message never contains a secret (see
    [security.md](security.md)).
- **`unsafe`.** Avoid it. Win32 calls will need it; keep it in
  `launchdeck-platform-win` and add a `// SAFETY:` comment to every block.
- **Lints.** No crate-wide allow attributes. Use a scoped `#[allow(...)]` with
  a reason. Clippy must pass with `-D warnings`, including on Linux.
- **Placement.** Insert new functions **before** the
  `#[cfg(test)] mod tests` block, never after it, and never by appending with
  `cat >>`.
- **The version** lives once, in `[workspace.package]`. A `path` dependency
  never also carries a `version`.

## Crate boundaries

- **One concern per crate**, as in the table in [00-index.md](00-index.md).
  `apps/launchdeck` is the binary and the only crate that wires the others
  together.
- **All Windows-only code lives in `launchdeck-platform-win`.**
  - That includes a `windows` crate call, a registry read, a credential read,
    an HWND, a hook, a Job Object or a DPAPI call.
  - Anything in another crate that would not compile without `#[cfg(windows)]`
    belongs behind a `launchdeck-platform-win` interface instead.
  - Clippy on Linux is what catches it.
- **`launchdeck-core`, `-vault`, `-sync` and `-macro` stay platform-agnostic.**
  That way they test anywhere, and the sync test matrix runs without Windows.
- **The scheduler owns timing.** Job kinds don't time themselves, retry
  themselves or start other jobs. They return a `RunOutcome`, and the
  scheduler decides what happens next (DESIGN §4).
- **One owner per concern. Don't reimplement any of these elsewhere:**
  - `launchdeck-sync` owns planning and the guards. A second copy loop
    somewhere else is a finding.
  - `launchdeck-vault` owns encryption and the secret types.
  - `launchdeck-log` owns log setup and redaction.

## Reuse before writing

- Search first: ripgrep for the function name.
- If logic is needed twice, extract a shared function instead of copying it.
- Don't change a public signature without updating every call site.

## Secrets in code

- Secrets are `secrecy::SecretString` / `SecretBox` from the moment they are
  read until they are used. Never use `String` for a secret, even briefly.
- **No `Debug` derive on a struct that holds a secret**, unless the field is a
  `secrecy` type whose `Debug` redacts it.
- Key material lives in `Zeroizing` buffers. Don't clone it into a plain
  `Vec<u8>`.

## Performance

The performance budget in
[DESIGN §15](../../docs/DESIGN.md#15-performance-budget) is a requirement,
measured by the perf-smoke test.

- **Never wake when nothing is due.** No timer ticks "just to check". See
  [threads-and-scheduling.md](threads-and-scheduling.md).
- **Sync.**
  - Plan from metadata first. Hash only where the job's `detect` mode says to,
    or where metadata is ambiguous.
  - Stream file copies with a reused buffer. Never read a whole file into
    memory.
  - Batch state-DB writes in transactions, not one row per commit.
- **Hot paths.** Don't allocate in them: pre-size with `Vec::with_capacity`,
  reuse buffers, and prefer iterators over intermediate vectors.
- **Sharing.** Share large data with `Arc`, references or channels, not
  clones. Anything crossing a thread is `Send`. Caches shared across threads
  use `Arc`, never `Rc`.
- **The settings app.** Never parse, lay out, query the DB or compile a glob
  inside `ui()` without caching on a hash of the inputs.
- **Measure before optimising**, with `criterion`, `cargo flamegraph` or the
  perf-smoke numbers.

## Build hygiene on this machine

- Use `cargo test -j 4`. A full parallel build can exhaust the page file and
  corrupt `.rmeta`/`.rlib` files. If that happens, delete `target/debug` and
  rebuild.
- Delete `target/debug/incremental` after long build sessions. Never set
  `CARGO_PROFILE_DEV_DEBUG=0` on the command line.
- Keep `.cargo/config.toml` (`+crt-static`) so the MSVC build stays portable.
- A running `launchdeck.exe` locks its own file, so a build fails with "Access
  is denied" while an instance is open. Stop it first:

```powershell
Stop-Process -Name launchdeck -Force
```
