//! VeraCrypt mounts (docs/specs/mounts.md): what a drive letter says before
//! and after VeraCrypt runs, and VeraCrypt's command line. Nothing here
//! touches Windows; the runner asks it what the letter is and tells it here.

use std::fmt;

use crate::jobs::VeraCryptJob;
use crate::runs::RunOutcome;

/// How long one VeraCrypt call may take. A wrong password takes about 10 s
/// with the default key derivation; a large PIM takes longer.
pub const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// How long a portable VeraCrypt's volume may take to appear: the UAC prompt,
/// then the key derivation.
pub const PORTABLE_WAIT: std::time::Duration = std::time::Duration::from_secs(2 * 60);

/// An exe's numeric file version (`VS_FIXEDFILEINFO`). VeraCrypt 1.25.9 is
/// `1.25.9.0`; its version *string* is only `1.25`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u16; 4]);

impl Version {
    /// TrueCrypt mode (`/tc`) ended with 1.25.9. A later VeraCrypt answers
    /// `/tc` with a dialog that hangs the run (ADR-023).
    pub fn has_truecrypt_mode(self) -> bool {
        (self.0[0], self.0[1]) < (1, 26)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0[0], self.0[1], self.0[2])
    }
}

/// Whether VeraCrypt's driver is installed as a service (ADR-023).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Runs unelevated with no prompt; its exit code means something.
    Installed,
    /// Asks for UAC on every call and always exits 0.
    Portable,
}

/// Whether this VeraCrypt can be used, and how its answer is read (§4.1).
/// `driver`: the installed driver's version, when it could be read.
pub fn mode(
    exe: &str,
    version: Version,
    driver_installed: bool,
    driver: Option<Version>,
) -> Result<Mode, String> {
    match driver {
        _ if !driver_installed => Ok(Mode::Portable),
        // Only one VeraCrypt version runs on a PC. Another one answers with
        // modal dialogs that would hang the run (ADR-023).
        Some(driver) if driver != version => Err(format!(
            "{exe} is VeraCrypt {version}, but VeraCrypt {driver} is installed on this PC, and only one version can run at a time. Remove veracrypt_path from the job to use the installed one."
        )),
        _ => Ok(Mode::Installed),
    }
}

/// Why a TrueCrypt volume can't be mounted with this VeraCrypt, if it can't.
pub fn truecrypt_refusal(job: &VeraCryptJob, volume: &str, version: Version) -> Option<String> {
    (job.truecrypt && !version.has_truecrypt_mode()).then(|| {
        format!(
            "Couldn't mount {}: the job says it is a TrueCrypt volume, and VeraCrypt {version} has no TrueCrypt mode (it ended with 1.25.9). Convert the volume to VeraCrypt format with VeraCrypt 1.25.9, or install that version.",
            volume_name(volume)
        )
    })
}

/// What a drive letter holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Letter {
    Free,
    /// `serial`: the volume's serial number, when it could be read.
    VeraCrypt {
        serial: Option<u32>,
    },
    /// `what`: its label or its kind, for the message.
    Other {
        what: String,
    },
}

/// The volume a job mounted last time (the `mounts` table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub volume: String,
    pub serial: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    Mount,
    AlreadyMounted,
    /// Not retried.
    Refuse(String),
}

/// The file name of a container, for messages.
pub fn volume_name(volume: &str) -> &str {
    volume
        .rsplit(['\\', '/'])
        .find(|part| !part.is_empty())
        .unwrap_or(volume)
}

/// Windows paths: case and the slash's direction don't matter.
fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// What to do about `letter` before mounting `volume` there (§4.2).
/// `mounted` is every VeraCrypt volume on the PC with its serial number.
pub fn before(
    letter: char,
    state: &Letter,
    volume: &str,
    known: Option<&Known>,
    mounted: &[(char, Option<u32>)],
) -> Before {
    let name = volume_name(volume);
    // What was remembered is about one container file.
    let serial = known
        .filter(|k| same_path(&k.volume, volume))
        .map(|k| k.serial);
    match state {
        Letter::VeraCrypt { serial: here } if serial.is_some() && *here == serial => {
            Before::AlreadyMounted
        }
        Letter::VeraCrypt { .. } => Before::Refuse(format!(
            "{letter}: already holds a VeraCrypt volume, and Launch Deck can't tell whether it is {name}: it didn't mount it there. Dismount it in VeraCrypt, or choose another letter in the job."
        )),
        Letter::Other { what } => Before::Refuse(format!(
            "Couldn't mount {name}: the drive letter {letter}: is in use by {what}. Choose another letter in the job."
        )),
        Letter::Free => {
            let elsewhere = serial.and_then(|s| {
                mounted
                    .iter()
                    .find(|(l, at)| *l != letter && *at == Some(s))
                    .map(|(l, _)| *l)
            });
            match elsewhere {
                Some(other) => Before::Refuse(format!(
                    "{name} is already mounted at {other}:, not {letter}:. Dismount it there, or change the job's letter."
                )),
                None => Before::Mount,
            }
        }
    }
}

/// The outcome of a mount, from the letter after VeraCrypt ran (§4.5).
/// `exit` is `None` for a portable VeraCrypt, whose code means nothing.
pub fn after(letter: char, volume: &str, exit: Option<u32>, state: &Letter) -> RunOutcome {
    let name = volume_name(volume);
    let failed = |error: String| RunOutcome::Failure {
        // A wrong password is never retried, and a second UAC prompt would
        // only nag.
        retryable: false,
        error,
    };
    match (exit, state) {
        (None | Some(0), Letter::VeraCrypt { .. }) => RunOutcome::Success {
            summary: format!("{name} mounted at {letter}:"),
        },
        (Some(0), _) => failed(format!(
            "VeraCrypt reported success but {letter}: didn't appear. {name} may already be mounted at another letter."
        )),
        (None, _) => failed(format!(
            "Couldn't mount {name}: the volume didn't appear at {letter}:. Was the UAC prompt declined, or the password or keyfile wrong?"
        )),
        (Some(code), _) => failed(format!(
            "VeraCrypt refused {name} (exit code {code}): a wrong password or keyfile, a wrong PIM or hash, or the file isn't a VeraCrypt volume. Check its vault entry."
        )),
    }
}

/// The outcome of a dismount, from the letter after VeraCrypt ran (§4.7).
pub fn after_dismount(letter: char, state: &Letter) -> RunOutcome {
    match state {
        Letter::VeraCrypt { .. } => RunOutcome::Failure {
            // Open files close.
            retryable: true,
            error: format!(
                "Couldn't dismount {letter}: files are open on it. Close them and run the job again; Launch Deck never forces a dismount."
            ),
        },
        _ => RunOutcome::Success {
            summary: format!("dismounted {letter}:"),
        },
    }
}

/// What the vault entry adds to the command line. No secret is in here:
/// the password is handed to the child-process helper on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extras {
    pub pim: Option<u32>,
    pub hash: Option<String>,
    /// Keyfiles kept as files, tokens already expanded.
    pub keyfile_paths: Vec<String>,
    /// The one-time pipe that serves the entry's keyfile bytes.
    pub keyfile_pipe: Option<String>,
    /// `/p` follows, with the password after it.
    pub password: bool,
}

/// VeraCrypt's arguments for a mount (§4.4). With `extras.password`, the
/// last one is `/p` and the caller appends the password.
pub fn mount_args(
    job: &VeraCryptJob,
    volume: &str,
    version: Version,
    extras: &Extras,
) -> Vec<String> {
    let mut args: Vec<String> = ["/v", volume, "/l"].map(String::from).into();
    args.push(job.letter.to_string());
    args.extend(["/q", "/s"].map(String::from));
    if job.read_only {
        args.extend(["/m", "ro"].map(String::from));
    }
    if job.removable {
        args.extend(["/m", "rm"].map(String::from));
    }
    if job.truecrypt && version.has_truecrypt_mode() {
        args.push("/tc".into());
    }
    if let Some(pim) = extras.pim {
        args.extend(["/pim".to_string(), pim.to_string()]);
    }
    if let Some(hash) = &extras.hash {
        args.extend(["/hash".to_string(), hash.clone()]);
    }
    for keyfile in extras
        .keyfile_paths
        .iter()
        .chain(extras.keyfile_pipe.as_ref())
    {
        args.extend(["/k".to_string(), keyfile.clone()]);
    }
    if extras.password {
        args.push("/p".into());
    } else {
        args.extend(["/tryemptypass", "y"].map(String::from));
    }
    args
}

/// `VeraCrypt.exe /d <letter> /q /s`, or every volume without a letter.
pub fn dismount_args(letter: Option<char>) -> Vec<String> {
    let mut args = vec!["/d".to_string()];
    args.extend(letter.map(|l| l.to_string()));
    args.extend(["/q", "/s"].map(String::from));
    args
}

/// A command line as the log shows it (DESIGN §13.4): the password is
/// `***`, and so is the pipe's random name.
pub fn shown(program: &str, args: &[String], extras: &Extras) -> String {
    let mut text = format!("\"{program}\"");
    let mut pim = false;
    for arg in args {
        text.push(' ');
        // The PIM comes from the vault, like the password.
        if std::mem::replace(&mut pim, arg == "/pim") {
            text.push_str("***");
        } else if extras.keyfile_pipe.as_ref() == Some(arg) {
            text.push_str(r"\\.\pipe\LaunchDeck-***");
        } else if arg.contains(' ') {
            text.push('"');
            text.push_str(arg);
            text.push('"');
        } else {
            text.push_str(arg);
        }
    }
    if extras.password {
        text.push_str(" ***");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::MountAction;

    const VOLUME: &str = r"D:\vaults\work.hc";

    fn known() -> Known {
        Known {
            volume: r"d:/Vaults/WORK.hc".into(),
            serial: 0x3F38_7E3D,
        }
    }

    fn job() -> VeraCryptJob {
        VeraCryptJob {
            action: MountAction::Mount,
            volume: Some(VOLUME.into()),
            letter: 'T',
            vault_entry: Some("work".into()),
            truecrypt: false,
            read_only: false,
            removable: false,
            veracrypt_path: None,
        }
    }

    const V1_25_9: Version = Version([1, 25, 9, 0]);

    #[test]
    fn truecrypt_mode_ended_with_1_25() {
        assert!(V1_25_9.has_truecrypt_mode());
        assert!(Version([1, 24, 23, 0]).has_truecrypt_mode());
        assert!(!Version([1, 26, 0, 0]).has_truecrypt_mode());
        assert!(!Version([2, 0, 0, 0]).has_truecrypt_mode());
        assert_eq!(V1_25_9.to_string(), "1.25.9");
    }

    #[test]
    fn another_version_than_the_installed_one_is_refused() {
        let exe = r"E:\vc\VeraCrypt.exe";
        let older = Version([1, 24, 23, 0]);
        assert_eq!(mode(exe, V1_25_9, true, Some(V1_25_9)), Ok(Mode::Installed));
        // The driver's file couldn't be read: nothing to compare.
        assert_eq!(mode(exe, V1_25_9, true, None), Ok(Mode::Installed));
        assert_eq!(mode(exe, older, false, None), Ok(Mode::Portable));
        let refused = mode(exe, older, true, Some(V1_25_9)).expect_err("refused");
        assert!(
            refused.contains("is VeraCrypt 1.24.23, but VeraCrypt 1.25.9 is installed"),
            "{refused}"
        );
    }

    #[test]
    fn a_truecrypt_volume_needs_a_veracrypt_that_has_the_mode() {
        let tc = VeraCryptJob {
            truecrypt: true,
            ..job()
        };
        assert_eq!(truecrypt_refusal(&tc, VOLUME, V1_25_9), None);
        assert_eq!(
            truecrypt_refusal(&job(), VOLUME, Version([1, 26, 24, 0])),
            None
        );
        let why = truecrypt_refusal(&tc, VOLUME, Version([1, 26, 24, 0])).expect("refused");
        assert!(
            why.contains("work.hc") && why.contains("VeraCrypt 1.26.24"),
            "{why}"
        );
    }

    #[test]
    fn a_free_letter_is_mounted() {
        assert_eq!(before('T', &Letter::Free, VOLUME, None, &[]), Before::Mount);
        // Another container at another letter is nobody's business.
        assert_eq!(
            before(
                'T',
                &Letter::Free,
                VOLUME,
                Some(&known()),
                &[('U', Some(7))]
            ),
            Before::Mount
        );
    }

    #[test]
    fn the_remembered_volume_at_the_letter_is_already_mounted() {
        let here = Letter::VeraCrypt {
            serial: Some(0x3F38_7E3D),
        };
        assert_eq!(
            before(
                'T',
                &here,
                VOLUME,
                Some(&known()),
                &[('T', Some(0x3F38_7E3D))]
            ),
            Before::AlreadyMounted
        );
    }

    #[test]
    fn a_veracrypt_volume_it_cant_recognise_is_refused() {
        let other = Letter::VeraCrypt { serial: Some(7) };
        let unread = Letter::VeraCrypt { serial: None };
        for (state, known) in [
            (&other, Some(known())),
            // Nothing remembered: it may or may not be this container.
            (&other, None),
            (&unread, Some(known())),
            (&unread, None),
            // Remembered for another container file.
            (
                &Letter::VeraCrypt {
                    serial: Some(0x3F38_7E3D),
                },
                Some(Known {
                    volume: r"D:\vaults\old.hc".into(),
                    ..known()
                }),
            ),
        ] {
            let Before::Refuse(why) = before('T', state, VOLUME, known.as_ref(), &[]) else {
                panic!("{state:?} with {known:?} wasn't refused");
            };
            assert!(why.contains("T: already holds a VeraCrypt volume"), "{why}");
            assert!(why.contains("work.hc"), "{why}");
        }
    }

    #[test]
    fn a_letter_held_by_something_else_names_it() {
        let state = Letter::Other {
            what: "the volume \"BACKUP\"".into(),
        };
        let Before::Refuse(why) = before('T', &state, VOLUME, Some(&known()), &[]) else {
            panic!("not refused");
        };
        assert_eq!(
            why,
            "Couldn't mount work.hc: the drive letter T: is in use by the volume \"BACKUP\". Choose another letter in the job."
        );
    }

    #[test]
    fn the_container_at_another_letter_is_named() {
        let mounted = [('K', Some(9)), ('U', Some(0x3F38_7E3D))];
        let Before::Refuse(why) = before('T', &Letter::Free, VOLUME, Some(&known()), &mounted)
        else {
            panic!("not refused");
        };
        assert!(
            why.starts_with("work.hc is already mounted at U:, not T:"),
            "{why}"
        );
    }

    #[test]
    fn the_outcome_comes_from_the_letter_not_only_the_exit_code() {
        let there = Letter::VeraCrypt { serial: Some(1) };
        let success = |o: RunOutcome| matches!(o, RunOutcome::Success { summary } if summary == "work.hc mounted at T:");
        assert!(success(after('T', VOLUME, Some(0), &there)));
        assert!(success(after('T', VOLUME, None, &there)));
        for (exit, state, says) in [
            (
                Some(0),
                Letter::Free,
                "reported success but T: didn't appear",
            ),
            (None, Letter::Free, "Was the UAC prompt declined"),
            (Some(1), Letter::Free, "refused work.hc (exit code 1)"),
            // The letter was taken while VeraCrypt ran: still its refusal.
            (
                Some(1),
                Letter::Other {
                    what: "a disk".into(),
                },
                "refused work.hc",
            ),
        ] {
            match after('T', VOLUME, exit, &state) {
                RunOutcome::Failure { retryable, error } => {
                    assert!(!retryable, "{error}");
                    assert!(error.contains(says), "{error}");
                }
                other => panic!("{other:?}"),
            }
        }
        // A non-zero exit with the volume there isn't a success.
        assert!(matches!(
            after('T', VOLUME, Some(1), &there),
            RunOutcome::Failure { .. }
        ));
    }

    #[test]
    fn a_dismount_that_left_the_volume_is_retried() {
        assert!(matches!(
            after_dismount('T', &Letter::Free),
            RunOutcome::Success { summary } if summary == "dismounted T:"
        ));
        assert!(matches!(
            after_dismount('T', &Letter::VeraCrypt { serial: None }),
            RunOutcome::Failure { retryable: true, error } if error.contains("never forces")
        ));
    }

    #[test]
    fn the_command_line_for_a_password() {
        let extras = Extras {
            password: true,
            ..Extras::default()
        };
        let args = mount_args(&job(), VOLUME, V1_25_9, &extras);
        assert_eq!(args, ["/v", VOLUME, "/l", "T", "/q", "/s", "/p"]);
        assert_eq!(
            shown(r"C:\Program Files\VeraCrypt\VeraCrypt.exe", &args, &extras),
            r#""C:\Program Files\VeraCrypt\VeraCrypt.exe" /v D:\vaults\work.hc /l T /q /s /p ***"#
        );
    }

    #[test]
    fn the_command_line_for_a_keyfile_and_every_option() {
        let pipe = r"\\.\pipe\LaunchDeck-0123456789abcdef".to_string();
        let extras = Extras {
            pim: Some(485),
            hash: Some("sha512".into()),
            keyfile_paths: vec![r"E:\keys\a b.key".into()],
            keyfile_pipe: Some(pipe.clone()),
            password: false,
        };
        let job = VeraCryptJob {
            truecrypt: true,
            read_only: true,
            removable: true,
            ..job()
        };
        let args = mount_args(&job, VOLUME, V1_25_9, &extras);
        assert_eq!(
            args,
            [
                "/v",
                VOLUME,
                "/l",
                "T",
                "/q",
                "/s",
                "/m",
                "ro",
                "/m",
                "rm",
                "/tc",
                "/pim",
                "485",
                "/hash",
                "sha512",
                "/k",
                r"E:\keys\a b.key",
                "/k",
                &pipe,
                "/tryemptypass",
                "y"
            ]
        );
        let text = shown("VeraCrypt.exe", &args, &extras);
        assert!(!text.contains("0123456789abcdef"), "{text}");
        assert!(
            text.contains("/pim *** /hash") && !text.contains("485"),
            "{text}"
        );
        assert!(
            text.contains(r#"/k "E:\keys\a b.key" /k \\.\pipe\LaunchDeck-*** /tryemptypass y"#),
            "{text}"
        );
        // `/tc` never reaches a VeraCrypt without TrueCrypt mode.
        let newer = mount_args(&job, VOLUME, Version([1, 26, 24, 0]), &extras);
        assert!(!newer.contains(&"/tc".to_string()));
    }

    #[test]
    fn dismount_names_the_letter_or_none() {
        assert_eq!(dismount_args(Some('T')), ["/d", "T", "/q", "/s"]);
        assert_eq!(dismount_args(None), ["/d", "/q", "/s"]);
    }

    #[test]
    fn a_container_is_named_by_its_file() {
        assert_eq!(volume_name(VOLUME), "work.hc");
        assert_eq!(volume_name("E:/x/y.hc"), "y.hc");
        assert_eq!(volume_name(r"\Device\Harddisk1\Partition2"), "Partition2");
        assert_eq!(volume_name("work.hc"), "work.hc");
    }
}
