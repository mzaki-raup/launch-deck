# Template — ADR (append to `docs/DECISIONS.md`)

Write one record per decision that a later reader would otherwise have to
guess at. Typical cases:

- a new dependency
- a crypto parameter or format
- a storage or settings format
- a thread or process structure
- a write outside the data folder
- a platform restriction
- an M0 spike's finding

Numbering continues from the last record in the file. Read the file rather than
assuming a count.

Status moves through these values:

- *Proposed*, until the owner approves it
- *Accepted*, once approved
- *Implemented M<n>*, once code lands against it
- *Superseded by ADR-0NN*, when a later record replaces it

A record is never silently edited.

---

```markdown
---

## ADR-0NN · <Short decision, in the file's voice>

**Status:** Proposed · **Milestone:** M<n> · **Date:** <YYYY-MM-DD>

**Context.** What forced the decision: the requirement, the constraint, the
thing that broke, or what an M0 spike measured. One short paragraph.

**Options.**

| Option | For | Against |
|---|---|---|
| **<chosen>** | … | … |
| <rejected> | … | … |

**Decision.** The option, with the version or crate pinned where that matters.
For example: `rusqlite` with `bundled` rather than `redb`, because history is
queried by day and by job type; Argon2id at m = 64 MiB, t = 3, p = 1, tuned to
about 0.5–1 s on the target machine.

**Consequences.** What this costs. For example: a dependency behind a Cargo
feature, a longer build, a Windows-only API that has to sit in
`launchdeck-platform-win`, a `cargo deny` exception, a format version that
future migrations must honour, a write outside the data folder that must be
cleaned up when the option is turned off, or work this now makes necessary
elsewhere. Name the ADRs it interacts with.
```

## Before writing one

- **Check the dependency.** Make sure `cargo deny check` passes with it
  (`deny.toml`), prefer pure Rust, and check what its **default features**
  drag in.
- **Async runtimes need a very good reason.** There is no tokio in the agent,
  and `deny.toml` bans it.
- **Windows-only crates** mean their calls live in `launchdeck-platform-win`
  behind an interface, so clippy still passes on Linux. Say so in
  Consequences.
- **Crypto changes** (a cipher, a KDF, a parameter, a nonce rule) need a vault
  format bump and a migration path for existing vaults, written into the ADR.
- **A write outside `LaunchDeckData/`** needs the owner's explicit approval,
  quoted in Context, plus how it is removed when the feature is turned off.
- **A spike's ADR** records what was measured (what worked, on which Windows
  build and VeraCrypt version, the numbers), not only what was chosen.
- **Cross-reference it.** Reference the ADR number from DESIGN and from the
  code comment that implements it.
