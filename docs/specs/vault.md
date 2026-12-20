# Spec — Vault

**Status:** reviewed and approved by the owner, 2026-12-16 · **Last updated:** 2026-12-16 · **Source:** docs/DESIGN.md §6, §14 · **ADR:** ADR-005, ADR-016, ADR-024, ADR-030
**Owner crates:** `launchdeck-vault` (format, crypto, entries); `launchdeck-platform-win` (DPAPI, FEAT-0020) · **Milestone:** M1 (FEAT-0019)

## 1. Purpose

The vault is the only place a secret lives at rest: container passwords and
keyfile bytes, and tokens for scripts (DESIGN §6.3). A copy of the data folder
must reveal nothing without the master password, a recovery key or this PC's
DPAPI wrap. This spec pins the file's bytes, the key handling, the save and
recovery rules, and what the crate refuses. It doesn't cover the unlock window,
DPAPI or auto-lock (FEAT-0020) or the Vault settings page (M3). The vault never
holds network passwords (ADR-006).

## 2. User stories

- As a privacy-minded user, I want a stolen USB stick to give away none of my
  container passwords, so that losing it costs me the stick and nothing more.
- As a portable-toolkit user, I want the vault to open on another PC with the
  master password, so that moving the folder just works.
- As a user who forgot the master password, I want a printed recovery key to
  get me back in, so that I don't lose every entry.
- As any user, I want a crash in the middle of a save to leave a vault that
  opens, so that one bad moment doesn't lose the vault.

## 3. Surfaces

M1 has no Vault page yet:

- The agent unlocks the vault at start (FEAT-0020's window or DPAPI) and locks
  it from the tray's **Lock Vault**.
- `--self-test` round-trips a vault in memory with a `test-password-…` fixture
  and writes nothing.
- How a vault is created and a container entry added in M1, before the
  settings app exists, is **Q19** (answered): the unlock window (FEAT-0020)
  creates a vault when there's none, and `--vault-add` opens a small window
  that adds one entry through the agent. A secret never goes on a command
  line. The crate's API is the same whichever surface calls it.
- **The add window** (FEAT-0033, owner's answers 2026-12-20):
  - `--vault-add` posts the running agent's window a message with no
    payload; the agent opens the window itself. Locked or no vault: the
    unlock (or create) window comes first, then the add window.
  - Fields: entry type (Container or Generic Secret), id, and for a
    container volume (with Browse), password typed twice, keyfile (with
    Browse, read by the agent, at most 1 MiB), PIM and hash; for a generic
    secret its value; notes.
  - An id already in the vault is refused; changing or removing an entry
    waits for the Vault page. The keyfile is read and the vault saved on
    the vault worker, never on the UI thread, and the id is checked then.
  - Locking the vault closes the window, and what was typed goes with it.

## 4. The vault

### 4.1 Keys

| Key | Size | Where it comes from | Where it lives |
|---|---|---|---|
| Vault key | 32 bytes | `getrandom` when the vault is created; never changes | Only in the agent's memory while unlocked, in `Zeroizing<[u8; 32]>` |
| Password KEK | 32 bytes | Argon2id(master password, salt, header's parameters) | Only during unlock or a password change, then zeroized |
| Recovery key | 32 bytes | `getrandom`, when the user asks for one | Shown once, never stored. It's the KEK of the recovery slot as it is (it's already uniformly random) |
| DPAPI wrap | — | FEAT-0020 | `vault\dpapi-<hash>.bin`, outside the header (DESIGN §6.2) |

The master password is the UTF-8 bytes as typed, with no normalisation. It is
a `SecretString` from the moment it's read, and is dropped (zeroized) once the
KEK is derived.

### 4.2 File layout (format 1)

`vault\vault.ldv`. Every integer is little-endian. The header has a fixed size
of **208 bytes**:

| Offset | Size | Field | Notes |
|---|---|---|---|
| 0 | 8 | magic | `LDVAULT` and a zero byte |
| 8 | 2 | format | `1` |
| 10 | 1 | KDF id | `1` = Argon2id, version 0x13 |
| 11 | 1 | flags | bit 0: the recovery slot is in use. Other bits must be 0 |
| 12 | 4 | Argon2 memory | in KiB |
| 16 | 4 | Argon2 passes | `t` |
| 20 | 4 | Argon2 lanes | `p` |
| 24 | 16 | salt | random, new on every password change |
| 40 | 24 | password wrap nonce | |
| 64 | 48 | password-wrapped vault key | 32 bytes plus a 16-byte tag |
| 112 | 24 | recovery wrap nonce | zeros when the slot isn't in use |
| 136 | 48 | recovery-wrapped vault key | zeros when the slot isn't in use |
| 184 | 24 | body nonce | new on every save |
| 208 | rest | body | ciphertext and its 16-byte tag |

**What each seal covers** (all XChaCha20-Poly1305):

| Seal | Key | Associated data |
|---|---|---|
| Password wrap | password KEK | bytes 0–10 and 12–39 (magic, format, KDF id, KDF parameters, salt: everything up to the salt but the flags byte) and the label `ld-vault-password-wrap` |
| Recovery wrap | recovery key | bytes 0–9 (magic and format) and the label `ld-vault-recovery-wrap` |
| Body | vault key | the whole header, bytes 0–207 |

- The password wrap binds the KDF parameters and the salt, so editing them
  fails the unwrap.
- Neither wrap covers the flags byte. Adding or removing a recovery key flips
  it, and that must not break the password wrap: re-sealing it needs the
  password KEK, which isn't kept, and a DPAPI unlock never derives it.
- The recovery wrap doesn't cover the salt, because a password change mustn't
  need the recovery key, which isn't stored.
- The body covers the whole header, so tampering with any header byte fails
  the body, as DESIGN §6.1 says.

**Nonces.** Every nonce is 24 random bytes from `getrandom`, never a counter.
- The body nonce is new on every save.
- A wrap's nonce is new every time that wrap is written: at creation, on a
  password change, and when a recovery key is added or replaced.
- A save that changes neither the password nor the recovery key copies both
  wraps byte for byte. Nothing is re-sealed, so no nonce is used twice.
- Any re-seal uses a fresh nonce. That includes a wrap whose associated data
  changed. Under XChaCha20-Poly1305, reusing a nonce with different
  associated data reuses the Poly1305 key.

**Refused at open,** before any KDF runs. Each case is a typed error that
contains no secret:
- a file under 208 + 16 bytes, or over 16 MiB
- the wrong magic
- a format newer than 1 ("use a newer Launch Deck")
- an unknown KDF id
- a flag bit that isn't defined
- Argon2 parameters outside these bounds:
  - memory 19 MiB to 1 GiB
  - passes 1 to 10
  - lanes 1 to 4

The upper bounds stop a hostile header from making unlock take minutes or
exhaust memory.

### 4.3 Key derivation (ADR-030)

- **New vaults:** Argon2id, **memory 256 MiB, 4 passes, 1 lane**, 32-byte
  output.
  - Measured on the owner's PC (Intel i7-1360P, release build,
    2026-12-16): 0.49 s.
  - The 19 MiB minimum with 1 pass took 0.01 s there.
  - DESIGN's starting point (64 MiB, 3 passes) took 0.10 s there, below §6.1's
    0.5–1 s target.
  - The `argon2` crate computes lanes one after another, so more lanes don't
    make it faster here.
- **The memory is only borrowed during unlock.** The 256 MiB is allocated for
  the unlock and freed straight after. It isn't idle memory (DESIGN §15), but
  the agent briefly peaks at about 270 MB while unlocking.
- **The `argon2` crate's `zeroize` feature is on,** so the working memory,
  which holds data derived from the password, is wiped before it's freed.
- **Parameters are stored in the header,** so a vault made with other values
  still opens. A password change writes the current defaults. Nothing
  re-derives silently.

### 4.4 Body

- The plaintext is TOML: `format = 1`, then `[[entry]]` tables. It's built and
  parsed in `Zeroizing` buffers.
- **Known residue:** the `toml` parser makes its own copies of strings, which
  aren't zeroized when freed. The window is the parse at unlock and the
  serialise at save. Secret fields are moved into `SecretString` or
  `SecretBox<[u8]>` as soon as they're parsed. A no-copy binary body would
  close this gap at the cost of a second format to maintain. This spec accepts
  the residue; ADR-030 records it.
- **No padding.** The body's length shows roughly how many entries there are.
  That's accepted.

**Entries:**

| Field | Type | Every entry | Notes |
|---|---|---|---|
| `id` | string | yes | Stable. Jobs name it (`vault_entry`, `secret_env`) |
| `type` | string | yes | `container` or `generic_secret` |
| `created`, `changed` | date-time strings | yes | |
| `notes` | string | no | Kept as a secret, because people paste things into notes |

| `container` field | Type | Secret? |
|---|---|---|
| `volume` | path | no |
| `password` | string | yes |
| `keyfile` | base64 string, up to 1 MiB of bytes (VeraCrypt reads no more than the first 1 MiB) | yes. The keyfile served over the pipe (ADR-024) |
| `keyfile_paths` | array of paths | no. Keyfiles kept as files |
| `pim` | integer | no. It's on VeraCrypt's command line anyway |
| `hash` | string | no. The add window offers `sha512`, `sha256`, `whirlpool` and `streebog` (VeraCrypt 1.25.9's `/hash` values), or none, and VeraCrypt tries each. `ripemd160` isn't offered: 1.26 dropped it |

A container needs a `password`, a `keyfile`, or both.

| `generic_secret` field | Type | Secret? |
|---|---|---|
| `value` | string | yes |

The body also holds the list of PCs this vault is remembered on (DESIGN
§6.2), as `[[remembered_pc]]` with a name and a date. FEAT-0020 writes it.

### 4.5 Operations

| Operation | What happens |
|---|---|
| Create | Asks for the master password twice. Makes the vault key and salt, writes the header and an empty body, then saves. Says, before creating, that a forgotten master password can't be recovered without a recovery key |
| Unlock with the password | Checks the header (§4.2), runs the KDF, unwraps the key, decrypts the body |
| Unlock with the recovery key | Unwraps the recovery slot, then **requires a new master password**, saved at once (Q18, answered) |
| Lock | Drops the vault key and every decrypted entry, which zeroizes them |
| Change the master password | Needs the vault unlocked and the old password typed again. New salt, current KDF defaults, new password wrap, fresh body nonce, in one save. DPAPI wraps and the recovery slot stay valid |
| Add, replace or remove the recovery key | Writes or clears the recovery slot in one save. A new key replaces the old one, which stops working. How it is shown is Q17 (answered): once, as 52 characters in groups of four |
| Add, change or remove an entry | Changes the body in one save |

### 4.6 Saving and recovery

**A save** (one writer: the agent):
1. Write `vault.ldv.tmp`, then flush it to disk (`sync_all`).
2. Rename `vault.ldv` to `vault.ldv.bak`, replacing the old `.bak`.
3. Rename `vault.ldv.tmp` to `vault.ldv`.

**At open,** if `vault.ldv` is missing, which means a crash between steps 2
and 3, the vault tries `vault.ldv.tmp` and then `vault.ldv.bak`. It uses the
first one that authenticates. A `.tmp` is renamed into place, as the save
would have done; a `.bak` is copied, so it stays as the backup.
- A crash during a password change leaves the new password in `.tmp` and the
  old one in `.bak`. Whichever password the user types opens its own copy;
  the old one undoes a change that never finished.

**A `vault.ldv` that unwraps but whose body fails** is damaged, not a wrong
password:
- the open fails with "the vault file is damaged"
- it offers `.bak`, naming its path
- nothing is deleted

**A wrong password and a tampered salt or KDF parameters** can't be told
apart. Both say "wrong password".

### 4.7 Wrong passwords

- After three wrong passwords in a row, the next try waits 30 s, then 60 s,
  120 s, and so on (DESIGN §6.2), up to **15 minutes** (Q16, answered).
- The count is kept in the agent's memory and resets on a correct password or
  an agent restart (Q16, answered).
- It never locks the vault out, deletes anything or changes the file.
- This only slows down someone at the keyboard. An offline attacker with a
  copy of the file is slowed only by Argon2id.

## 5. Data

| Path | What |
|---|---|
| `vault\vault.ldv` | The vault, format 1 |
| `vault\vault.ldv.bak` | The previous good save |
| `vault\vault.ldv.tmp` | Only during a save, or after a crash in one |
| `vault\dpapi-<hash>.bin` | FEAT-0020 |

- `config.toml [vault]` belongs to FEAT-0020 (unlock mode and auto-lock).
- Format 2 is needed for any change to the header layout, a seal's associated
  data or label, or the body's required fields. An older agent refuses a newer
  vault and never rewrites it.

## 6. Scheduling, threads and idle cost

- Unlock runs on a worker thread (`vault-worker`, ADR-031; the runner pool once
  it exists), never on the UI thread, because the KDF takes about 0.5 s.
- Nothing about the vault runs while the agent idles.
- No vault operation retries: a wrong password is never retried (DESIGN §4.4).

## 7. Secrets and destructive operations

- **No secret has a printable form.**
  - No `Debug` on types that hold secrets, except through `secrecy`.
  - Errors carry only the operation and the reason, never a value.
  - Test passwords are `test-password-…` fixtures, which the secret-leak test
    (FEAT-0021) searches for.
- **No secret leaves the crate,** except:
  - to the runner, for VeraCrypt through ADR-024's routes and for scripts as
    environment variables
  - to the settings process, only after the user clicks **Show** (DESIGN
    §6.4)
- **The only writes are the three files of §4.6.** A save never leaves fewer
  than one good copy: `.bak` is replaced only by the file that was
  `vault.ldv`, and `.tmp` is complete and flushed before either rename.

## 8. Failure and offline behaviour

| Case | What the user sees |
|---|---|
| No `vault.ldv` and no `.tmp` or `.bak` | No vault yet. Jobs that need one record `failure`, "the vault doesn't exist yet", and aren't retried |
| Locked when a job needs it | DESIGN §6.2's unlock mode decides: ask now, or the job waits and records `blocked`, naming the vault |
| Damaged file | §4.6 |
| Data folder read-only | The save fails with the folder named, and the vault in memory is unchanged |

## 9. Testing

- Round trip: create, save, lock, open, and read back every field.
- A wrong password is refused.
- Tampering is detected: a byte flipped in each header field and in the body
  is refused, and no flip opens.
- After a password change, the old password fails and the new one, the
  recovery key and the body all still work.
- Recovery after a crash at each step of a save (§4.6), with real files in a
  temp folder.
- Header bounds: oversized KDF parameters are refused before the KDF runs.
- Adding a recovery key after a key-only unlock (the DPAPI path, with no
  password KEK) leaves the password working: unlock from the vault key alone,
  add a recovery key, save, lock, then unlock with the password.
- A committed fixture: `crates/launchdeck-vault/tests/fixtures/format1.ldv`,
  made once with a `test-password-…` fixture and fake entries. A test opens
  those committed bytes, so the format can't drift unnoticed.
- KDF cost in tests: the crate has one constructor that takes explicit Argon2
  parameters, checked against the same open bounds as any vault. Unit tests,
  `--self-test` and the secret-leak test (FEAT-0021) use the minimum, 19 MiB
  and 1 pass (0.01 s). There is no test-only bypass.
