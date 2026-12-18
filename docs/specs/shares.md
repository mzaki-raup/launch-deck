# Spec — Network shares

**Status:** Accepted (owner, 2026-12-18: questions 50 and 51) · **Milestone:** M1 · **Item:** FEAT-0027
**Design:** [DESIGN §5.2](../DESIGN.md#52-network-shares-and-credential-manager), [§7](../DESIGN.md#7-secure-mounts) · ADR-006, ADR-025

## 1. Purpose

A `mount` job with `target = "share"` connects or disconnects one network
share, optionally at a drive letter, with the credential Windows has saved
for its server. Launch Deck never stores, reads or sends a network password,
and never sends a user name of its own.

## 2. User stories

- My NAS share is connected before the sync and script jobs that need it
  run, with no prompt.
- When the NAS is off I am told so within seconds, and the job tries again
  a minute later.
- When Windows' saved credential is wrong I am told that, once, and the
  server doesn't see a row of failed logons.
- When I exit Launch Deck the shares it connected are disconnected; the
  ones I connected myself stay.

## 3. Surfaces

- `jobs.toml`: the fields in [jobs.md](jobs.md) (`path`, `letter`,
  `action`).
- `config.toml`: `[general] dismount_on_exit` ([mounts.md §5.1](mounts.md)),
  which covers shares too.
- The run history: one row per attempt, kind `share`.
- `logs\mount.log`: each connect and disconnect, how long it took, and
  Windows' error code when it refused.
- The Mounts page is M3.

## 4. A connect, step by step

| Step | Outcome when it stops there |
|---|---|
| 1. What the letter and Windows' connection list hold (§4.2) | already connected: `success`; the letter is taken: failure, not retried |
| 2. Does the server answer (§4.3) | no: failure, **retried** |
| 3. Windows connects (§4.4) | Windows' code decides (§4.4) |
| 4. Remembered as Launch Deck's own (§4.6) | `success` |

### 4.2 Before the connect

Launch Deck asks Windows for its disk connections (`WNetOpenEnumW`,
connected resources). No server is asked.

| The job has… | And Windows has… | Result |
|---|---|---|
| a letter | that letter connected to the job's share | `success`, "already connected as U:" |
| a letter | that letter connected to another share | failure, not retried, naming that share |
| a letter | that letter in use by a disk, a VeraCrypt volume or anything else | failure, not retried, naming what holds it |
| a letter | the letter free | go on |
| no letter | a connection without a letter to the job's share | `success`, "already connected" |
| no letter | anything else, including the same share at a letter | go on |

Share paths are compared without case and without a trailing `\`.

### 4.3 The reachability check

A TCP connection to the server's port 445, given up after **2 seconds**.
Without it, Windows holds the runner for 42 s on a server that is off
(ADR-025).

- The 2 s are for the connection. Looking the server's name up comes first
  and is Windows' own wait, which Launch Deck doesn't bound: about 1 to 3 s
  was seen for a PC's name on the LAN, and a name nobody answers for, or a
  DNS server that is down, can take 10 s or more.
- IPv4 addresses are tried before IPv6 ones, so an IPv6 address nothing
  answers on can't use the 2 s up.
- If Exit comes during the check, the run ends `cancelled` and Windows is
  not asked to connect.
- A path with no server in it (`\\` alone) is a failure, not retried.
- Not reachable is a failure that is **retried**: "the server isn't
  reachable", with which of these it was: its name wasn't found, no answer
  within 2 s, it answers but not for file sharing, no route to it.

### 4.4 The call

`WNetAddConnection2W` with:

- **a null pointer for the user name and for the password**, so Windows
  applies the credential saved for the server. Never an empty string, which
  is an explicit empty credential (denied, 5), and never a user name, which
  makes Windows try the session's password for it (a failed logon, 1326);
- `CONNECT_TEMPORARY`: the connection lasts for the Windows session and
  nothing is written to `HKCU\Network`;
- the share path, and the letter as the local name when the job has one.

**No saved credential (question 51).** Launch Deck connects anyway and lets
Windows decide: it tries the user's own Windows logon, which is right when
the server knows that account. A rejection is not retried, so a run makes
at most one failed logon on the server.

| Windows answers | Outcome | Retried |
|---|---|---|
| 0 | `success`, "connected as U:" | |
| 1219 | "this PC is already connected to *server* with another account… Disconnect that connection first" | no |
| 1326, 5, 86 | "*server* rejected the credential Windows has for it. Save the right user name and password for *server* in Windows Credential Manager" | no |
| 1327, 1330, 1331, 1793, 1907, 1909, 1385, 1272 (the account is restricted, expired, disabled or locked out, its password expired, or guest logons are blocked) | "*server* refused the account Windows used:" and Windows' sentence. "Fix the account on *server*, or save another one for it" | no |
| 67 | "*server* has no share with that name, or it went away" | yes |
| 53 | "the server isn't reachable" | yes |
| 85, 1202 | "Windows already uses the drive letter U: for another network drive" | no |
| anything else | Windows' own sentence for the code, with the code after it. For 1208 (a network provider's own error), the provider's code and sentence | yes |

### 4.5 Disconnect

A job with `action = "dismount"` disconnects its letter, or its share when
it has no letter, with `WNetCancelConnection2W`: no flags, **never forced**.

| Case | Outcome |
|---|---|
| Nothing connected there | `success`, "nothing to disconnect at U:". Nothing is called |
| Disconnected | `success`, "disconnected U:" |
| Files are open on it (2401, 2404) | failure, **retried**: "files are open on it… Launch Deck never forces a disconnect" |

A disconnect job disconnects what is at its letter whoever connected it.

### 4.6 On Exit (question 50)

With `dismount_on_exit = true`, after every run has stopped and after the
VeraCrypt volumes are dismounted (a container file may be on a share):

- Launch Deck disconnects **only what its share jobs connected since it
  started**, the latest first. A share that was already connected when its
  job ran, or that the user connected by hand, stays.
- Each is looked up in Windows' list first and disconnected only if it is
  still the same letter to the same share. A letter the user has since
  given to another share is left alone.
- Never forced. A share with open files stays connected and is written to
  the error log; one that is already gone is passed over.
- The list is kept in memory only. After a crash or a kill, the restarted
  agent finds the shares "already connected" and no longer counts them as
  its own, so they stay at the next Exit.

## 5. Data

Nothing new: no config key, no table, no file. Nothing is written outside
the data folder (no persistent mapping).

## 6. Scheduling, threads and idle cost

- A share job is a run like any other: the scheduler decides when, the
  runner returns an outcome, and retries follow [runner.md §5](runner.md).
- No new thread. The reachability check and the call block the runner
  thread: at most 2 s for a server that is off, about 0.04 s for a share
  that answers, and over 20 s when Windows is rejected (ADR-025). Exit
  doesn't interrupt a call that is under way.
- Nothing here runs while the agent idles.

## 7. Secrets and destructive operations

- No secret is involved: the password stays in Windows Credential Manager
  and is never read (`CredReadW` is not called).
- Nothing is force-disconnected.

## 8. Failure and offline behaviour

§4.3 and §4.4. A share that drops after it was connected is not noticed
here; jobs that use it fail on their own, and the next run of the share job
finds it "already connected" as long as Windows still lists it.

## 9. Implementation notes

- `launchdeck-core/src/share.rs`: the decisions and every text. No Windows
  code.
- `launchdeck-platform-win/src/share.rs`: `connect`, `disconnect`,
  `connections`. The one place the null credentials are written.
- `apps/launchdeck/src/shares.rs`: the run, the reachability check
  (`std::net`), and the list for Exit.

## 10. Open questions

- **ROADMAP question 52 (open):** a share job on a schedule whose saved
  credential is wrong makes one refused logon per scheduled time, which
  can lock the account on the server.
- If Windows can't list its connections, that is logged as a warning and
  the job goes on as if there were none.
- The reachability check is always TCP 445, so paths that aren't SMB on
  that port (`\\wsl$\…`, `\\tsclient\…`, WebDAV's `\\server@SSL\…`)
  are reported as not reachable.

- A job whose `path` is a folder below a share (`\\server\share\folder`)
  connects (ADR-025), but Windows may list the connection under another
  name, so "already connected" may not be recognised and the job connects
  again, which Windows answers with success.
- Logoff and shutdown don't go through Exit (FEAT-0029). Windows ends
  session connections itself then.

## What is implemented (2026-12-18)

All of the above (FEAT-0027).

- **Seen in the running agent** (debug build, scratch data folder, twice,
  the second time after the review's fixes), against the owner's share on
  another PC, named by the owner, with no letter: connected in 7 and 12 ms
  with the credential Windows has, with no prompt (the name lookup before
  it took 1.3 and 2.7 s); listed by `net use`; a script job with `after`
  and `depends_on` on it read the share's root; a minute later "already
  connected"; Exit disconnected it and `net use` was empty again.
- **Seen in the running agent against a server that is off**
  (`192.0.2.1`, a documentation address): each attempt gave up after 2 s,
  was retried three times 10 s apart (`[retry] scheduled_delay = "10s"`),
  and then failed for good; a disconnect job with nothing at its letter
  said so.
- **Not seen, only tested:** a share at a drive letter, every refusal by
  Windows (1219, 1326 and the rest: making them needs a wrong credential
  against a real server, which the ledger forbids), a share with open
  files at Exit, a disconnect job that disconnects something, Exit during
  the reachability check.
- **Not built:** connecting *at startup* (nothing fires `at_startup` until
  FEAT-0029; the checks used a one-minute schedule).
