//! VeraCrypt mount jobs in the agent (docs/specs/mounts.md): finds
//! VeraCrypt, looks at the drive letter, gets the secret from the vault,
//! runs VeraCrypt through the child-process helper, and looks at the letter
//! again. The decisions are `launchdeck_core::mount`'s; Windows is asked
//! through `launchdeck_platform_win`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use launchdeck_core::history::{Record, Recorder};
use launchdeck_core::jobs::{MountAction, VeraCryptJob};
use launchdeck_core::mount::{self, Before, Extras, Known, Letter, Mode, Version};
use launchdeck_core::paths::{self, TokenValues};
use launchdeck_core::runs::RunOutcome;
use launchdeck_platform_win::child::{self, Cancel, ChildEnd, ChildError, ChildSpec};
use launchdeck_platform_win::keypipe::KeyPipe;
use launchdeck_platform_win::veracrypt::{self, LetterInfo};

use crate::vault_desk::{Refused, VaultDesk};

/// How long Exit waits for "dismount everything".
const EXIT_TIMEOUT: Duration = Duration::from_secs(60);

/// How often a portable VeraCrypt's letter is looked at while its run
/// waits for it (§4.1).
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// What a mount run needs besides its job.
pub struct Mounts {
    pub desk: Arc<VaultDesk>,
    /// The volume each job mounted last; also in the state database.
    pub known: Mutex<HashMap<String, Known>>,
    pub history: Recorder,
    pub cancel: Arc<Cancel>,
    /// For keyfile paths kept in a vault entry.
    pub tokens: TokenValues,
    pub data_root: String,
}

/// The VeraCrypt a job uses.
struct Found {
    exe: PathBuf,
    version: Version,
    mode: Mode,
}

fn failed(retryable: bool, error: String) -> RunOutcome {
    RunOutcome::Failure { retryable, error }
}

fn find(path: Option<&str>) -> Result<Found, String> {
    let exe = match path {
        Some(path) if Path::new(path).is_file() => PathBuf::from(path),
        Some(path) => {
            return Err(format!(
                "VeraCrypt wasn't found at {path}. Check veracrypt_path in the job."
            ));
        }
        None => veracrypt::installed_exe().ok_or(
            "VeraCrypt wasn't found. Install it, or set veracrypt_path in the job to a portable copy.",
        )?,
    };
    let shown = exe.display().to_string();
    let version = veracrypt::file_version(&exe).map(Version).ok_or_else(|| {
        format!(
            "{shown} has no version information, so Launch Deck can't tell which VeraCrypt it is."
        )
    })?;
    let mode = mount::mode(
        &shown,
        version,
        veracrypt::driver_installed(),
        veracrypt::driver_version().map(Version),
    )?;
    Ok(Found { exe, version, mode })
}

fn letter(letter: char) -> Letter {
    match veracrypt::letter(letter) {
        LetterInfo::Free => Letter::Free,
        LetterInfo::VeraCrypt { serial } => Letter::VeraCrypt { serial },
        LetterInfo::Other { what } => Letter::Other { what },
    }
}

impl Mounts {
    /// Runs one attempt of a VeraCrypt job. Blocks: VeraCrypt takes a
    /// second to mount and ten to refuse a password.
    pub fn run(&self, job_id: &str, job: &VeraCryptJob) -> RunOutcome {
        if job.action == MountAction::Dismount
            && !matches!(letter(job.letter), Letter::VeraCrypt { .. })
        {
            return RunOutcome::Success {
                summary: format!("nothing to dismount at {}:", job.letter),
            };
        }
        let found = match find(job.veracrypt_path.as_deref()) {
            Ok(found) => found,
            Err(why) => return failed(false, why),
        };
        match job.action {
            MountAction::Mount => self.mount(job_id, job, &found),
            MountAction::Dismount => self.dismount(job_id, job, &found),
        }
    }

    fn mount(&self, job_id: &str, job: &VeraCryptJob, found: &Found) -> RunOutcome {
        let (Some(volume), Some(entry)) = (job.volume.as_deref(), job.vault_entry.as_deref())
        else {
            // jobs.toml is refused without them; this is for the type.
            return failed(
                false,
                "the mount job has no volume or no vault_entry".into(),
            );
        };
        let name = mount::volume_name(volume);
        if let Some(why) = mount::truecrypt_refusal(job, volume, found.version) {
            return failed(false, why);
        }
        if !volume.starts_with(r"\Device\") && !Path::new(volume).is_file() {
            // Retried: its drive may only not be there yet.
            return failed(
                true,
                format!("Couldn't mount {name}: {volume} doesn't exist. Is its drive connected?"),
            );
        }
        let known = self
            .known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(job_id)
            .cloned();
        let before = mount::before(
            job.letter,
            &letter(job.letter),
            volume,
            known.as_ref(),
            &veracrypt::volumes(),
        );
        match before {
            Before::Mount => {}
            Before::AlreadyMounted => {
                return RunOutcome::Success {
                    summary: format!("{name} is already mounted at {}:", job.letter),
                };
            }
            Before::Refuse(why) => return failed(false, why),
        }

        let secrets = match self.desk.container(entry) {
            Ok(secrets) => secrets,
            Err(Refused::Locked) => {
                return RunOutcome::Blocked {
                    reason: "the vault is locked. Unlock it from the tray, then run the job again."
                        .into(),
                };
            }
            Err(Refused::Closed) => return RunOutcome::Cancelled,
            Err(Refused::NoVault) => {
                return failed(false, "the vault doesn't exist yet, so there is no password or keyfile for this container.".into());
            }
            Err(Refused::NoEntry) => {
                return failed(false, format!("the vault has no entry '{entry}'."));
            }
            Err(Refused::NotAContainer | Refused::NotASecret) => {
                return failed(
                    false,
                    format!("the vault entry '{entry}' isn't a container entry."),
                );
            }
        };
        let pipe = match secrets.keyfile {
            Some(_) if found.mode == Mode::Portable => {
                return failed(
                    false,
                    format!(
                        "Couldn't mount {name}: its keyfile is kept in the vault and is given only to the VeraCrypt that Launch Deck starts, but a portable VeraCrypt restarts itself as administrator. Install VeraCrypt to mount this container."
                    ),
                );
            }
            Some(key) => match KeyPipe::serve(key) {
                Ok(pipe) => Some(Arc::new(pipe)),
                Err(e) => return failed(true, format!("Couldn't mount {name}: {e}")),
            },
            None => None,
        };
        let extras = Extras {
            pim: secrets.pim,
            hash: secrets.hash,
            keyfile_paths: secrets
                .keyfile_paths
                .iter()
                .map(|p| paths::expand(p, &self.tokens, &self.data_root))
                .collect(),
            keyfile_pipe: pipe.as_ref().map(|p| p.path().to_string()),
            password: secrets.password.is_some(),
        };
        let args = mount::mount_args(job, volume, found.version, &extras);
        let mut spec = ChildSpec::new(&found.exe);
        tracing::info!(
            target: "mount",
            "job '{job_id}': {}",
            mount::shown(&found.exe.display().to_string(), &args, &extras)
        );
        spec.args = args.into_iter().map(Into::into).collect();
        spec.secret_args = secrets.password.into_iter().collect();
        spec.timeout = Some(mount::CALL_TIMEOUT);
        spec.cancel = Some(Arc::clone(&self.cancel));
        if let Some(pipe) = &pipe {
            let pipe = Arc::clone(pipe);
            spec.on_start = Some(Box::new(move |pid| pipe.expect(pid)));
        }
        let started = Instant::now();
        let ran = child::run(&spec);
        // With it go the password and the pipe's other owner.
        drop(spec);
        if let Some(served) = pipe.and_then(Arc::into_inner).map(KeyPipe::finish) {
            if served.refused > 0 {
                tracing::warn!(
                    target: "mount",
                    "job '{job_id}': {} other {} tried to read the keyfile pipe and {} refused",
                    served.refused,
                    if served.refused == 1 { "process" } else { "processes" },
                    if served.refused == 1 { "was" } else { "were" }
                );
            }
            if !served.served {
                tracing::warn!(target: "mount", "job '{job_id}': VeraCrypt never read the keyfile");
            }
        }
        let code = match self.ended(job_id, ran, started) {
            Ok(code) => code,
            Err(outcome) => return outcome,
        };
        let exit = match found.mode {
            Mode::Installed => Some(code),
            Mode::Portable => {
                // Its exit code is always 0, and the volume comes later,
                // from the copy it started as administrator.
                if !self.wait_until(mount::PORTABLE_WAIT, || {
                    matches!(letter(job.letter), Letter::VeraCrypt { .. })
                }) {
                    return RunOutcome::Cancelled;
                }
                None
            }
        };
        let after = letter(job.letter);
        let outcome = mount::after(job.letter, volume, exit, &after);
        if let (
            RunOutcome::Success { .. },
            Letter::VeraCrypt {
                serial: Some(serial),
            },
        ) = (&outcome, &after)
        {
            self.remember(job_id, volume, *serial);
        }
        outcome
    }

    fn dismount(&self, job_id: &str, job: &VeraCryptJob, found: &Found) -> RunOutcome {
        let args = mount::dismount_args(Some(job.letter));
        tracing::info!(
            target: "mount",
            "job '{job_id}': {}",
            mount::shown(&found.exe.display().to_string(), &args, &Extras::default())
        );
        let mut spec = ChildSpec::new(&found.exe);
        spec.args = args.into_iter().map(Into::into).collect();
        spec.timeout = Some(mount::CALL_TIMEOUT);
        spec.cancel = Some(Arc::clone(&self.cancel));
        let started = Instant::now();
        if let Err(outcome) = self.ended(job_id, child::run(&spec), started) {
            return outcome;
        }
        if found.mode == Mode::Portable
            && !self.wait_until(mount::PORTABLE_WAIT, || {
                !matches!(letter(job.letter), Letter::VeraCrypt { .. })
            })
        {
            return RunOutcome::Cancelled;
        }
        mount::after_dismount(job.letter, &letter(job.letter))
    }

    /// VeraCrypt's exit code, or how the attempt ended without one.
    fn ended(
        &self,
        job_id: &str,
        ran: Result<child::ChildOutput, ChildError>,
        started: Instant,
    ) -> Result<u32, RunOutcome> {
        let took = started.elapsed().as_millis();
        match ran.map(|out| out.end) {
            Ok(ChildEnd::Exited(code)) => {
                tracing::info!(
                    target: "mount",
                    "job '{job_id}': VeraCrypt exited with code {code} after {took} ms"
                );
                Ok(code)
            }
            Ok(ChildEnd::TimedOut) => Err(failed(
                // Question 37: a timeout is retried.
                true,
                "VeraCrypt didn't finish within 5 minutes and was stopped.".into(),
            )),
            Ok(ChildEnd::Cancelled) => {
                tracing::warn!(
                    target: "mount",
                    "job '{job_id}': VeraCrypt was stopped and the run cancelled: Launch Deck is exiting"
                );
                Err(RunOutcome::Cancelled)
            }
            // The helper's errors name the program only.
            Err(e @ ChildError::Start { .. }) => Err(failed(false, e.to_string())),
            Err(e) => Err(failed(true, e.to_string())),
        }
    }

    /// Looks every half second until `there` holds or `limit` has passed.
    /// `false`: Launch Deck is exiting. This waits inside a run, for a UAC
    /// prompt someone has to answer; nothing here runs while idle.
    fn wait_until(&self, limit: Duration, there: impl Fn() -> bool) -> bool {
        let started = Instant::now();
        while !there() && started.elapsed() < limit {
            if self.cancel.is_cancelled() {
                return false;
            }
            std::thread::sleep(LOOK_EVERY);
        }
        true
    }

    fn remember(&self, job_id: &str, volume: &str, serial: u32) {
        let known = Known {
            volume: volume.to_string(),
            serial,
        };
        let mut all = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if all.get(job_id) != Some(&known) {
            all.insert(job_id.to_string(), known.clone());
            self.history.record(Record::Mounted {
                job_id: job_id.to_string(),
                known,
                at: Timestamp::now(),
            });
        }
    }
}

/// Exit, with `dismount_on_exit` on (§4.7, question 48): dismounts every
/// VeraCrypt volume on the PC, never by force. `portable`: a job's
/// `veracrypt_path`, for when none is installed.
pub fn dismount_all(portable: Option<&str>) {
    let letters = |volumes: &[(char, Option<u32>)]| {
        volumes
            .iter()
            .map(|(l, _)| format!("{l}:"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mounted = veracrypt::volumes();
    if mounted.is_empty() {
        return;
    }
    let found = match find(None).or_else(|e| portable.map_or(Err(e), |p| find(Some(p)))) {
        Ok(found) => found,
        Err(why) => {
            tracing::error!(
                target: "mount",
                "Exit: {} still mounted, because VeraCrypt can't be used to dismount: {why}",
                letters(&mounted)
            );
            return;
        }
    };
    let args = mount::dismount_args(None);
    tracing::info!(
        target: "mount",
        "Exit: dismounting every VeraCrypt volume ({}): {}",
        letters(&mounted),
        mount::shown(&found.exe.display().to_string(), &args, &Extras::default())
    );
    let mut spec = ChildSpec::new(&found.exe);
    spec.args = args.into_iter().map(Into::into).collect();
    spec.timeout = Some(EXIT_TIMEOUT);
    let started = Instant::now();
    match child::run(&spec).map(|out| out.end) {
        Ok(ChildEnd::Exited(code)) => tracing::info!(
            target: "mount",
            "Exit: VeraCrypt exited with code {code} after {} ms",
            started.elapsed().as_millis()
        ),
        Ok(_) => {
            tracing::error!(target: "mount", "Exit: VeraCrypt didn't finish within a minute and was stopped")
        }
        Err(e) => tracing::error!(target: "mount", "Exit: {e}"),
    }
    if found.mode == Mode::Portable {
        // It dismounts from a copy it started as administrator, after the
        // UAC prompt.
        while !veracrypt::volumes().is_empty() && started.elapsed() < EXIT_TIMEOUT {
            std::thread::sleep(LOOK_EVERY);
        }
    }
    let left = veracrypt::volumes();
    if left.is_empty() {
        tracing::info!(target: "mount", "Exit: {} dismounted", letters(&mounted));
    } else {
        tracing::error!(
            target: "mount",
            "Exit: {} still mounted: files are open there, or VeraCrypt refused. Launch Deck never forces a dismount.",
            letters(&left)
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use launchdeck_core::history::{Db, History};
    use secrecy::{SecretSlice, SecretString};

    use super::*;
    use crate::vault_desk::{ContainerSecrets, Given};

    const PASSWORD: &str = "test-password-mount-job";

    /// One at a time: the real-VeraCrypt tests share two drive letters.
    static LETTERS: Mutex<()> = Mutex::new(());

    struct Fixture {
        mounts: Mounts,
        history: History,
        state: tempfile::TempDir,
    }

    fn fixture() -> Fixture {
        let state = tempfile::tempdir().expect("temp dir");
        let db = Db::open(state.path()).expect("opens").db;
        let history = History::start(db, 90, Timestamp::now(), |e, lost| {
            panic!("{lost} lost: {e}")
        })
        .expect("starts");
        let dir = state.path().display().to_string();
        let mounts = Mounts {
            desk: Arc::new(VaultDesk::default()),
            known: Mutex::new(HashMap::new()),
            history: history.recorder(),
            cancel: Cancel::new().expect("an event"),
            tokens: TokenValues {
                ld_drive: String::new(),
                ld_data: dir.clone(),
                ld_exe_dir: dir.clone(),
                userprofile: dir.clone(),
                desktop: dir.clone(),
            },
            data_root: dir,
        };
        Fixture {
            mounts,
            history,
            state,
        }
    }

    impl Fixture {
        /// Stops the history thread and reads what was remembered.
        fn remembered(self) -> HashMap<String, Known> {
            let Self {
                mounts,
                history,
                state,
            } = self;
            drop(mounts);
            drop(history);
            Db::open(state.path())
                .expect("opens")
                .db
                .mounts()
                .expect("reads")
        }
    }

    fn job(volume: &Path, letter: char) -> VeraCryptJob {
        VeraCryptJob {
            action: MountAction::Mount,
            volume: Some(volume.display().to_string()),
            letter,
            vault_entry: Some("the-entry".into()),
            truecrypt: false,
            read_only: false,
            removable: false,
            veracrypt_path: None,
        }
    }

    fn password(text: &str) -> Result<ContainerSecrets, Refused> {
        Ok(ContainerSecrets {
            password: Some(SecretString::from(text)),
            keyfile: None,
            keyfile_paths: Vec::new(),
            pim: None,
            hash: None,
        })
    }

    /// Runs the job while a thread plays the UI thread, answering the
    /// vault desk with `reply`.
    fn run(
        mounts: &Mounts,
        reply: &(dyn Fn() -> Result<ContainerSecrets, Refused> + Sync),
        job_id: &str,
        job: &VeraCryptJob,
    ) -> RunOutcome {
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    for waiting in mounts.desk.waiting() {
                        assert_eq!(waiting.entry, "the-entry");
                        mounts
                            .desk
                            .reply(waiting.ticket, reply().map(Given::Container));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let outcome = mounts.run(job_id, job);
            done.store(true, Ordering::SeqCst);
            outcome
        })
    }

    /// A new 10 MB container made by VeraCrypt Format, in `dir`.
    fn create(dir: &Path, name: &str, password: &str, keyfile: Option<&Path>) -> PathBuf {
        let exe = veracrypt::installed_exe().expect("VeraCrypt is installed");
        let file = dir.join(name);
        let mut spec = ChildSpec::new(exe.with_file_name("VeraCrypt Format.exe"));
        spec.args = vec!["/create".into(), file.clone().into()];
        spec.args.extend(
            ["/size", "10M", "/encryption", "AES", "/hash", "sha512"]
                .into_iter()
                .chain(["/filesystem", "FAT", "/silent"])
                .map(Into::into),
        );
        if let Some(keyfile) = keyfile {
            spec.args.extend(["/keyfile".into(), keyfile.into()]);
        }
        spec.args.push("/password".into());
        spec.secret_args = vec![SecretString::from(password)];
        spec.timeout = Some(Duration::from_secs(120));
        let out = child::run(&spec).expect("VeraCrypt Format starts");
        assert_eq!(out.end, ChildEnd::Exited(0), "creating {name}");
        file
    }

    /// The letters are free and nothing of anyone's is mounted, or the test
    /// stops: these tests dismount, and one of them dismounts everything.
    fn letters() -> std::sync::MutexGuard<'static, ()> {
        let guard = LETTERS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            veracrypt::volumes().is_empty(),
            "a VeraCrypt volume is mounted; these tests won't go near it"
        );
        for l in ['T', 'U'] {
            assert_eq!(letter(l), Letter::Free, "{l}: is in use");
        }
        guard
    }

    /// Dismounts what a test left at T: and U:, whatever happened in it.
    struct Cleanup;

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let Some(exe) = veracrypt::installed_exe() else {
                return;
            };
            for l in ['T', 'U'] {
                if matches!(letter(l), Letter::VeraCrypt { .. }) {
                    let mut spec = ChildSpec::new(&exe);
                    spec.args = mount::dismount_args(Some(l))
                        .into_iter()
                        .map(Into::into)
                        .collect();
                    spec.timeout = Some(Duration::from_secs(60));
                    let _ = child::run(&spec);
                }
            }
        }
    }

    /// "Dismount all" is about to run: stops unless every VeraCrypt volume
    /// is one of the test's own, at T: or U:.
    fn only_ours() {
        let mounted = veracrypt::volumes();
        assert!(
            mounted.iter().all(|(l, _)| ['T', 'U'].contains(l)),
            "a VeraCrypt volume that isn't the test's is mounted: {mounted:?}"
        );
    }

    fn failure(outcome: &RunOutcome) -> (bool, &str) {
        match outcome {
            RunOutcome::Failure { retryable, error } => (*retryable, error),
            other => panic!("not a failure: {other:?}"),
        }
    }

    #[test]
    fn a_veracrypt_path_that_isnt_there_is_said_plainly() {
        let fixture = fixture();
        let job = VeraCryptJob {
            veracrypt_path: Some(r"C:\launchdeck-test-no-such-folder\VeraCrypt.exe".into()),
            ..job(Path::new(r"C:\launchdeck-test-no-such-folder\x.hc"), 'T')
        };
        let outcome = fixture.mounts.run("m", &job);
        let (retryable, error) = failure(&outcome);
        assert!(!retryable);
        assert_eq!(
            error,
            r"VeraCrypt wasn't found at C:\launchdeck-test-no-such-folder\VeraCrypt.exe. Check veracrypt_path in the job."
        );
    }

    #[test]
    #[ignore = "needs installed VeraCrypt and a free T: and U:"]
    fn a_mount_job_from_the_first_mount_to_the_dismount() {
        let _letters = letters();
        let fixture = fixture();
        let mounts = &fixture.mounts;
        let dir = tempfile::tempdir().expect("temp dir");
        let _cleanup = Cleanup;
        let work = create(dir.path(), "work.hc", PASSWORD, None);
        let other = create(dir.path(), "other.hc", PASSWORD, None);
        let right = || password(PASSWORD);
        let summary = |outcome: RunOutcome| match outcome {
            RunOutcome::Success { summary } => summary,
            other => panic!("not a success: {other:?}"),
        };

        // A missing container is retried; nothing is asked of the vault.
        let gone = run(
            mounts,
            &|| panic!("asked"),
            "m-gone",
            &job(&dir.path().join("gone.hc"), 'T'),
        );
        let (retryable, error) = failure(&gone);
        assert!(
            retryable && error.contains("gone.hc doesn't exist"),
            "{error}"
        );

        // A letter something else holds: the system drive.
        let system = std::env::var("SystemRoot")
            .expect("SystemRoot")
            .chars()
            .next()
            .expect("a letter");
        let taken = run(mounts, &|| panic!("asked"), "m-taken", &job(&work, system));
        let (retryable, error) = failure(&taken);
        assert!(!retryable);
        assert!(
            error.starts_with(&format!(
                "Couldn't mount work.hc: the drive letter {system}: is in use by "
            )),
            "{error}"
        );

        // A locked vault blocks; a vault that isn't there fails; exit cancels.
        assert!(matches!(
            run(mounts, &|| Err(Refused::Locked), "m-work", &job(&work, 'T')),
            RunOutcome::Blocked { reason } if reason.starts_with("the vault is locked")
        ));
        for (refused, says) in [
            (Refused::NoVault, "the vault doesn't exist yet"),
            (Refused::NoEntry, "the vault has no entry 'the-entry'"),
            (Refused::NotAContainer, "isn't a container entry"),
        ] {
            let outcome = run(mounts, &move || Err(refused), "m-work", &job(&work, 'T'));
            let (retryable, error) = failure(&outcome);
            assert!(!retryable && error.contains(says), "{error}");
        }
        assert_eq!(letter('T'), Letter::Free);

        // A wrong password: refused by VeraCrypt, not retried, nothing mounted.
        let wrong = run(
            mounts,
            &|| password("test-password-mount-wrong"),
            "m-work",
            &job(&work, 'T'),
        );
        let (retryable, error) = failure(&wrong);
        assert!(
            !retryable && error.starts_with("VeraCrypt refused work.hc (exit code 1)"),
            "{error}"
        );
        assert_eq!(letter('T'), Letter::Free);

        // The mount, and the same job again: already mounted.
        assert_eq!(
            summary(run(mounts, &right, "m-work", &job(&work, 'T'))),
            "work.hc mounted at T:"
        );
        let Letter::VeraCrypt {
            serial: Some(serial),
        } = letter('T')
        else {
            panic!("T: is {:?}", letter('T'));
        };
        assert_eq!(
            summary(run(mounts, &|| panic!("asked"), "m-work", &job(&work, 'T'))),
            "work.hc is already mounted at T:"
        );
        // The same container at another letter is named where it is.
        let elsewhere = run(mounts, &|| panic!("asked"), "m-work", &job(&work, 'U'));
        assert!(
            failure(&elsewhere)
                .1
                .starts_with("work.hc is already mounted at T:, not U:")
        );
        // Another job can't tell what is at T:.
        let unknown = run(mounts, &|| panic!("asked"), "m-other", &job(&other, 'T'));
        let (retryable, error) = failure(&unknown);
        assert!(
            !retryable && error.starts_with("T: already holds a VeraCrypt volume"),
            "{error}"
        );

        // A dismount job refuses while a file is open, then dismounts, and
        // has nothing to do the third time.
        let dismount = VeraCryptJob {
            action: MountAction::Dismount,
            volume: None,
            vault_entry: None,
            ..job(&work, 'T')
        };
        let held = std::fs::File::create(r"T:\held.txt").expect("a file on the test volume");
        let busy = run(mounts, &|| panic!("asked"), "d-work", &dismount);
        let (retryable, error) = failure(&busy);
        assert!(
            retryable && error.contains("files are open on it"),
            "{error}"
        );
        drop(held);
        assert_eq!(
            summary(run(mounts, &|| panic!("asked"), "d-work", &dismount)),
            "dismounted T:"
        );
        assert_eq!(letter('T'), Letter::Free);
        assert_eq!(
            summary(run(mounts, &|| panic!("asked"), "d-work", &dismount)),
            "nothing to dismount at T:"
        );

        let remembered = fixture.remembered();
        assert_eq!(remembered.len(), 1);
        assert_eq!(
            remembered["m-work"],
            Known {
                volume: work.display().to_string(),
                serial
            }
        );
    }

    #[test]
    #[ignore = "needs installed VeraCrypt and a free T: and U:"]
    fn a_keyfile_from_the_vault_mounts_a_container_and_exit_dismounts_all() {
        let _letters = letters();
        let fixture = fixture();
        let mounts = &fixture.mounts;
        let dir = tempfile::tempdir().expect("temp dir");
        let _cleanup = Cleanup;
        // Not a real key: 64 bytes of an obvious fixture.
        let key: Vec<u8> = b"test-password-keyfile-"
            .iter()
            .copied()
            .cycle()
            .take(64)
            .collect();
        let on_disk = dir.path().join("only-for-creating.key");
        std::fs::write(&on_disk, &key).expect("writes");
        let keyed = create(dir.path(), "keyed.hc", "", Some(&on_disk));
        std::fs::remove_file(&on_disk).expect("removes");
        let plain = create(dir.path(), "plain.hc", PASSWORD, None);

        let keyfile = || {
            Ok(ContainerSecrets {
                password: None,
                keyfile: Some(SecretSlice::from(key.clone())),
                keyfile_paths: Vec::new(),
                pim: None,
                hash: None,
            })
        };
        assert!(matches!(
            run(mounts, &keyfile, "m-keyed", &job(&keyed, 'U')),
            RunOutcome::Success { summary } if summary == "keyed.hc mounted at U:"
        ));
        assert!(matches!(
            run(mounts, &|| password(PASSWORD), "m-plain", &job(&plain, 'T')),
            RunOutcome::Success { .. }
        ));
        // The key was never a file again.
        let files: Vec<_> = std::fs::read_dir(dir.path())
            .expect("lists")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(files.len(), 2, "{files:?}");

        // Exit: everything goes, except a volume with a file open on it.
        let held = std::fs::File::create(r"T:\held.txt").expect("a file on the test volume");
        only_ours();
        dismount_all(None);
        assert_eq!(
            veracrypt::volumes()
                .iter()
                .map(|(l, _)| *l)
                .collect::<Vec<_>>(),
            ['T']
        );
        drop(held);
        only_ours();
        dismount_all(None);
        assert!(veracrypt::volumes().is_empty());
        // And with nothing mounted, nothing is started.
        only_ours();
        dismount_all(None);
        assert_eq!(fixture.remembered().len(), 2);
    }
}
