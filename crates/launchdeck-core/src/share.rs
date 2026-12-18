//! Network share jobs: the decisions (docs/specs/shares.md). What the
//! letter and the connection list mean before a connect, and what Windows'
//! answer means after it. No Windows code: the calls are
//! `launchdeck-platform-win`'s.

use std::time::Duration;

use crate::jobs::ShareJob;
use crate::runs::RunOutcome;

/// SMB's port, for the reachability check.
pub const PORT: u16 = 445;

/// How long the reachability check waits for the server to answer. Without
/// it Windows holds a runner for 42 s on a server that is off (ADR-025).
pub const REACH_TIMEOUT: Duration = Duration::from_secs(2);

/// Windows' error codes this module reads (winerror.h, lmerr.h).
pub mod code {
    pub const ACCESS_DENIED: u32 = 5;
    pub const BAD_NETPATH: u32 = 53;
    pub const BAD_NET_NAME: u32 = 67;
    pub const ALREADY_ASSIGNED: u32 = 85;
    pub const INVALID_PASSWORD: u32 = 86;
    pub const DEVICE_ALREADY_REMEMBERED: u32 = 1202;
    pub const SESSION_CREDENTIAL_CONFLICT: u32 = 1219;
    pub const LOGON_FAILURE: u32 = 1326;
    /// The server knows the account and won't let it in: restricted,
    /// password expired, disabled, expired, password must change, locked
    /// out, logon type not granted, guest logons blocked.
    pub const ACCOUNT: [u32; 8] = [1327, 1330, 1331, 1793, 1907, 1909, 1385, 1272];
    pub const NOT_CONNECTED: u32 = 2250;
    pub const OPEN_FILES: u32 = 2401;
    pub const DEVICE_IN_USE: u32 = 2404;
}

/// A connection Windows has: a mapped letter, or none for a connection
/// without one, and the share it goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub letter: Option<char>,
    pub remote: String,
}

/// What the job's drive letter holds, when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Letter {
    Free,
    /// Something that isn't a network connection: `what` is its label or
    /// its kind, for a message.
    Other {
        what: String,
    },
}

/// What to do about a connect job, before anything is asked of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    Connect,
    /// Success without a call.
    AlreadyConnected,
    /// A failure that isn't retried.
    Refuse(String),
}

/// The server of `\\server\share\…`, for the reachability check.
pub fn server(path: &str) -> Option<&str> {
    let server = path.strip_prefix(r"\\")?.split('\\').next()?;
    (!server.is_empty()).then_some(server)
}

/// Whether two share paths are the same share: Windows compares them
/// without case, and a trailing `\` means nothing.
pub fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\')
        .eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

/// What the job would connect: `U:` or the share itself.
pub fn name(job: &ShareJob) -> String {
    match job.letter {
        Some(letter) => format!("{letter}:"),
        None => job.path.trim_end_matches('\\').to_string(),
    }
}

/// §4.2: `letter` is what the job's letter holds when no connection in
/// `connections` has it.
pub fn before(job: &ShareJob, letter: &Letter, connections: &[Connection]) -> Before {
    let path = &job.path;
    let Some(wanted) = job.letter else {
        return match connections
            .iter()
            .any(|c| c.letter.is_none() && same(&c.remote, path))
        {
            true => Before::AlreadyConnected,
            false => Before::Connect,
        };
    };
    match connections.iter().find(|c| c.letter == Some(wanted)) {
        Some(c) if same(&c.remote, path) => Before::AlreadyConnected,
        Some(c) => Before::Refuse(format!(
            "Couldn't connect {path}: the drive letter {wanted}: is connected to {}. Disconnect it, or choose another letter in the job.",
            c.remote
        )),
        None => match letter {
            Letter::Free => Before::Connect,
            Letter::Other { what } => Before::Refuse(format!(
                "Couldn't connect {path}: the drive letter {wanted}: is in use by {what}. Choose another letter in the job."
            )),
        },
    }
}

fn failed(retryable: bool, error: String) -> RunOutcome {
    RunOutcome::Failure { retryable, error }
}

/// A path the loader let through with no server in it.
pub fn no_server(job: &ShareJob) -> RunOutcome {
    failed(
        false,
        format!(
            r"Couldn't connect {}: the path names no server. Write it as \\server\share in the job.",
            job.path
        ),
    )
}

/// The reachability check failed (§4.3). Retried: the server may be
/// starting, or the network not up yet.
pub fn unreachable(job: &ShareJob, why: &str) -> RunOutcome {
    failed(
        true,
        format!(
            "Couldn't connect {}: the server isn't reachable ({why}). Is it on, and is this PC on its network?",
            job.path
        ),
    )
}

pub fn connected(job: &ShareJob) -> RunOutcome {
    RunOutcome::Success {
        summary: match job.letter {
            Some(letter) => format!("{} connected as {letter}:", job.path),
            None => format!("{} connected", job.path),
        },
    }
}

pub fn already_connected(job: &ShareJob) -> RunOutcome {
    RunOutcome::Success {
        summary: match job.letter {
            Some(letter) => format!("{} is already connected as {letter}:", job.path),
            None => format!("{} is already connected", job.path),
        },
    }
}

/// Windows refused the connection (§4.4). `text` is Windows' own sentence
/// for the code, used only for a code this doesn't know.
pub fn connect_failure(job: &ShareJob, code: u32, text: &str) -> RunOutcome {
    let path = &job.path;
    let server = server(path).unwrap_or(path);
    match code {
        code::SESSION_CREDENTIAL_CONFLICT => failed(
            false,
            format!(
                "Couldn't connect {path}: this PC is already connected to {server} with another account, and Windows allows one account per server. Disconnect that connection first."
            ),
        ),
        code::LOGON_FAILURE | code::ACCESS_DENIED | code::INVALID_PASSWORD => failed(
            false,
            format!(
                "Couldn't connect {path}: {server} rejected the credential Windows has for it. Save the right user name and password for {server} in Windows Credential Manager; Launch Deck never stores a network password."
            ),
        ),
        // Every retry would be one more refused logon on the server.
        c if code::ACCOUNT.contains(&c) => failed(
            false,
            format!(
                "Couldn't connect {path}: {server} refused the account Windows used: {} Fix the account on {server}, or save another one for it in Windows Credential Manager.",
                text.trim()
            ),
        ),
        // The server answered on port 445 a moment ago, so it is the share.
        code::BAD_NET_NAME => failed(
            true,
            format!(
                "Couldn't connect {path}: {server} has no share with that name, or it went away. Check the path in the job."
            ),
        ),
        code::BAD_NETPATH => failed(
            true,
            format!(
                "Couldn't connect {path}: the server isn't reachable. Is it on, and is this PC on its network?"
            ),
        ),
        code::ALREADY_ASSIGNED | code::DEVICE_ALREADY_REMEMBERED => {
            let letter = job.letter.map_or_else(String::new, |l| format!(" {l}:"));
            failed(
                false,
                format!(
                    "Couldn't connect {path}: Windows already uses the drive letter{letter} for another network drive. Choose another letter in the job."
                ),
            )
        }
        _ => failed(
            true,
            format!(
                "Couldn't connect {path}: {} (Windows error {code}).",
                text.trim()
            ),
        ),
    }
}

pub fn disconnected(name: &str) -> RunOutcome {
    RunOutcome::Success {
        summary: format!("disconnected {name}"),
    }
}

pub fn nothing_to_disconnect(name: &str) -> RunOutcome {
    RunOutcome::Success {
        summary: format!("nothing to disconnect at {name}"),
    }
}

/// Windows refused to disconnect (§4.5).
pub fn disconnect_failure(name: &str, code: u32, text: &str) -> RunOutcome {
    match code {
        code::NOT_CONNECTED => nothing_to_disconnect(name),
        // Open files close.
        code::OPEN_FILES | code::DEVICE_IN_USE => failed(
            true,
            format!(
                "Couldn't disconnect {name}: files are open on it. Close them and run the job again; Launch Deck never forces a disconnect."
            ),
        ),
        _ => failed(
            true,
            format!(
                "Couldn't disconnect {name}: {} (Windows error {code}).",
                text.trim()
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::MountAction;

    const PATH: &str = r"\\testserver\share";

    fn job(letter: Option<char>) -> ShareJob {
        ShareJob {
            action: MountAction::Mount,
            path: PATH.into(),
            letter,
        }
    }

    fn connection(letter: Option<char>, remote: &str) -> Connection {
        Connection {
            letter,
            remote: remote.into(),
        }
    }

    fn failure(outcome: RunOutcome) -> (bool, String) {
        match outcome {
            RunOutcome::Failure { retryable, error } => (retryable, error),
            other => panic!("not a failure: {other:?}"),
        }
    }

    #[test]
    fn the_server_of_a_share_path() {
        assert_eq!(server(PATH), Some("testserver"));
        assert_eq!(server(r"\\192.0.2.1\data\folder"), Some("192.0.2.1"));
        assert_eq!(server(r"\\"), None);
        assert_eq!(server(r"D:\share"), None);
    }

    #[test]
    fn share_paths_compare_without_case_or_a_trailing_backslash() {
        assert!(same(PATH, r"\\TESTSERVER\Share\"));
        assert!(!same(PATH, r"\\testserver\share2"));
        assert!(!same(PATH, r"\\testserver\share\folder"));
    }

    #[test]
    fn a_share_without_a_letter() {
        assert_eq!(before(&job(None), &Letter::Free, &[]), Before::Connect);
        // The same share at a letter isn't the connection the job makes.
        let mapped = [connection(Some('U'), PATH)];
        assert_eq!(before(&job(None), &Letter::Free, &mapped), Before::Connect);
        let there = [connection(None, r"\\TestServer\SHARE")];
        assert_eq!(
            before(&job(None), &Letter::Free, &there),
            Before::AlreadyConnected
        );
    }

    #[test]
    fn a_share_with_a_letter() {
        let u = job(Some('U'));
        assert_eq!(before(&u, &Letter::Free, &[]), Before::Connect);
        assert_eq!(
            before(
                &u,
                &Letter::Free,
                &[connection(Some('U'), r"\\TESTSERVER\share")]
            ),
            Before::AlreadyConnected
        );
        let Before::Refuse(why) =
            before(&u, &Letter::Free, &[connection(Some('U'), r"\\other\data")])
        else {
            panic!("refused");
        };
        assert_eq!(
            why,
            r"Couldn't connect \\testserver\share: the drive letter U: is connected to \\other\data. Disconnect it, or choose another letter in the job."
        );
        let taken = Letter::Other {
            what: "the volume \"Backup\"".into(),
        };
        let Before::Refuse(why) = before(&u, &taken, &[]) else {
            panic!("refused");
        };
        assert!(
            why.contains("U: is in use by the volume \"Backup\""),
            "{why}"
        );
    }

    #[test]
    fn windows_codes_become_messages_and_only_some_are_retried() {
        use code::*;
        let u = job(Some('U'));
        for (code, retried, says) in [
            (
                SESSION_CREDENTIAL_CONFLICT,
                false,
                "already connected to testserver with another account",
            ),
            (
                LOGON_FAILURE,
                false,
                "testserver rejected the credential Windows has for it",
            ),
            (ACCESS_DENIED, false, "rejected the credential"),
            (INVALID_PASSWORD, false, "rejected the credential"),
            (BAD_NET_NAME, true, "testserver has no share with that name"),
            (BAD_NETPATH, true, "the server isn't reachable"),
            (
                ALREADY_ASSIGNED,
                false,
                "already uses the drive letter U: for another network drive",
            ),
            (
                DEVICE_ALREADY_REMEMBERED,
                false,
                "already uses the drive letter U:",
            ),
        ] {
            let (retryable, error) = failure(connect_failure(&u, code, "unused"));
            assert_eq!(retryable, retried, "{code}");
            assert!(
                error.starts_with(r"Couldn't connect \\testserver\share: "),
                "{error}"
            );
            assert!(error.contains(says), "{code}: {error}");
            assert!(!error.contains("unused"), "{error}");
        }
        // The account itself is refused: Windows' sentence says how, and no
        // retry adds a second refused logon.
        for code in ACCOUNT {
            let (retryable, error) = failure(connect_failure(
                &u,
                code,
                "The user account has expired.\r\n",
            ));
            assert!(!retryable, "{code}");
            assert!(
                error.contains(
                    "testserver refused the account Windows used: The user account has expired. Fix"
                ),
                "{error}"
            );
        }
        // A code this doesn't know: Windows' sentence, never the bare code.
        let (retryable, error) = failure(connect_failure(
            &u,
            1231,
            "The network location cannot be reached.\r\n",
        ));
        assert!(retryable);
        assert_eq!(
            error,
            r"Couldn't connect \\testserver\share: The network location cannot be reached. (Windows error 1231)."
        );
    }

    #[test]
    fn an_unreachable_server_is_retried() {
        let (retryable, error) = failure(unreachable(&job(None), "no answer within 2 s"));
        assert!(retryable);
        assert!(
            error.contains("the server isn't reachable (no answer within 2 s)"),
            "{error}"
        );
    }

    #[test]
    fn a_disconnect_is_never_forced_and_nothing_connected_is_fine() {
        use code::*;
        assert_eq!(
            disconnect_failure("U:", NOT_CONNECTED, ""),
            RunOutcome::Success {
                summary: "nothing to disconnect at U:".into()
            }
        );
        for code in [OPEN_FILES, DEVICE_IN_USE] {
            let (retryable, error) = failure(disconnect_failure("U:", code, ""));
            assert!(retryable);
            assert!(
                error.contains("files are open on it") && error.contains("never forces"),
                "{error}"
            );
        }
        let (_, error) = failure(disconnect_failure(
            "U:",
            59,
            "An unexpected network error occurred.",
        ));
        assert!(
            error.ends_with("An unexpected network error occurred. (Windows error 59)."),
            "{error}"
        );
    }

    #[test]
    fn what_a_job_connects_is_its_letter_or_its_path() {
        assert_eq!(name(&job(Some('U'))), "U:");
        assert_eq!(name(&job(None)), PATH);
    }
}
