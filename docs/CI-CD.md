# CI/CD and releases

**Status:** written, not yet run (the repositories don't exist yet) ·
**Decisions:** [ADR-018](DECISIONS.md) (hosting), [ADR-021](DECISIONS.md)
(pipelines and release assets) · **Design:** [DESIGN §16](DESIGN.md#16-updater-m5)

This file explains how the pipelines work. Its [setup guide](#setup-guide)
lists every key, token and setting the owner adds by hand on each forge.

## Two forges

| Remote | Is | Owns |
|---|---|---|
| `origin`: the owner's Forgejo | Authoritative | The version number, `main`, and every published release |
| GitHub | Public mirror | Nothing. Its `main` is fast-forwarded from Forgejo, and it builds its own copy of each release from Forgejo's tag |

**`origin` has two push URLs, Forgejo and GitHub.** So an ordinary `git push`
sends a branch to both forges, and both CI systems check it before the merge.
A plain push never sends tags. Tags reach GitHub only through
`scripts/push-to-mirror.ps1`, the last step of a Forgejo release.

Changes made on GitHub come back with `scripts/sync-from-github.ps1`, which
fast-forwards only. Never set a Forgejo push mirror while GitHub is writable;
the two would fight.

## The workflows

| File | Runs on | Does |
|---|---|---|
| `.forgejo/workflows/ci.yml` | every branch except `main`/`beta`, and pull requests | The gate on the owner's Windows runner |
| `.forgejo/workflows/release.yml` | pushes to `main` and `beta` | Plans the version, re-runs the gate, bumps, tags, builds, signs, publishes, verifies, then hands the tag to GitHub |
| `.github/workflows/ci.yml` | every branch, and pull requests | The same gate on GitHub-hosted Windows, **plus clippy and tests on Linux** for every crate that must stay platform-agnostic |
| `.github/workflows/release.yml` | a `v*` tag arriving from Forgejo, or a manual run | Builds that tag (never computes a version), signs, publishes, verifies |

**The gate in CI is the gate in [testing.md](../.claude/rules/testing.md):**

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test --workspace --locked`, which includes the secret-leak test
  (`apps/launchdeck/tests/secret_leak.rs`, DESIGN §18): any `test-password-`
  fixture found in the self-test's data folder, crash report or output fails it
- `cargo deny check`
- a release build, then `scripts/smoke-test.ps1`
- `perf-smoke` (`tools/perf-smoke`, FEAT-0032): the agent's idle memory and
  CPU for a minute with ten jobs and the vault unlocked, against DESIGN §15's
  budget + 20 %

The smoke test checks four things:

- the exe is GUI-subsystem
- `--version` works
- `--self-test` passes
- the self-test wrote nothing outside its data folder: no `%APPDATA%`,
  `%LOCALAPPDATA%` or `%TEMP%` entry, no change to the HKCU `Run` value, and
  no change to the `\LaunchDeck\` scheduled tasks

Each workflow also runs:

- `scripts/ci-preflight.ps1`: fails on conflict markers, checks that every
  script parses, and detects the workspace
- the release planner's Pester tests

**Before M0 there is no `Cargo.toml`.** CI then runs only those preflight
checks and the Pester tests, and passes with a notice that the Rust steps
were skipped. Release planning likewise stops with a notice.

**Where a notice or warning shows.** GitHub shows `::notice::` and
`::warning::` lines as annotations on the run page, and the step summary
below it. Forgejo shows neither: there they are only lines in the step's log.
On Forgejo, open the run and expand the step that wrote them: **Conflict
markers, scripts, workspace** in CI, **Plan the release** for a release that
stopped, and **Hand the release to the GitHub mirror** for the hand-off.

**The Forgejo runner is the owner's own Windows machine:**

- Every whole-workspace build on it passes `-j 4`.
- Nobody runs a local `cargo` command while a job is running.
- Its Forgejo workflows use no published actions, because the runner can't
  fetch them (forgejo#2809). They check out with plain `git` instead.

The `.github/` jobs are guarded with
`if: github.server_url == 'https://github.com'`, because Forgejo Actions also
reads `.github/workflows/`.

**The Linux job's crate list is derived, not hard-coded.** It is every
workspace member except `launchdeck-platform-win` and the members that depend
on it, read from `cargo metadata`. A crate that depends on
`launchdeck-platform-win` only under `cfg(windows)` is also left out. The job
fails outright if that would drop `launchdeck-core`, `-vault`, `-sync` or
`-macro`, which must stay platform-agnostic.

## Branch flow

1. Work on a branch.
2. Push it. Both forges' CI run.
3. Wait for both to go green.
4. Merge into `main` and push.

Never merge red. `ci.yml` on Forgejo skips `main`, because `release.yml` owns
it: the single runner empties its working copy on entry, and two workflows on
one commit would destroy each other's files. `release.yml` re-runs the gate
before it publishes anything.

## Releases

**Publishing is off until the owner turns it on.** Set the Forgejo repository
variable `LD_RELEASES` to `on` ([step 3](#3-add-the-secrets-and-variables)).
When releases should start is open question 14 in
[ROADMAP.md](ROADMAP.md#open-questions). Until it is on, every push to `main`
stops after planning and nothing is tagged. The run is green, and its
**Plan the release** step log says why it stopped. Before M0 that is
"No Cargo.toml yet"; the planner checks for `Cargo.toml` before it checks
`LD_RELEASES`, so "Publishing is off" appears only once the workspace exists.
GitHub runs only CI on `main`: its release workflow starts when a `v*` tag
arrives, and only Forgejo's release job creates one.

**Once it is on**, every push to `main` is a release candidate.
`scripts/next-release.ps1` reads the commit subjects since the last tag:

| Commits | Bump |
|---|---|
| `feat!:` or a `BREAKING CHANGE:` footer | major |
| `feat:` | minor |
| `fix:`, `perf:`, `security:` | patch |
| only `docs:`, `chore:`, `refactor:`, `test:`, `ci:`, `style:`, `build:` | no release |

A push to `beta` publishes `vX.Y.Z-beta.N`. Nobody tags or publishes by hand.

**The Forgejo release job, in order:**

1. Plan the version.
2. Re-run the gate.
3. Bump `Cargo.toml`, `Cargo.lock` and `docs/CHANGELOG.md`.
4. Commit `chore(release): vX.Y.Z [skip ci]` and tag it.
5. Build, package and sign.
6. Push the commit and the tag, and prove from the remote's side that they
   landed.
7. Publish.
8. Verify the release as a user would (`scripts/verify-release.ps1`).
9. Hand the tag to GitHub (`scripts/push-to-mirror.ps1`).

**GitHub then builds the same tag:**

- It refuses if the tag disagrees with `Cargo.toml` at that commit, or if the
  tag's commit is not on its branch.
- Its release body is read back out of `docs/CHANGELOG.md`, so both forges
  publish the same notes.
- Each forge's exe and manifest point at that forge, so a copy updates from
  where it was downloaded.

**Release assets are a contract** (ADR-021). The M5 updater reads these by
name, so renaming one breaks every installed copy:

| Asset | What |
|---|---|
| `LaunchDeck.exe` | the bare executable |
| `launchdeck-<version>-windows-x64.zip` | the portable zip: the exe, `README.txt`, `LICENSE`, `THIRD_PARTY_NOTICES.md` and the notes |
| `manifest.json` | version, channel, and each asset with its size and SHA-256 |
| `manifest.json.minisig` | the minisign signature of the manifest |
| `SHA256SUMS.txt` | checksums for humans and scripts |
| `CHANGELOG-<version>.md` | the release notes, also the release body |

**`THIRD_PARTY_NOTICES.md` is generated, never hand-written.** Run
`pwsh -File scripts/make-notices.ps1`, which uses cargo-about with `about.toml`
and `about.hbs`. Packaging throws if the file is missing. Regenerate it
whenever `Cargo.lock` changes.

**Only the Unreleased section of `docs/CHANGELOG.md` is hand-edited.** The
release job replaces it with the generated notes. Released sections belong to
the workflow.

**A red run after "Published vX.Y.Z with N assets" is a verification
failure**, not a failed release: the release is already live. Confirm with:

```powershell
pwsh -File scripts/verify-release.ps1 -Tag v0.1.0 -Server https://<forgejo-host> -Repository <owner>/launch-deck
```

---

## Setup guide

Do these steps in order, once, after creating the two repositories. Steps 1–3
are needed for CI. The key in step 2 and publishing in step 5 matter only
once releases should start, but setting the key up now costs nothing.

Placeholders used below:

- `<forgejo-host>`: your Forgejo address, without `https://`
- `<owner>`: your account name on each forge

### 1. Create the repositories and connect this folder

1. **On Forgejo, create an empty repository** `launch-deck`: no README, no
   licence, no `.gitignore`.
2. **Turn on Actions for it.** In the repository, open **Settings** → **Units**
   (on older versions, **Settings** → **Repository** → **Advanced Settings**)
   and tick **Actions**. Save.
3. **Make sure your Windows runner serves this repository.** Look under
   **Site administration → Actions → Runners**, or your user's **Settings →
   Actions → Runners**.
   - A runner registered at **user**, **organisation** or **instance** level
     serves every repository under it.
   - One registered to a single sibling repository does not.
   - The workflows ask for the label `windows-latest`.
4. **On GitHub, create an empty public repository** `launch-deck`. Again: no
   README, no licence, no `.gitignore`.
5. **Connect this folder:**

```powershell
git init --initial-branch=main
```

```powershell
git remote add origin https://<forgejo-host>/<owner>/launch-deck.git
```

```powershell
git remote set-url --add --push origin https://<forgejo-host>/<owner>/launch-deck.git
```

```powershell
git remote set-url --add --push origin https://github.com/<owner>/launch-deck.git
```

```powershell
git remote add github https://github.com/<owner>/launch-deck.git
```

With both `--push` URLs, `git push origin` goes to both forges. The separate
`github` remote is only for fetching, used by `scripts/sync-from-github.ps1`.
Check the result with `git remote -v`: `origin` should show one fetch URL and
two push URLs.

### 2. Make the signing key

Follow [keys/README.md](../keys/README.md#generating-the-pair-once-by-the-owner):

1. Install `rsign2`.
2. Generate an **unencrypted** pair. The secret key goes to
   `$HOME\launchdeck-minisign.key`, outside the project.
3. Commit `keys/minisign.pub`.

Keep the secret key file open for step 3, then store it offline and delete it.

### 3. Add the secrets and variables

**Secrets** are hidden values. Nobody can read one back after saving, not
even you, so to change one you overwrite it. **Variables** are plain
settings.

Names are case-sensitive. Neither forge accepts a name starting with
`GITHUB_`, and Forgejo also refuses `GITEA_` and `FORGEJO_`. That is why
every name here starts with `LD_`.

#### On Forgejo

In the repository, open **Settings** → **Actions** → **Secrets** → **Add
secret**. Add each secret:

| Secret | Value | Needed |
|---|---|---|
| `LD_MINISIGN_KEY` | The **whole** contents of `launchdeck-minisign.key`: both lines, the `untrusted comment:` line and the base64 line | For releases |
| `LD_GITHUB_MIRROR_URL` | `https://github.com/<owner>/launch-deck.git`, a plain HTTPS URL with no credentials in it | For releases to reach GitHub |
| `LD_GITHUB_MIRROR_TOKEN` | The GitHub token from [step 4](#4-make-the-github-token-the-api-key) | For releases to reach GitHub |
| `LD_FORGE_UPLOAD_URL` | *Optional.* Your Forgejo's own LAN address, such as `http://192.168.1.10:3000`, so large assets don't upload through a proxy that cuts long requests. Leave it unset if the forge isn't behind one | No |

Then open **Settings** → **Actions** → **Variables** → **Add variable**:

| Variable | Value | Needed |
|---|---|---|
| `LD_TAGGER_EMAIL` | An email address on your Forgejo account, so release tags are attributed to you rather than "Ghost" | For releases |
| `LD_RELEASES` | Leave it unset for now. `on` turns publishing on; see [step 5](#5-turn-on-publishing-when-releases-should-start) | For releases |

**Forgejo needs no API key of its own.** Each run gets an automatic token
(`secrets.GITHUB_TOKEN`) that can push to, tag and publish releases on this
repository.

#### On GitHub

In the repository, open **Settings** → **Secrets and variables** →
**Actions**. On the **Secrets** tab, choose **New repository secret**:

| Secret | Value | Needed |
|---|---|---|
| `LD_MINISIGN_KEY` | The **same** two lines as on Forgejo. Both forges sign with the one Launch Deck key | For releases |

**GitHub needs no API key either.** Its automatic token publishes the
release, and the workflow asks for `contents: write` itself. The only token
in this setup is the one in step 4, and it is stored on **Forgejo**, because
Forgejo is the side that pushes to GitHub.

### 4. Make the GitHub token (the "API key")

This token lets Forgejo's release job push the release commit and tag to
GitHub and start GitHub's release run.

1. On github.com, open your avatar → **Settings** → **Developer settings** →
   **Personal access tokens** → **Fine-grained tokens** → **Generate new
   token**.
2. **Token name:** `launch-deck mirror (Forgejo release job)`.
3. **Expiration:** the longest your account allows. Then put a calendar
   reminder a week before it expires (see below).
4. **Resource owner:** the account that owns the mirror.
5. **Repository access:** **Only select repositories** → `launch-deck`.
   Fine-grained tokens grant nothing by default.
6. **Repository permissions**, all **Read and write**:
   - **Contents**: push the branch and the tag
   - **Workflows**: a pushed history can touch `.github/workflows/`, and
     GitHub refuses such a push without it
   - **Actions**: GitHub won't start a run for a `[skip ci]` commit's tag on
     its own, so the script starts the mirror's release run through the API

   **Metadata: Read** is added automatically.
7. **Generate**, copy the token, and paste it into the Forgejo secret
   `LD_GITHUB_MIRROR_TOKEN`. Don't save it anywhere else.

**When it expires**, the next release still publishes on Forgejo, but the
hand-off fails with a 401 and GitHub gets nothing. Generate a new token and
overwrite the secret. You can then publish the missed tag on GitHub by hand:
**Actions** → **Release** → **Run workflow**, tag `vX.Y.Z`.

**Reading a failure:**

- A **403** on the tag push means the URL is right and the token is short of
  permissions.
- A **404** means the URL is wrong, or the token can't see the repository.

**If the mirror secrets are missing**, the hand-off step doesn't fail: it
prints a warning and exits 0. On Forgejo that warning is only in the
**Hand the release to the GitHub mirror** step log, so read it for the first
release.

### 5. Turn on publishing (when releases should start)

1. Check that `LD_MINISIGN_KEY` is set on both forges, `keys/minisign.pub` is
   committed, and `LD_TAGGER_EMAIL` is set on Forgejo.
2. On Forgejo, set the variable `LD_RELEASES` to `on`.
3. The next push to `main` with a `feat:` or `fix:` commit publishes. The
   first release is `0.1.0`.
4. Watch that first run to the end:
   - "Published v0.1.0" appears.
   - The verification step passes.
   - The **Hand the release to the GitHub mirror** step log says "pushed
     v0.1.0 to the GitHub mirror".
   - GitHub's **Actions** tab shows its own Release run for `v0.1.0`, green.

### Setup checklist

- [ ] Forgejo repository created, with Actions turned on and served by the
  Windows runner
- [ ] GitHub repository created
- [ ] `origin` has the Forgejo fetch URL and both push URLs, and `github`
  is a fetch remote
- [ ] Key pair generated **unencrypted**, `keys/minisign.pub` committed, key
  id recorded in `keys/README.md`
- [ ] Forgejo secrets set: `LD_MINISIGN_KEY`, `LD_GITHUB_MIRROR_URL`,
  `LD_GITHUB_MIRROR_TOKEN` (and optionally `LD_FORGE_UPLOAD_URL`)
- [ ] Forgejo variable `LD_TAGGER_EMAIL` set
- [ ] GitHub secret `LD_MINISIGN_KEY` set
- [ ] Secret key stored offline and deleted from this machine
- [ ] Token expiry in the calendar
- [ ] First branch pushed, with both CI runs green
- [ ] *(When releases start)* `LD_RELEASES` = `on`, and the first release
  watched to the end
