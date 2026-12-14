# Git rules

**This folder is not a git repository yet.** Don't run `git init`, add
remotes or push until the owner asks. Once it is a repository, these rules
apply.

- **Identity.** Commit as the repository owner. Don't change the local git
  identity.
- **Conventional Commits.**
  - Types: `feat:`, `fix:`, `perf:`, `security:`, `docs:`, `chore:`,
    `refactor:`, `test:`, `ci:`, `style:`, `build:`.
  - Add `!` or a `BREAKING CHANGE:` footer for a major bump.
  - A change to anything a user sees is `feat:` or `fix:`, however cosmetic.
    `docs`, `chore`, `style` and similar types don't appear in release notes.
- **Never skip checks.** No `--no-verify` and no `--no-gpg-sign`.
- **Reference the ledger item in the footer**, so history maps back to
  `docs/TASKS.md`:

```
fix(launchdeck-sync): stop a mirror whose target lost its identity marker

Refs: BUG-0003
```

- **Branches.**
  - A `/dev-task` batch gets one branch named after the task version
    (`batch/v0.0.1`), with one commit per item. The batch then gets one CI run
    and one merge.
  - A milestone gets its own branch instead: `feat/m<n>-<slug>`.
- **Check exit codes, not output.** A gate command's exit code must decide
  whether the commit happens:

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings >/dev/null 2>&1 && git commit
```

- **Merges.** Before committing a merge, a conflict-marker grep over
  `docs/CHANGELOG.md` must print nothing:

```bash
grep -nE '^(<<<<<<<|=======|>>>>>>>)' docs/CHANGELOG.md
```

- **Secrets.** Never commit a vault, a `tmp-data/` folder, a real `jobs.toml`
  with real paths, or any key other than `keys/minisign.pub` and
  `keys/README.md`. `.gitignore` covers them. Don't weaken it.

## Branch flow

1. Work on a branch.
2. Push it.
3. Wait for CI to go green.
4. Merge into `main` and push.

Never merge while CI is red.

## Remotes

Decided (ADR-018): the same setup as the owner's sibling projects. `origin`
is the owner's Forgejo instance and holds version authority; its release
workflow owns `main` and publishes every release. GitHub is a public mirror,
fast-forwarded by the release job; changes made on GitHub come back
fast-forward only. Never set a Forgejo push mirror while GitHub is writable —
the two would fight.

**Neither repository exists yet.** The owner creates them and gives the URLs.
Until then:

- Don't `git init` or add remotes. The mirror scripts exist
  (`scripts/push-to-mirror.ps1`, `scripts/sync-from-github.ps1`); the owner
  connects the folder by following the setup guide in
  [docs/CI-CD.md](../../docs/CI-CD.md#setup-guide).
- Never guess a URL.

CI runs on this machine, so:

- Every whole-workspace build in CI uses `-j 4`.
- No local cargo command runs while a CI job is running.
