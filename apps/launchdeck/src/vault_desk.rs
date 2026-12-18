//! How a run gets a vault entry (docs/specs/mounts.md §4.3, question 47).
//!
//! The vault stays on the UI thread. A runner files a request here and waits;
//! the UI thread answers it when it next handles an event: with the entry
//! when the vault is unlocked, by unlocking or asking first where that is
//! allowed, or with "locked". What to do is decided by [`answer`], a plain
//! function, so it can be tested without a window.

use std::sync::{Condvar, Mutex, MutexGuard};

use launchdeck_platform_win::tray::UiWaker;
use launchdeck_vault::{Entry, EntryKind};
use secrecy::{SecretSlice, SecretString};

use crate::vault_ui::VaultState;

/// A container entry's fields, for one mount. No `Debug`: it holds the
/// password and the keyfile.
pub struct ContainerSecrets {
    pub password: Option<SecretString>,
    /// Served over the one-time pipe (ADR-024).
    pub keyfile: Option<SecretSlice<u8>>,
    pub keyfile_paths: Vec<String>,
    pub pim: Option<u32>,
    pub hash: Option<String>,
}

impl ContainerSecrets {
    /// `None` when the entry isn't a container.
    pub fn of(entry: &Entry) -> Option<Self> {
        let EntryKind::Container(c) = &entry.kind else {
            return None;
        };
        Some(Self {
            password: c.password.clone(),
            keyfile: c.keyfile.clone(),
            keyfile_paths: c.keyfile_paths.clone(),
            pim: c.pim,
            hash: c.hash.clone(),
        })
    }
}

/// Which kind of entry a run asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Container,
    /// A `generic_secret`, for a script's environment.
    Secret,
}

/// What a run is given. No `Debug`: every part is secret.
pub enum Given {
    Container(ContainerSecrets),
    Secret(SecretString),
}

impl Given {
    /// The entry as `want` asks for it, or that it is of the other kind.
    pub fn of(entry: &Entry, want: Want) -> Result<Self, Refused> {
        match (want, &entry.kind) {
            (Want::Container, _) => ContainerSecrets::of(entry)
                .map(Self::Container)
                .ok_or(Refused::NotAContainer),
            (Want::Secret, EntryKind::GenericSecret { value }) => Ok(Self::Secret(value.clone())),
            (Want::Secret, _) => Err(Refused::NotASecret),
        }
    }
}

/// Why a run didn't get its entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The vault is locked and stays locked: `blocked`.
    Locked,
    NoVault,
    NoEntry,
    NotAContainer,
    NotASecret,
    /// Launch Deck is exiting.
    Closed,
}

/// What the UI thread does about one waiting request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Unlocked: look the entry up.
    Give,
    NoVault,
    Locked,
    /// An unlock is under way, or its window is open.
    Wait,
    /// Start an unlock for it: on this PC without asking, or the window.
    Unlock,
}

/// What the UI thread knows when it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Situation {
    pub state: VaultState,
    /// An unlock is running, its window is open, or the agent hasn't yet
    /// decided what to do about the vault at start.
    pub in_progress: bool,
    /// The user closed the unlock window since the vault was last unlocked.
    pub declined: bool,
    /// Windows is locked: nothing is asked or unlocked behind the lock
    /// screen.
    pub session_locked: bool,
}

/// `waited`: this request has already waited for one unlock.
pub fn answer(now: Situation, waited: bool) -> Answer {
    match now.state {
        VaultState::Unlocked => Answer::Give,
        VaultState::Missing => Answer::NoVault,
        // The user may be typing the password right now.
        VaultState::Locked { .. } if now.in_progress => Answer::Wait,
        // Locked from the tray stays locked until the user unlocks it (Q20).
        VaultState::Locked { by_user: true } => Answer::Locked,
        VaultState::Locked { by_user: false } => {
            if waited || now.declined || now.session_locked {
                Answer::Locked
            } else {
                Answer::Unlock
            }
        }
    }
}

/// A request the UI thread hasn't answered yet.
pub struct Waiting {
    pub ticket: u64,
    pub entry: String,
    pub want: Want,
    pub waited: bool,
}

struct Request {
    ticket: u64,
    entry: String,
    want: Want,
    waited: bool,
    reply: Option<Result<Given, Refused>>,
}

#[derive(Default)]
struct Inner {
    requests: Vec<Request>,
    next_ticket: u64,
    waker: Option<UiWaker>,
    closed: bool,
}

/// Where runs wait for vault entries. One per agent.
#[derive(Default)]
pub struct VaultDesk {
    inner: Mutex<Inner>,
    answered: Condvar,
}

impl VaultDesk {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// From a runner: the container entry `entry`. Waits for the UI thread,
    /// and through an unlock if one is under way or allowed.
    pub fn container(&self, entry: &str) -> Result<ContainerSecrets, Refused> {
        match self.ask(entry, Want::Container)? {
            Given::Container(secrets) => Ok(secrets),
            Given::Secret(_) => Err(Refused::NotAContainer),
        }
    }

    /// From a runner: the value of the `generic_secret` entry `entry`, for
    /// a script's environment. Waits like [`VaultDesk::container`].
    pub fn secret(&self, entry: &str) -> Result<SecretString, Refused> {
        match self.ask(entry, Want::Secret)? {
            Given::Secret(value) => Ok(value),
            Given::Container(_) => Err(Refused::NotASecret),
        }
    }

    fn ask(&self, entry: &str, want: Want) -> Result<Given, Refused> {
        let mut inner = self.lock();
        if inner.closed {
            return Err(Refused::Closed);
        }
        inner.next_ticket += 1;
        let ticket = inner.next_ticket;
        inner.requests.push(Request {
            ticket,
            entry: entry.to_string(),
            want,
            waited: false,
            reply: None,
        });
        if let Some(waker) = inner.waker {
            // Before the tray exists nothing is woken; its first event
            // finds the request.
            waker.wake();
        }
        loop {
            let at = inner.requests.iter().position(|r| r.ticket == ticket);
            match at {
                Some(at) if inner.requests[at].reply.is_some() => {
                    let request = inner.requests.swap_remove(at);
                    return request.reply.unwrap_or(Err(Refused::Closed));
                }
                Some(_) if !inner.closed => {
                    inner = self.answered.wait(inner).unwrap_or_else(|e| e.into_inner());
                }
                // Closed, or gone with a close.
                _ => {
                    inner.requests.retain(|r| r.ticket != ticket);
                    return Err(Refused::Closed);
                }
            }
        }
    }

    /// The UI thread's side from here on.
    pub fn set_waker(&self, waker: UiWaker) {
        self.lock().waker = Some(waker);
    }

    /// The requests nobody has answered.
    pub fn waiting(&self) -> Vec<Waiting> {
        self.lock()
            .requests
            .iter()
            .filter(|r| r.reply.is_none())
            .map(|r| Waiting {
                ticket: r.ticket,
                entry: r.entry.clone(),
                want: r.want,
                waited: r.waited,
            })
            .collect()
    }

    pub fn reply(&self, ticket: u64, reply: Result<Given, Refused>) {
        let mut inner = self.lock();
        if let Some(request) = inner.requests.iter_mut().find(|r| r.ticket == ticket) {
            request.reply = Some(reply);
        }
        drop(inner);
        self.answered.notify_all();
    }

    /// The request is left waiting for the unlock under way.
    pub fn keep_waiting(&self, ticket: u64) {
        if let Some(request) = self.lock().requests.iter_mut().find(|r| r.ticket == ticket) {
            request.waited = true;
        }
    }

    /// Exit: every waiting run is let go, and no new one waits.
    pub fn close(&self) {
        self.lock().closed = true;
        self.answered.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use secrecy::ExposeSecret;

    use super::*;

    const LOCKED: VaultState = VaultState::Locked { by_user: false };

    fn now(state: VaultState) -> Situation {
        Situation {
            state,
            in_progress: false,
            declined: false,
            session_locked: false,
        }
    }

    #[test]
    fn an_unlocked_vault_gives_and_a_missing_one_says_so() {
        assert_eq!(answer(now(VaultState::Unlocked), false), Answer::Give);
        assert_eq!(answer(now(VaultState::Missing), false), Answer::NoVault);
    }

    #[test]
    fn a_vault_locked_from_the_tray_is_never_asked_for() {
        let by_user = VaultState::Locked { by_user: true };
        assert_eq!(answer(now(by_user), false), Answer::Locked);
        // Unless the user is unlocking it right now.
        let unlocking = Situation {
            in_progress: true,
            ..now(by_user)
        };
        assert_eq!(answer(unlocking, false), Answer::Wait);
    }

    #[test]
    fn a_run_waits_through_an_unlock_and_asks_for_one_once() {
        let unlocking = Situation {
            in_progress: true,
            ..now(LOCKED)
        };
        assert_eq!(answer(unlocking, false), Answer::Wait);
        assert_eq!(answer(unlocking, true), Answer::Wait);
        assert_eq!(answer(now(LOCKED), false), Answer::Unlock);
        // It waited and the vault is still locked: no second window.
        assert_eq!(answer(now(LOCKED), true), Answer::Locked);
    }

    #[test]
    fn nothing_is_asked_after_a_closed_window_or_behind_the_lock_screen() {
        let declined = Situation {
            declined: true,
            ..now(LOCKED)
        };
        assert_eq!(answer(declined, false), Answer::Locked);
        let away = Situation {
            session_locked: true,
            ..now(LOCKED)
        };
        assert_eq!(answer(away, false), Answer::Locked);
    }

    fn secrets() -> ContainerSecrets {
        ContainerSecrets {
            password: Some(SecretString::from("test-password-desk")),
            keyfile: None,
            keyfile_paths: Vec::new(),
            pim: Some(7),
            hash: None,
        }
    }

    /// Waits until `count` requests are waiting, as the UI thread would
    /// find them.
    fn waiting(desk: &VaultDesk, count: usize) -> Vec<Waiting> {
        for _ in 0..500 {
            let waiting = desk.waiting();
            if waiting.len() == count {
                return waiting;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{count} requests never arrived");
    }

    #[test]
    fn a_run_waits_for_its_own_answer() {
        let desk = Arc::new(VaultDesk::default());
        let ask = |entry: &'static str| {
            let desk = Arc::clone(&desk);
            std::thread::spawn(move || desk.container(entry))
        };
        let (first, second) = (ask("work"), ask("home"));
        let requests = waiting(&desk, 2);
        let ticket = |entry: &str| {
            requests
                .iter()
                .find(|r| r.entry == entry)
                .expect("the request")
                .ticket
        };
        // Left waiting once, the request is still there and says so.
        desk.keep_waiting(ticket("work"));
        assert!(!first.is_finished());
        let again = desk.waiting();
        assert!(again.iter().any(|r| r.entry == "work" && r.waited));
        assert!(again.iter().any(|r| r.entry == "home" && !r.waited));

        desk.reply(ticket("home"), Err(Refused::NoEntry));
        assert!(matches!(
            second.join().expect("joins"),
            Err(Refused::NoEntry)
        ));
        assert!(!first.is_finished());
        desk.reply(ticket("work"), Ok(Given::Container(secrets())));
        let Ok(got) = first.join().expect("joins") else {
            panic!("the entry wasn't given");
        };
        assert_eq!(got.pim, Some(7));
        assert!(got.password.is_some());
        assert!(desk.waiting().is_empty());
    }

    #[test]
    fn exit_lets_every_waiting_run_go_and_no_new_one_waits() {
        let desk = Arc::new(VaultDesk::default());
        let waiter = {
            let desk = Arc::clone(&desk);
            std::thread::spawn(move || desk.container("work"))
        };
        waiting(&desk, 1);
        desk.close();
        assert!(matches!(
            waiter.join().expect("joins"),
            Err(Refused::Closed)
        ));
        assert!(matches!(desk.container("work"), Err(Refused::Closed)));
        assert!(desk.waiting().is_empty());
    }

    #[test]
    fn a_script_gets_a_generic_secret_and_not_a_container() {
        let desk = Arc::new(VaultDesk::default());
        let asker = {
            let desk = Arc::clone(&desk);
            std::thread::spawn(move || desk.secret("api-token"))
        };
        let waiting = loop {
            if let Some(waiting) = desk.waiting().pop() {
                break waiting;
            }
            std::thread::yield_now();
        };
        assert_eq!(
            (waiting.entry.as_str(), waiting.want),
            ("api-token", Want::Secret)
        );
        desk.reply(
            waiting.ticket,
            Ok(Given::Secret(SecretString::from("test-password-token"))),
        );
        let Ok(value) = asker.join().expect("joins") else {
            panic!("the value wasn't given");
        };
        assert_eq!(value.expose_secret(), "test-password-token");
    }
}
