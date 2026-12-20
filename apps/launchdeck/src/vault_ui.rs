//! The agent's vault (DESIGN §6.2, FEAT-0020): unlocking at start, the unlock
//! and create windows, Lock Vault, auto-lock, and the add window
//! (`--vault-add`, FEAT-0033).
//!
//! Everything here runs on the UI thread except the work that takes time or
//! touches files (the KDF, DPAPI, saving), which runs on a named worker
//! thread and comes back over a channel and a [`UiWaker`]. When to show a
//! window and when to unlock again are decided by the plain functions at the
//! top, so they can be tested without a window.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender};
use launchdeck_core::config::{UnlockMode, VaultSettings};
use launchdeck_platform_win::dpapi::{self, ThisPc};
use launchdeck_platform_win::tray::{Ui, UiWaker, VaultMenu};
use launchdeck_platform_win::vault_window::{self, VaultWindow, VaultWindowEvent, VaultWindowKind};
use launchdeck_vault::{Backoff, Credential, KdfParams, RecoveryKey, Vault, VaultError};
use secrecy::{ExposeSecret, SecretString};

use crate::vault_add::{self, Problem};
use crate::vault_desk::{self, Answer, Given, Refused, Situation, VaultDesk};

/// What the agent does about the vault when it starts (Q22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtStart {
    Nothing,
    /// Unlock with this PC's saved key, without asking.
    OnThisPc,
    AskToUnlock,
    AskToCreate,
}

pub fn at_start(exists: bool, mode: UnlockMode, saved_on_this_pc: bool, needed: bool) -> AtStart {
    match (exists, mode) {
        (false, _) if needed => AtStart::AskToCreate,
        (false, _) => AtStart::Nothing,
        (true, UnlockMode::ThisPc) if saved_on_this_pc => AtStart::OnThisPc,
        (true, UnlockMode::AskAtLogon) => AtStart::AskToUnlock,
        (true, _) if needed => AtStart::AskToUnlock,
        (true, _) => AtStart::Nothing,
    }
}

/// Why the vault locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockReason {
    Tray,
    Idle,
    WindowsLock,
    Sleep,
}

impl LockReason {
    fn text(self) -> &'static str {
        match self {
            LockReason::Tray => "Lock Vault chosen",
            LockReason::Idle => "no input for the auto-lock time",
            LockReason::WindowsLock => "Windows locked",
            LockReason::Sleep => "the PC is going to sleep",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultState {
    Missing,
    /// `by_user`: locked from the tray, so it stays locked until the user
    /// unlocks it (Q20).
    Locked {
        by_user: bool,
    },
    Unlocked,
}

/// Whether a resume or sign-in unlocks the vault again without asking (Q20):
/// only a lock the agent made, only in `this_pc` mode, only with a saved key.
pub fn unlocks_again(state: VaultState, mode: UnlockMode, saved_on_this_pc: bool) -> bool {
    state == (VaultState::Locked { by_user: false })
        && mode == UnlockMode::ThisPc
        && saved_on_this_pc
}

/// A new master password: typed, and typed the same twice.
pub fn check_new_password(password: &str, confirm: &str) -> Result<(), &'static str> {
    if password.is_empty() {
        Err("Type a master password.")
    } else if password != confirm {
        Err("The two passwords don't match. Type them again.")
    } else {
        Ok(())
    }
}

/// What a worker sends back. No `Debug`: it holds the vault.
enum Done {
    Unlocked {
        vault: Vault,
        on_this_pc: bool,
    },
    Created {
        vault: Vault,
        recovery: Option<RecoveryKey>,
    },
    Failed {
        on_this_pc: bool,
        error: VaultError,
    },
    /// An entry was added and saved; the vault comes back with it.
    Added {
        vault: Vault,
        id: String,
    },
    /// An entry wasn't added; the vault comes back unchanged.
    NotAdded {
        vault: Vault,
        problem: Problem,
    },
    /// The worker panicked; nothing was unlocked.
    Stopped,
}

/// "Remember on This PC", as the worker should apply it.
#[derive(Clone)]
enum Remember {
    /// The box wasn't offered (an `ask_*` mode): leave any saved key alone.
    NotOffered,
    Yes(ThisPc, PathBuf),
    No(ThisPc, PathBuf),
}

const WORKER_FAILED: &str =
    "Something went wrong opening the vault. Try again; the error log has the details.";

pub struct VaultUi {
    path: PathBuf,
    /// This PC and its saved-key file; `None` if Windows couldn't say who
    /// and where we are, so nothing is remembered.
    this_pc: Option<(ThisPc, PathBuf)>,
    settings: VaultSettings,
    needed: bool,
    state: VaultState,
    vault: Option<Vault>,
    backoff: Backoff,
    window: Option<VaultWindow>,
    working: bool,
    session_locked: bool,
    /// Moves on every lock request. A worker's result carries the value it
    /// started with, so an unlock that finishes after a lock is dropped
    /// instead of unlocking behind the lock (Windows lock, sleep).
    lock_gen: u64,
    done_tx: Sender<(u64, Done)>,
    done_rx: Receiver<(u64, Done)>,
    /// Where runs wait for an entry (docs/specs/mounts.md §4.3).
    desk: Arc<VaultDesk>,
    /// [`VaultUi::ready`] has run: what to do at start is decided.
    started: bool,
    /// The unlock window was closed since the vault was last unlocked, so
    /// no run opens it again.
    declined: bool,
    /// The add window (`--vault-add`), while open.
    add_window: Option<VaultWindow>,
    /// `--vault-add` came while the vault was locked: open the add window
    /// once it unlocks (owner, 2026-12-20).
    add_after_unlock: bool,
}

impl VaultUi {
    pub fn new(vault_dir: &Path, settings: VaultSettings, needed: bool) -> Self {
        let this_pc = match ThisPc::detect() {
            Ok(pc) => {
                let file = vault_dir.join(pc.file_name());
                Some((pc, file))
            }
            Err(e) => {
                tracing::warn!(target: "vault", "unlock on this PC is off: {e}");
                None
            }
        };
        let path = vault_dir.join(launchdeck_vault::FILE_NAME);
        let (done_tx, done_rx) = crossbeam_channel::bounded(4);
        Self {
            state: if path.exists() {
                VaultState::Locked { by_user: false }
            } else {
                VaultState::Missing
            },
            path,
            this_pc,
            settings,
            needed,
            vault: None,
            backoff: Backoff::default(),
            window: None,
            working: false,
            session_locked: false,
            lock_gen: 0,
            done_tx,
            done_rx,
            desk: Arc::new(VaultDesk::default()),
            started: false,
            declined: false,
            add_window: None,
            add_after_unlock: false,
        }
    }

    pub fn desk(&self) -> Arc<VaultDesk> {
        Arc::clone(&self.desk)
    }

    /// Answers the runs that wait for a vault entry, after every event:
    /// gives the entry, starts an unlock for it, or says the vault is locked
    /// (question 47).
    pub fn serve_desk(&mut self, ui: &Ui) {
        for request in self.desk.waiting() {
            let now = Situation {
                state: self.state,
                in_progress: !self.started || self.working || self.window.is_some(),
                declined: self.declined,
                session_locked: self.session_locked,
            };
            let reply = match vault_desk::answer(now, request.waited) {
                Answer::Give => match self.vault.as_ref() {
                    // The worker has it while it saves an added entry.
                    None => {
                        self.desk.keep_waiting(request.ticket);
                        continue;
                    }
                    Some(v) => v
                        .entry(&request.entry)
                        .ok_or(Refused::NoEntry)
                        .and_then(|e| Given::of(e, request.want)),
                },
                Answer::NoVault => Err(Refused::NoVault),
                Answer::Locked => Err(Refused::Locked),
                Answer::Wait => {
                    self.desk.keep_waiting(request.ticket);
                    continue;
                }
                Answer::Unlock => {
                    tracing::info!(
                        target: "vault",
                        "a job needs the vault entry '{}' and the vault is locked",
                        request.entry
                    );
                    if self.settings.unlock == UnlockMode::ThisPc && self.saved_on_this_pc() {
                        self.unlock_on_this_pc(ui);
                    } else {
                        self.open_window(ui);
                    }
                    if self.working || self.window.is_some() {
                        self.desk.keep_waiting(request.ticket);
                        continue;
                    }
                    Err(Refused::Locked)
                }
            };
            self.desk.reply(request.ticket, reply);
        }
    }

    fn saved_on_this_pc(&self) -> bool {
        self.this_pc.as_ref().is_some_and(|(_, f)| f.exists())
    }

    fn set_state(&mut self, state: VaultState, ui: &Ui) {
        self.state = state;
        ui.set_vault_menu(match state {
            VaultState::Missing => VaultMenu::Missing,
            VaultState::Locked { .. } => VaultMenu::Locked,
            VaultState::Unlocked => VaultMenu::Unlocked,
        });
        if state == VaultState::Unlocked && !self.settings.auto_lock_idle.is_zero() {
            ui.arm_idle(self.settings.auto_lock_idle);
        } else {
            ui.disarm_idle();
        }
    }

    /// The tray's window exists: decide what to do about the vault (Q22).
    pub fn ready(&mut self, ui: &Ui) {
        self.started = true;
        self.desk.set_waker(ui.waker());
        self.set_state(self.state, ui);
        let action = at_start(
            self.state != VaultState::Missing,
            self.settings.unlock,
            self.saved_on_this_pc(),
            self.needed,
        );
        tracing::info!(target: "vault", "at start: {action:?}");
        match action {
            AtStart::Nothing => {}
            AtStart::OnThisPc => self.unlock_on_this_pc(ui),
            AtStart::AskToUnlock | AtStart::AskToCreate => self.open_window(ui),
        }
    }

    /// "Unlock Vault…" or "Create Vault…" from the tray, or a start that
    /// needs the vault.
    pub fn open_window(&mut self, ui: &Ui) {
        if self.window.is_some() || self.state == VaultState::Unlocked {
            return;
        }
        let remember =
            (self.settings.unlock == UnlockMode::ThisPc && self.this_pc.is_some()).then_some(true);
        let kind = if self.state == VaultState::Missing {
            VaultWindowKind::Create { remember }
        } else {
            VaultWindowKind::Unlock { remember }
        };
        match vault_window::open(ui, kind) {
            Ok(w) => self.window = Some(w),
            Err(e) => tracing::error!(target: "vault", "the vault window couldn't open: {e}"),
        }
    }

    pub fn lock(&mut self, ui: &Ui, reason: LockReason) {
        self.add_after_unlock = false;
        if let Some(w) = self.add_window.take() {
            // Its fields go with it: nothing typed is left behind the lock.
            vault_window::close(w);
            tracing::info!(target: "vault", "the add-entry window closed because the vault locked");
        }
        if self.drop_key(reason) {
            self.set_state(self.state, ui);
            tracing::info!("vault locked: {}", reason.text());
        }
    }

    /// `--vault-add` handed over: the add window, after an unlock when the
    /// vault is locked or missing (FEAT-0033).
    pub fn add_entry(&mut self, ui: &Ui) {
        if let Some(w) = self.add_window {
            vault_window::bring_forward(w);
            return;
        }
        if self.state == VaultState::Unlocked && !self.working {
            self.open_add_window(ui);
            return;
        }
        self.add_after_unlock = true;
        if let Some(w) = self.window {
            vault_window::bring_forward(w);
        } else if self.working {
            // An unlock or a save is running; the add window follows it.
        } else if self.state == (VaultState::Locked { by_user: false })
            && self.settings.unlock == UnlockMode::ThisPc
            && self.saved_on_this_pc()
            && !self.session_locked
        {
            self.unlock_on_this_pc(ui);
        } else {
            self.open_window(ui);
        }
    }

    fn open_add_window(&mut self, ui: &Ui) {
        self.add_after_unlock = false;
        match vault_window::open_add_entry(ui) {
            Ok(w) => self.add_window = Some(w),
            Err(e) => {
                tracing::error!(target: "vault", "the add-entry window couldn't open: {e}");
            }
        }
    }

    /// Save in the add window: checked here, then read, added and saved on
    /// the worker, which has the vault meanwhile.
    fn save_entry(&mut self, entry: vault_window::NewEntry, ui: &Ui) {
        let Some(window) = self.add_window else {
            return;
        };
        if self.working {
            vault_window::set_status(
                window,
                "Still busy with the vault. Save again in a moment.",
                false,
            );
            return;
        }
        let prepared = match vault_add::prepare(entry) {
            Ok(p) => p,
            Err(problem) => {
                self.not_added(window, &problem);
                return;
            }
        };
        let Some(mut vault) = self.vault.take() else {
            vault_window::set_status(
                window,
                "The vault is locked. Unlock it from the tray, then save again.",
                false,
            );
            return;
        };
        vault_window::set_status(window, "Saving…", true);
        let path = self.path.clone();
        let id = prepared.id().to_string();
        let started = self.spawn(ui.waker(), move || {
            match vault_add::add_entry(&mut vault, prepared, &path) {
                Ok(()) => Done::Added { vault, id },
                Err(problem) => Done::NotAdded { vault, problem },
            }
        });
        if !started {
            // The vault went with the work that never started: it's locked
            // now. The window stays, saying so.
            self.set_state(VaultState::Locked { by_user: false }, ui);
            vault_window::set_status(
                window,
                "Something went wrong saving the entry, and the vault locked. Unlock it from the tray, then save again.",
                false,
            );
        }
    }

    /// A `--vault-add` that came while a save ran, after its window closed.
    fn add_requested_meanwhile(&mut self, ui: &Ui) {
        if self.add_after_unlock && self.add_window.is_none() {
            self.open_add_window(ui);
        }
    }

    fn not_added(&self, window: VaultWindow, problem: &Problem) {
        tracing::info!(target: "vault", "a vault entry wasn't added: {}", problem.text);
        if problem.clear_passwords {
            vault_window::clear_passwords(window);
        }
        vault_window::set_status(window, &problem.text, false);
    }

    /// The lock itself: dropping the vault zeroizes its key and every
    /// decrypted entry. Returns whether it was unlocked. Even when it wasn't,
    /// an unlock still running is cancelled.
    fn drop_key(&mut self, reason: LockReason) -> bool {
        self.lock_gen += 1;
        if self.state != VaultState::Unlocked {
            return false;
        }
        self.vault = None;
        self.state = VaultState::Locked {
            by_user: reason == LockReason::Tray,
        };
        true
    }

    pub fn session_locked(&mut self, ui: &Ui) {
        self.session_locked = true;
        if self.settings.lock_on_windows_lock {
            self.lock(ui, LockReason::WindowsLock);
        }
    }

    pub fn suspending(&mut self, ui: &Ui) {
        if self.settings.lock_on_sleep {
            self.lock(ui, LockReason::Sleep);
        }
    }

    /// A sign-in, or a resume while signed in: unlock again if the agent
    /// locked it by itself (Q20).
    pub fn session_unlocked(&mut self, ui: &Ui) {
        self.session_locked = false;
        self.resumed(ui);
    }

    pub fn resumed(&mut self, ui: &Ui) {
        if !self.session_locked
            && unlocks_again(self.state, self.settings.unlock, self.saved_on_this_pc())
        {
            self.unlock_on_this_pc(ui);
        }
    }

    fn unlock_on_this_pc(&mut self, ui: &Ui) {
        let Some((pc, file)) = self.this_pc.clone() else {
            return;
        };
        let path = self.path.clone();
        self.spawn(ui.waker(), move || {
            let result = std::fs::read(&file)
                .map_err(|e| VaultError::Read {
                    path: file.display().to_string(),
                    source: e,
                })
                .and_then(|wrapped| {
                    dpapi::unwrap(&wrapped, &pc).map_err(|_| VaultError::KeyDoesNotOpen)
                })
                .and_then(|key| Vault::open(&path, &Credential::VaultKey(&key)));
            match result {
                Ok(vault) => Done::Unlocked {
                    vault,
                    on_this_pc: true,
                },
                Err(error) => Done::Failed {
                    on_this_pc: true,
                    error,
                },
            }
        });
    }

    /// Runs `work` on a short-lived named thread (ADR-031). Returns whether it
    /// started.
    fn spawn(&mut self, waker: UiWaker, work: impl FnOnce() -> Done + Send + 'static) -> bool {
        if self.working {
            return false;
        }
        self.working = true;
        let tx = self.done_tx.clone();
        let generation = self.lock_gen;
        let spawned = std::thread::Builder::new()
            .name("vault-worker".into())
            .spawn(move || {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or(Done::Stopped);
                let _ = tx.send((generation, done));
                waker.wake();
            });
        if let Err(e) = spawned {
            self.working = false;
            tracing::error!(target: "vault", "couldn't start the vault worker: {e}");
            return false;
        }
        true
    }

    /// What the user did in a vault window.
    pub fn window_event(&mut self, event: VaultWindowEvent, ui: &Ui) {
        match event {
            VaultWindowEvent::Cancelled => {
                self.window = None;
                self.add_after_unlock = false;
                // Closed without unlocking: runs aren't to open it again.
                self.declined = matches!(self.state, VaultState::Locked { .. });
            }
            VaultWindowEvent::AddEntry(entry) => self.save_entry(entry, ui),
            VaultWindowEvent::AddCancelled => {
                self.add_window = None;
                tracing::info!(target: "vault", "the add-entry window was closed without saving");
            }
            VaultWindowEvent::RecoveryKeyDone => {
                tracing::info!(target: "vault", "the recovery key was shown and confirmed written down");
            }
            VaultWindowEvent::Submitted {
                password,
                confirm,
                remember,
                recovery_key,
            } => {
                let Some(window) = self.window else { return };
                if self.working {
                    vault_window::set_status(
                        window,
                        "Still busy with the vault. Type the password again in a moment.",
                        false,
                    );
                    return;
                }
                let remember = match (&self.this_pc, self.settings.unlock) {
                    (Some((pc, file)), UnlockMode::ThisPc) if remember => {
                        Remember::Yes(pc.clone(), file.clone())
                    }
                    (Some((pc, file)), UnlockMode::ThisPc) => {
                        Remember::No(pc.clone(), file.clone())
                    }
                    _ => Remember::NotOffered,
                };
                match confirm {
                    Some(confirm) => {
                        self.create(window, password, &confirm, recovery_key, remember, ui)
                    }
                    None => self.unlock_with_password(window, password, remember, ui),
                }
            }
        }
    }

    fn unlock_with_password(
        &mut self,
        window: VaultWindow,
        password: SecretString,
        remember: Remember,
        ui: &Ui,
    ) {
        if let Err(wait) = self.backoff.check(Instant::now()) {
            vault_window::start_wait(
                window,
                "Too many wrong passwords.",
                wait.as_secs().max(1) as u32,
            );
            return;
        }
        vault_window::set_status(window, "Unlocking…", true);
        let path = self.path.clone();
        let started = self.spawn(ui.waker(), move || {
            let opened = Vault::open(&path, &Credential::Password(&password));
            drop(password);
            match opened {
                Ok(mut vault) => {
                    apply_remember(&mut vault, &remember, &path);
                    Done::Unlocked {
                        vault,
                        on_this_pc: false,
                    }
                }
                Err(error) => Done::Failed {
                    on_this_pc: false,
                    error,
                },
            }
        });
        if !started {
            vault_window::set_status(window, WORKER_FAILED, false);
        }
    }

    fn create(
        &mut self,
        window: VaultWindow,
        password: SecretString,
        confirm: &SecretString,
        recovery_key: bool,
        remember: Remember,
        ui: &Ui,
    ) {
        if let Err(problem) = check_new_password(password.expose_secret(), confirm.expose_secret())
        {
            vault_window::set_status(window, problem, false);
            return;
        }
        vault_window::set_status(window, "Creating the vault…", true);
        let path = self.path.clone();
        let started = self.spawn(ui.waker(), move || {
            match create_vault(&path, &password, recovery_key, &remember) {
                Ok((vault, recovery)) => Done::Created { vault, recovery },
                Err(error) => Done::Failed {
                    on_this_pc: false,
                    error,
                },
            }
        });
        if !started {
            vault_window::set_status(window, WORKER_FAILED, false);
        }
    }

    /// A worker finished.
    pub fn collect(&mut self, ui: &Ui) {
        while let Ok((generation, done)) = self.done_rx.try_recv() {
            self.working = false;
            let done = if generation == self.lock_gen {
                done
            } else {
                match self.locked_meanwhile(done, ui) {
                    Some(done) => done,
                    None => continue,
                }
            };
            match done {
                Done::Unlocked { vault, on_this_pc } => {
                    tracing::info!(
                        "vault unlocked {}, {} entries",
                        if on_this_pc {
                            "on this PC without asking"
                        } else {
                            "with the master password"
                        },
                        vault.entries().len()
                    );
                    self.unlocked(vault, ui);
                }
                Done::Created { vault, recovery } => {
                    tracing::info!(
                        "vault created{}",
                        if recovery.is_some() {
                            " with a recovery key"
                        } else {
                            ""
                        }
                    );
                    self.unlocked(vault, ui);
                    if let Some(key) = recovery
                        && let Err(e) = vault_window::show_recovery_key(ui, key.shown())
                    {
                        tracing::error!(target: "vault", "the recovery key window couldn't open: {e}");
                    }
                }
                Done::Failed {
                    on_this_pc: true,
                    error,
                } => {
                    tracing::warn!(target: "vault", "this PC's saved key didn't unlock the vault: {error}");
                    if self.needed
                        || self.add_after_unlock
                        || self.settings.unlock == UnlockMode::AskAtLogon
                    {
                        self.open_window(ui);
                    }
                }
                Done::Failed {
                    on_this_pc: false,
                    error,
                } => self.failed(&error),
                Done::Added { vault, id } => {
                    self.vault = Some(vault);
                    tracing::info!("vault entry added: {id}");
                    if let Some(w) = self.add_window.take() {
                        vault_window::close(w);
                    }
                    self.add_requested_meanwhile(ui);
                }
                Done::NotAdded { vault, problem } => {
                    self.vault = Some(vault);
                    if let Some(w) = self.add_window {
                        self.not_added(w, &problem);
                    }
                    self.add_requested_meanwhile(ui);
                }
                Done::Stopped => {
                    tracing::error!(target: "vault", "the vault worker stopped unexpectedly");
                    if let Some(w) = self.window {
                        vault_window::set_status(w, WORKER_FAILED, false);
                    }
                    // A worker that stopped while saving an entry had the
                    // vault: it's gone, so the vault is locked now.
                    if self.state == VaultState::Unlocked && self.vault.is_none() {
                        self.set_state(VaultState::Locked { by_user: false }, ui);
                        if let Some(w) = self.add_window.take() {
                            vault_window::close(w);
                        }
                    }
                }
            }
        }
    }

    /// A result that arrived after a lock: an unlock is dropped (which
    /// zeroizes it) and the vault stays locked. A new vault was already saved,
    /// so it now exists, locked, and its recovery key is still shown once.
    fn locked_meanwhile(&mut self, done: Done, ui: &Ui) -> Option<Done> {
        match done {
            Done::Unlocked { vault, .. } => {
                drop(vault);
                tracing::info!(target: "vault", "an unlock finished after a lock and was dropped");
                if let Some(w) = self.window {
                    vault_window::set_status(
                        w,
                        "The vault locked meanwhile. Unlock it again.",
                        false,
                    );
                }
                None
            }
            Done::Created { vault, recovery } => {
                drop(vault);
                tracing::info!(target: "vault", "the vault was created, then locked straight away");
                if let Some(w) = self.window.take() {
                    vault_window::close(w);
                }
                self.set_state(VaultState::Locked { by_user: false }, ui);
                if let Some(key) = recovery
                    && let Err(e) = vault_window::show_recovery_key(ui, key.shown())
                {
                    tracing::error!(target: "vault", "the recovery key window couldn't open: {e}");
                }
                None
            }
            Done::Added { vault, id } => {
                drop(vault);
                tracing::info!("vault entry added: {id}; the vault locked meanwhile");
                None
            }
            Done::NotAdded { vault, problem } => {
                drop(vault);
                tracing::info!(target: "vault", "a vault entry wasn't added ({}); the vault locked meanwhile", problem.text);
                None
            }
            other => Some(other),
        }
    }

    fn unlocked(&mut self, vault: Vault, ui: &Ui) {
        self.backoff.succeeded();
        self.declined = false;
        self.vault = Some(vault);
        self.set_state(VaultState::Unlocked, ui);
        if let Some(w) = self.window.take() {
            vault_window::close(w);
        }
        if self.add_after_unlock {
            self.open_add_window(ui);
        }
    }

    fn failed(&mut self, error: &VaultError) {
        // Counted even if the window was closed meanwhile (Q16).
        let now = Instant::now();
        if matches!(error, VaultError::WrongPassword) {
            self.backoff.failed(now);
            tracing::warn!(target: "vault", "a wrong master password was typed");
        }
        let Some(window) = self.window else { return };
        if matches!(error, VaultError::WrongPassword) {
            match self.backoff.check(now) {
                Err(wait) => vault_window::start_wait(
                    window,
                    "Wrong password.",
                    wait.as_secs().max(1) as u32,
                ),
                Ok(()) => vault_window::set_status(window, "Wrong password. Try again.", false),
            }
        } else {
            tracing::error!(target: "vault", "the vault couldn't be opened or saved: {error}");
            vault_window::set_status(window, &error.to_string(), false);
        }
    }
}

/// Saves or forgets this PC's key after a password unlock. A failure here
/// leaves the vault unlocked and is logged.
fn apply_remember(vault: &mut Vault, remember: &Remember, path: &Path) {
    let changed = match remember {
        Remember::NotOffered => false,
        Remember::Yes(pc, file) => match write_saved_key(vault, pc, file) {
            Ok(()) => {
                vault.remember_pc(&pc.computer_name);
                true
            }
            Err(e) => {
                tracing::error!(target: "vault", "couldn't remember the vault on this PC: {e}");
                false
            }
        },
        Remember::No(pc, file) => {
            if file.exists()
                && let Err(e) = std::fs::remove_file(file)
            {
                tracing::error!(target: "vault", "couldn't forget this PC's saved key: {e}");
            }
            vault.forget_pc(&pc.computer_name)
        }
    };
    if changed && let Err(e) = vault.save(path) {
        tracing::error!(target: "vault", "couldn't save the list of remembered PCs: {e}");
    }
}

/// Writes this PC's saved key: a temporary file, flushed, then renamed.
fn write_saved_key(vault: &Vault, pc: &ThisPc, file: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    let wrapped = dpapi::wrap(vault.vault_key(), pc).map_err(std::io::Error::other)?;
    let tmp = file.with_extension("bin.tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(&wrapped)?;
        f.sync_all()
    });
    let result = written.and_then(|()| std::fs::rename(&tmp, file));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn create_vault(
    path: &Path,
    password: &SecretString,
    recovery_key: bool,
    remember: &Remember,
) -> Result<(Vault, Option<RecoveryKey>), VaultError> {
    let write_error = |source| VaultError::Write {
        path: path.display().to_string(),
        source,
    };
    // Never over an existing vault.
    if path.exists() {
        return Err(write_error(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "a vault is already there",
        )));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(write_error)?;
    }
    let mut vault = Vault::create(password, KdfParams::DEFAULT)?;
    let recovery = if recovery_key {
        Some(vault.set_recovery_key()?)
    } else {
        None
    };
    vault.save(path)?;
    apply_remember(&mut vault, remember, path);
    Ok((vault, recovery))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_MODES: [UnlockMode; 3] = [
        UnlockMode::ThisPc,
        UnlockMode::AskAtLogon,
        UnlockMode::AskWhenNeeded,
    ];

    #[test]
    fn no_vault_asks_to_create_only_when_a_job_needs_it() {
        for mode in ALL_MODES {
            assert_eq!(at_start(false, mode, false, true), AtStart::AskToCreate);
            assert_eq!(at_start(false, mode, false, false), AtStart::Nothing);
        }
    }

    #[test]
    fn this_pc_unlocks_without_asking_when_its_key_is_saved() {
        assert_eq!(
            at_start(true, UnlockMode::ThisPc, true, false),
            AtStart::OnThisPc
        );
        assert_eq!(
            at_start(true, UnlockMode::ThisPc, true, true),
            AtStart::OnThisPc
        );
        // No saved key yet: ask once, but only when a job needs the vault.
        assert_eq!(
            at_start(true, UnlockMode::ThisPc, false, true),
            AtStart::AskToUnlock
        );
        assert_eq!(
            at_start(true, UnlockMode::ThisPc, false, false),
            AtStart::Nothing
        );
    }

    #[test]
    fn the_ask_modes_never_use_a_saved_key() {
        assert_eq!(
            at_start(true, UnlockMode::AskAtLogon, true, false),
            AtStart::AskToUnlock
        );
        assert_eq!(
            at_start(true, UnlockMode::AskWhenNeeded, true, true),
            AtStart::AskToUnlock
        );
        assert_eq!(
            at_start(true, UnlockMode::AskWhenNeeded, true, false),
            AtStart::Nothing
        );
    }

    #[test]
    fn only_a_lock_the_agent_made_unlocks_again() {
        let auto = VaultState::Locked { by_user: false };
        let by_user = VaultState::Locked { by_user: true };
        assert!(unlocks_again(auto, UnlockMode::ThisPc, true));
        assert!(
            !unlocks_again(by_user, UnlockMode::ThisPc, true),
            "Lock Vault stays locked"
        );
        assert!(
            !unlocks_again(auto, UnlockMode::ThisPc, false),
            "no saved key"
        );
        assert!(!unlocks_again(auto, UnlockMode::AskAtLogon, true));
        assert!(!unlocks_again(auto, UnlockMode::AskWhenNeeded, true));
        assert!(!unlocks_again(
            VaultState::Unlocked,
            UnlockMode::ThisPc,
            true
        ));
        assert!(!unlocks_again(
            VaultState::Missing,
            UnlockMode::ThisPc,
            true
        ));
    }

    #[test]
    fn a_new_password_must_be_typed_the_same_twice() {
        assert!(check_new_password("", "").is_err());
        assert!(check_new_password("test-password-a", "test-password-b").is_err());
        assert!(check_new_password("test-password-a", "test-password-a").is_ok());
    }

    #[test]
    fn creating_never_overwrites_a_vault_and_remembers_this_pc() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("vault").join(launchdeck_vault::FILE_NAME);
        let pc = ThisPc::detect().expect("this PC");
        let file = dir.path().join("vault").join(pc.file_name());
        let password = SecretString::from("test-password-create");
        let remember = Remember::Yes(pc.clone(), file.clone());
        let (vault, recovery) = create_vault(&path, &password, true, &remember).expect("creates");
        assert!(recovery.is_some());
        assert!(
            path.is_file() && file.is_file(),
            "the vault and the saved key are where they belong"
        );
        assert_eq!(vault.remembered_pcs().len(), 1);
        let before = std::fs::read(&path).expect("read");
        assert!(create_vault(&path, &password, false, &Remember::NotOffered).is_err());
        assert_eq!(
            std::fs::read(&path).expect("read"),
            before,
            "the vault is untouched"
        );

        // The saved key opens it without the password, and forgetting removes it.
        let key = dpapi::unwrap(&std::fs::read(&file).expect("read"), &pc).expect("unwrap");
        let mut reopened = Vault::open(&path, &Credential::VaultKey(&key)).expect("opens");
        assert_eq!(reopened.remembered_pcs().len(), 1);
        apply_remember(&mut reopened, &Remember::No(pc, file.clone()), &path);
        assert!(!file.exists());
        let again = Vault::open(&path, &Credential::Password(&password)).expect("opens");
        assert!(again.remembered_pcs().is_empty());
    }

    #[test]
    fn locking_drops_the_vault_and_remembers_who_locked_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut vui = VaultUi::new(dir.path(), VaultSettings::default(), false);
        let password = SecretString::from("test-password-lock");
        let unlock = |vui: &mut VaultUi| {
            vui.vault = Some(Vault::create(&password, KdfParams::MINIMUM).expect("creates"));
            vui.state = VaultState::Unlocked;
        };
        unlock(&mut vui);
        assert!(vui.drop_key(LockReason::Sleep));
        assert!(vui.vault.is_none(), "the key is gone");
        assert_eq!(vui.state, VaultState::Locked { by_user: false });
        assert!(!vui.drop_key(LockReason::Tray), "already locked");
        unlock(&mut vui);
        assert!(vui.drop_key(LockReason::Tray));
        assert_eq!(vui.state, VaultState::Locked { by_user: true });
    }
}
