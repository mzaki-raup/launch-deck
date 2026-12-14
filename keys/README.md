# Release signing keys

`minisign.pub` is the public half of the Ed25519 key that signs every
release's `manifest.json` (ADR-015, ADR-021). It is committed here so
`scripts/verify-release.ps1` can check a release. From M5 it is also embedded
in the app, so the updater refuses anything not signed by it (DESIGN §16).

The private key exists only as the `LD_MINISIGN_KEY` secret on both forges
and in the owner's offline backup. It is never committed: `.gitignore`
excludes every file in this folder except `README.md` and `minisign.pub`,
plus `*.key` and `*.sec` anywhere in the tree.

**Launch Deck has a key of its own.** Never reuse a sibling project's key:
one leaked key would then let someone sign updates for every project.

## Current key

| Key id | Generated | Status |
|---|---|---|
| *235637645920799C* | 2026-12-14 | |

The key id is the one `rsign` prints in the public key's comment line and
embeds in every signature.

## Generating the pair (once, by the owner)

Run this from the project folder. The secret key goes **outside** the
project, so it can't be committed by accident:

```powershell
cargo install rsign2 --locked
rsign generate --unencrypted -p keys/minisign.pub -s "$HOME\launchdeck-minisign.key"
```

**Use `--unencrypted`, not `-W`.** A key made with `-W` is still stored
encrypted, and `rsign sign` then asks for its (empty) password on the
console. A CI job can't answer that; the release step times out after 60 s
with a message pointing here.

Then:

1. Commit `keys/minisign.pub`, and fill in the key id and date in the table
   above.
2. Put the **whole contents** of `launchdeck-minisign.key` (both lines: the
   `untrusted comment:` line and the base64 line) into the `LD_MINISIGN_KEY`
   secret on **both** forges. [docs/CI-CD.md](../docs/CI-CD.md#3-add-the-secrets-and-variables)
   has the clicks for each.
3. Copy `launchdeck-minisign.key` to offline storage, such as an encrypted
   USB stick or a password manager's secure note. Then delete it from the
   working machine.

Do all of this **before the first `feat:` or `fix:` reaches `main` with
publishing on**. Otherwise every push re-attempts the same release and fails
at signing (docs/GOTCHAS.md).

## Rotation

1. Generate a new pair.
2. Add the new public key to `keys/`. From M5, also add it to the app's
   embedded key list.
3. Ship one release signed with the **old** key, so installed copies learn the
   new one.
4. Switch `LD_MINISIGN_KEY` to the new secret on both forges.

## If the secret key leaks

Rotate at once, as above. Before M5 nothing trusts the key except
`verify-release.ps1`, so a leak costs only the rotation. After M5, record the
incident as an ADR.
