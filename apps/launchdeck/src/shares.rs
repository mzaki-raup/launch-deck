//! Network share jobs in the agent (docs/specs/shares.md): checks that the
//! server answers, has Windows connect the share with the credential it
//! has saved, and remembers what it connected, for Exit. The decisions are
//! `launchdeck_core::share`'s; Windows is asked through
//! `launchdeck_platform_win`.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use launchdeck_core::jobs::{MountAction, ShareJob};
use launchdeck_core::runs::RunOutcome;
use launchdeck_core::share::{self, Before, Connection, Letter};
use launchdeck_platform_win::child::Cancel;
use launchdeck_platform_win::share as wnet;
use launchdeck_platform_win::veracrypt::{self, LetterInfo};

/// What this run of Launch Deck connected, in order. Only these are
/// disconnected on Exit (question 50).
#[derive(Default)]
pub struct Shares {
    ours: Mutex<Vec<Ours>>,
}

/// A connection a share job made.
struct Ours {
    /// `U:`, or the share itself when it has no letter.
    name: String,
    letter: Option<char>,
    remote: String,
}

impl Ours {
    /// Whether Windows still has this very connection: the same letter to
    /// the same share. Someone may have put another share at the letter.
    fn is_among(&self, connections: &[Connection]) -> bool {
        connections
            .iter()
            .any(|c| c.letter == self.letter && share::same(&c.remote, &self.remote))
    }
}

/// Windows' connections. If Windows can't list them, that is logged and
/// the list is empty.
fn connections() -> Vec<Connection> {
    match wnet::connections() {
        Ok(found) => found
            .into_iter()
            .map(|(letter, remote)| Connection { letter, remote })
            .collect(),
        Err(e) => {
            tracing::warn!(
                target: "mount",
                "Windows couldn't list its network connections: {} (Windows error {})",
                e.text.trim(),
                e.code
            );
            Vec::new()
        }
    }
}

fn letter(job: &ShareJob) -> Letter {
    match job.letter.map(veracrypt::letter) {
        None | Some(LetterInfo::Free) => Letter::Free,
        Some(LetterInfo::VeraCrypt { .. }) => Letter::Other {
            what: "a VeraCrypt volume".into(),
        },
        Some(LetterInfo::Other { what }) => Letter::Other { what },
    }
}

/// Whether `server` answers on SMB's port within `timeout` (§4.3). The
/// timeout is for the connection; looking the name up is Windows' own
/// wait before it, and can take seconds more for a name nobody answers
/// for. `Err`: why not, for the message.
pub fn reachable(server: &str, timeout: Duration) -> Result<(), String> {
    let mut addresses: Vec<_> = (server, share::PORT)
        .to_socket_addrs()
        .map_err(|_| "its name wasn't found on the network".to_string())?
        .collect();
    // IPv4 first: an IPv6 address nothing answers on would use the time up.
    addresses.sort_by_key(|a| a.is_ipv6());
    let started = Instant::now();
    let mut why = "its name wasn't found on the network".to_string();
    for address in addresses {
        let Some(left) = timeout
            .checked_sub(started.elapsed())
            .filter(|l| !l.is_zero())
        else {
            break;
        };
        match TcpStream::connect_timeout(&address, left) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                why = format!("no answer within {} s", timeout.as_secs());
            }
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                why = "it answers, but not for file sharing (port 445)".into();
            }
            Err(_) => why = "this PC has no route to it".into(),
        }
    }
    Err(why)
}

impl Shares {
    /// Runs one attempt of a share job. Blocks: the name lookup and up to
    /// 2 s for a server that is off, and as long as Windows takes to be
    /// refused.
    pub fn run(&self, job_id: &str, job: &ShareJob, cancel: &Cancel) -> RunOutcome {
        match job.action {
            MountAction::Mount => self.connect(job_id, job, cancel),
            MountAction::Dismount => self.disconnect(job_id, job),
        }
    }

    fn connect(&self, job_id: &str, job: &ShareJob, cancel: &Cancel) -> RunOutcome {
        match share::before(job, &letter(job), &connections()) {
            Before::Connect => {}
            Before::AlreadyConnected => return share::already_connected(job),
            Before::Refuse(why) => {
                return RunOutcome::Failure {
                    retryable: false,
                    error: why,
                };
            }
        }
        let Some(server) = share::server(&job.path) else {
            return share::no_server(job);
        };
        if let Err(why) = reachable(server, share::REACH_TIMEOUT) {
            tracing::info!(target: "mount", "job '{job_id}': {server} isn't reachable: {why}");
            return share::unreachable(job, &why);
        }
        // Exit came during the check: nothing new is asked of the server.
        if cancel.is_cancelled() {
            return RunOutcome::Cancelled;
        }
        let name = share::name(job);
        let started = Instant::now();
        let result = wnet::connect(&job.path, job.letter);
        let took = started.elapsed().as_millis();
        match result {
            Ok(()) => {
                tracing::info!(
                    target: "mount",
                    "job '{job_id}': connected {}{} in {took} ms, with the credential Windows has for {server}",
                    job.path,
                    job.letter.map_or_else(String::new, |l| format!(" as {l}:"))
                );
                let mut ours = self.ours.lock().unwrap_or_else(|e| e.into_inner());
                ours.retain(|o| o.name != name);
                ours.push(Ours {
                    name,
                    letter: job.letter,
                    remote: job.path.clone(),
                });
                share::connected(job)
            }
            Err(e) => {
                tracing::info!(
                    target: "mount",
                    "job '{job_id}': Windows refused to connect {} after {took} ms: error {}",
                    job.path,
                    e.code
                );
                share::connect_failure(job, e.code, &e.text)
            }
        }
    }

    fn disconnect(&self, job_id: &str, job: &ShareJob) -> RunOutcome {
        let name = share::name(job);
        let there = connections().iter().any(|c| match job.letter {
            Some(letter) => c.letter == Some(letter),
            None => c.letter.is_none() && share::same(&c.remote, &job.path),
        });
        if !there {
            return share::nothing_to_disconnect(&name);
        }
        match wnet::disconnect(&name) {
            Ok(()) => {
                tracing::info!(target: "mount", "job '{job_id}': disconnected {name}");
                self.ours
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|o| o.name != name);
                share::disconnected(&name)
            }
            Err(e) => {
                tracing::info!(
                    target: "mount",
                    "job '{job_id}': Windows refused to disconnect {name}: error {}",
                    e.code
                );
                share::disconnect_failure(&name, e.code, &e.text)
            }
        }
    }

    /// Exit, with `dismount_on_exit` on (§4.6, question 50): disconnects
    /// what the share jobs connected since Launch Deck started and Windows
    /// still has as they made it, the latest first, never by force.
    pub fn disconnect_ours(&self) {
        let ours = std::mem::take(&mut *self.ours.lock().unwrap_or_else(|e| e.into_inner()));
        if ours.is_empty() {
            return;
        }
        let now = connections();
        // Gone, or the letter holds another share now: not Launch Deck's.
        for name in ours
            .iter()
            .rev()
            .filter(|o| o.is_among(&now))
            .map(|o| &o.name)
        {
            match wnet::disconnect(name) {
                Ok(()) => tracing::info!(target: "mount", "Exit: disconnected {name}"),
                // Someone disconnected it already.
                Err(e) if e.code == share::code::NOT_CONNECTED => {}
                Err(e)
                    if matches!(e.code, share::code::OPEN_FILES | share::code::DEVICE_IN_USE) =>
                {
                    tracing::error!(
                        target: "mount",
                        "Exit: {name} is still connected: files are open on it. Launch Deck never forces a disconnect."
                    );
                }
                Err(e) => tracing::error!(
                    target: "mount",
                    "Exit: {name} is still connected: {} (Windows error {})",
                    e.text.trim(),
                    e.code
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(action: MountAction, path: &str, letter: Option<char>) -> ShareJob {
        ShareJob {
            action,
            path: path.into(),
            letter,
        }
    }

    fn run(shares: &Shares, job: &ShareJob) -> RunOutcome {
        shares.run("s", job, &Cancel::new().expect("an event"))
    }

    fn failure(outcome: RunOutcome) -> (bool, String) {
        match outcome {
            RunOutcome::Failure { retryable, error } => (retryable, error),
            other => panic!("not a failure: {other:?}"),
        }
    }

    #[test]
    fn a_server_that_is_off_fails_within_the_reachability_timeout() {
        // An address reserved for documentation (RFC 5737): nothing
        // answers. Only the check is run, so that even if something did,
        // no logon would follow.
        let started = Instant::now();
        let why = reachable("192.0.2.1", share::REACH_TIMEOUT).expect_err("nothing answers");
        let took = started.elapsed();
        // Windows itself would take 42 s (ADR-025).
        assert!(
            took < share::REACH_TIMEOUT + Duration::from_secs(1),
            "{took:?}"
        );
        assert!(
            why == "no answer within 2 s" || why == "this PC has no route to it",
            "{why}"
        );
    }

    #[test]
    fn a_letter_something_else_holds_is_refused_before_any_server_is_asked() {
        let system = std::env::var("SystemRoot")
            .expect("SystemRoot")
            .chars()
            .next()
            .expect("a letter");
        let shares = Shares::default();
        let started = Instant::now();
        let outcome = run(
            &shares,
            &job(MountAction::Mount, r"\\192.0.2.1\share", Some(system)),
        );
        let took = started.elapsed();
        // The refusal comes before the reachability check, so this outcome
        // already says nothing was sent; it is checked first, so a slow run
        // below says which case it was (BUG-0003).
        let (retryable, error) = failure(outcome);
        assert!(!retryable);
        assert!(
            error.contains(&format!("the drive letter {system}: is in use by ")),
            "{error}"
        );
        assert!(shares.ours.lock().expect("lock").is_empty());
        // No reachability wait: nothing was sent.
        assert!(
            took < Duration::from_secs(1),
            "refused as expected, but the letter and connection checks took {} ms",
            took.as_millis()
        );
    }

    #[test]
    fn a_path_without_a_server_is_refused_before_anything_is_asked() {
        let (retryable, error) = failure(run(
            &Shares::default(),
            &job(MountAction::Mount, r"\\", None),
        ));
        assert!(!retryable);
        assert!(error.contains("names no server"), "{error}");
    }

    #[test]
    fn disconnecting_what_isnt_connected_is_success() {
        let outcome = run(
            &Shares::default(),
            &job(
                MountAction::Dismount,
                r"\\launchdeck-test-no-such-server\none",
                None,
            ),
        );
        assert_eq!(
            outcome,
            RunOutcome::Success {
                summary: r"nothing to disconnect at \\launchdeck-test-no-such-server\none".into()
            }
        );
    }

    #[test]
    fn exit_leaves_a_letter_that_now_holds_another_share() {
        let ours = Ours {
            name: "U:".into(),
            letter: Some('U'),
            remote: r"\\testserver\share".into(),
        };
        let connection = |letter, remote: &str| Connection {
            letter,
            remote: remote.into(),
        };
        assert!(ours.is_among(&[connection(Some('U'), r"\\TESTSERVER\share")]));
        // The user disconnected U: and mapped something else there.
        assert!(!ours.is_among(&[connection(Some('U'), r"\\other\data")]));
        assert!(!ours.is_among(&[connection(None, r"\\testserver\share")]));
        assert!(!ours.is_among(&[]));
        // And with nothing of its own, Exit asks Windows nothing.
        Shares::default().disconnect_ours();
    }
}
