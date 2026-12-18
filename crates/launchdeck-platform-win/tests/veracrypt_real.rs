//! The real VeraCrypt, with containers these tests make themselves
//! (docs/specs/mounts.md; ADR-023, ADR-024). They pin down what Launch Deck
//! relies on: VeraCrypt's exit codes, what a drive letter shows, and that
//! it reads a keyfile from the one-time pipe.
//!
//! `cargo test` doesn't run them: they need an installed VeraCrypt and a
//! free `T:` and `U:`. On a PC that has both:
//!
//! ```text
//! cargo test -p launchdeck-platform-win --test veracrypt_real -- --ignored
//! ```
//!
//! They mount only the containers they created, only at `T:` and `U:`, and
//! stop at once if either letter is in use or any VeraCrypt volume is
//! mounted. Passwords are `test-password-…`
//! fixtures.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use launchdeck_platform_win::child::{self, ChildEnd, ChildSpec};
use launchdeck_platform_win::keypipe::{KeyPipe, Served};
use launchdeck_platform_win::veracrypt::{self, LetterInfo};
use secrecy::{SecretSlice, SecretString};

/// One test at a time: they share two drive letters.
static LETTERS: Mutex<()> = Mutex::new(());

const PASSWORD: &str = "test-password-vc-container";

struct Bench {
    exe: PathBuf,
    /// Letters this bench mounted, to dismount when it ends.
    mounted: Vec<char>,
    dir: tempfile::TempDir,
    _letters: MutexGuard<'static, ()>,
}

impl Bench {
    fn new() -> Self {
        let letters = LETTERS.lock().unwrap_or_else(|e| e.into_inner());
        let exe = veracrypt::installed_exe().expect("VeraCrypt is installed");
        assert!(veracrypt::driver_installed(), "VeraCrypt's driver service");
        assert!(
            veracrypt::volumes().is_empty(),
            "a VeraCrypt volume is mounted; these tests run \"dismount all\" and won't go near it"
        );
        for letter in ['T', 'U'] {
            assert_eq!(
                veracrypt::letter(letter),
                LetterInfo::Free,
                "{letter}: is in use; these tests use only a free T: and U:"
            );
        }
        Self {
            exe,
            mounted: Vec::new(),
            dir: tempfile::tempdir().expect("temp dir"),
            _letters: letters,
        }
    }

    fn run(&self, mut spec: ChildSpec) -> (ChildEnd, Duration) {
        spec.timeout = Some(Duration::from_secs(120));
        let started = Instant::now();
        let out = child::run(&spec).expect("VeraCrypt starts");
        (out.end, started.elapsed())
    }

    /// A new 10 MB container, with a password, a keyfile, or both.
    fn create(&self, name: &str, password: &str, keyfile: Option<&Path>) -> PathBuf {
        let file = self.dir.path().join(name);
        let mut spec = ChildSpec::new(self.exe.with_file_name("VeraCrypt Format.exe"));
        spec.args = ["/create".as_ref(), file.as_os_str()]
            .into_iter()
            .chain(
                ["/size", "10M", "/encryption", "AES", "/hash", "sha512"]
                    .into_iter()
                    .chain(["/filesystem", "FAT", "/silent"])
                    .map(AsRef::as_ref),
            )
            .map(Into::into)
            .collect();
        if let Some(keyfile) = keyfile {
            spec.args.extend(["/keyfile".into(), keyfile.into()]);
        }
        spec.args.push("/password".into());
        spec.secret_args = vec![SecretString::from(password)];
        let (end, _) = self.run(spec);
        assert_eq!(end, ChildEnd::Exited(0), "creating {name}");
        assert!(file.is_file());
        file
    }

    fn veracrypt(&self, args: &[&str]) -> ChildSpec {
        let mut spec = ChildSpec::new(&self.exe);
        spec.args = args.iter().map(Into::into).collect();
        spec
    }

    /// `/v <file> /l <letter> /q /s` and `more`, then `/p <password>` if
    /// there is one.
    fn mount(
        &mut self,
        file: &Path,
        letter: char,
        more: &[&str],
        password: Option<&str>,
    ) -> ChildEnd {
        let letter_text = letter.to_string();
        let file_text = file.display().to_string();
        let mut args = vec![
            "/v",
            file_text.as_str(),
            "/l",
            letter_text.as_str(),
            "/q",
            "/s",
        ];
        args.extend(more);
        if password.is_some() {
            args.push("/p");
        }
        let was = veracrypt::letter(letter);
        let mut spec = self.veracrypt(&args);
        spec.secret_args = password.map(SecretString::from).into_iter().collect();
        let (end, took) = self.run(spec);
        eprintln!(
            "mount {} at {letter}: {end:?} in {took:.1?}",
            file_text.rsplit('\\').next().unwrap_or("")
        );
        if was == LetterInfo::Free && is_veracrypt(letter) {
            self.mounted.push(letter);
        }
        end
    }

    fn dismount(&mut self, letter: char) -> ChildEnd {
        let (end, took) = self.run(self.veracrypt(&["/d", &letter.to_string(), "/q", "/s"]));
        eprintln!("dismount {letter}: {end:?} in {took:.1?}");
        if !is_veracrypt(letter) {
            self.mounted.retain(|l| *l != letter);
        }
        end
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        // Before the folder goes: only what this bench mounted.
        for letter in std::mem::take(&mut self.mounted) {
            if is_veracrypt(letter) {
                self.dismount(letter);
            }
        }
    }
}

fn is_veracrypt(letter: char) -> bool {
    matches!(veracrypt::letter(letter), LetterInfo::VeraCrypt { .. })
}

#[test]
#[ignore = "needs installed VeraCrypt and a free T: and U:"]
fn the_exit_codes_and_letters_launch_deck_relies_on() {
    let mut bench = Bench::new();
    let version = veracrypt::file_version(&bench.exe).expect("VeraCrypt's version");
    eprintln!(
        "VeraCrypt {version:?}, driver {:?}",
        veracrypt::driver_version()
    );
    assert_eq!(veracrypt::driver_version(), Some(version));
    let one = bench.create("one.hc", PASSWORD, None);
    let two = bench.create("two.hc", PASSWORD, None);

    // A mount: exit 0, and the letter is a VeraCrypt volume with a serial.
    assert_eq!(
        bench.mount(&one, 'T', &[], Some(PASSWORD)),
        ChildEnd::Exited(0)
    );
    let LetterInfo::VeraCrypt {
        serial: Some(serial),
    } = veracrypt::letter('T')
    else {
        panic!("T: is {:?}", veracrypt::letter('T'));
    };
    assert_eq!(veracrypt::volumes(), [('T', Some(serial))]);

    // The same file at another letter: exit 0, and nothing new.
    assert_eq!(
        bench.mount(&one, 'U', &[], Some(PASSWORD)),
        ChildEnd::Exited(0)
    );
    assert_eq!(veracrypt::letter('U'), LetterInfo::Free);

    // A taken letter, a wrong password and a missing file: exit 1.
    assert_eq!(
        bench.mount(&two, 'T', &[], Some(PASSWORD)),
        ChildEnd::Exited(1)
    );
    assert_eq!(
        bench.mount(&two, 'U', &[], Some("test-password-vc-wrong")),
        ChildEnd::Exited(1)
    );
    assert_eq!(veracrypt::letter('U'), LetterInfo::Free);
    let missing = bench.dir.path().join("missing.hc");
    assert_eq!(
        bench.mount(&missing, 'U', &[], Some(PASSWORD)),
        ChildEnd::Exited(1)
    );

    // A file open on the volume: the dismount is refused and nothing hangs.
    let held = std::fs::File::create(r"T:\held.txt").expect("a file on the test volume");
    assert_eq!(bench.dismount('T'), ChildEnd::Exited(1));
    assert!(is_veracrypt('T'));
    // "Dismount all" leaves the busy one and takes the other.
    assert_eq!(
        bench.mount(&two, 'U', &[], Some(PASSWORD)),
        ChildEnd::Exited(0)
    );
    let mounted = veracrypt::volumes();
    assert!(
        mounted.iter().all(|(l, _)| ['T', 'U'].contains(l)),
        "a VeraCrypt volume that isn't the test's is mounted: {mounted:?}"
    );
    let (end, _) = bench.run(bench.veracrypt(&["/d", "/q", "/s"]));
    assert_eq!(end, ChildEnd::Exited(1));
    assert!(is_veracrypt('T'));
    assert_eq!(veracrypt::letter('U'), LetterInfo::Free);
    drop(held);

    // Mounted again, the volume has the serial it had.
    assert_eq!(bench.dismount('T'), ChildEnd::Exited(0));
    assert_eq!(veracrypt::letter('T'), LetterInfo::Free);
    assert_eq!(
        bench.mount(&one, 'U', &[], Some(PASSWORD)),
        ChildEnd::Exited(0)
    );
    assert_eq!(
        veracrypt::letter('U'),
        LetterInfo::VeraCrypt {
            serial: Some(serial)
        }
    );
    // Dismounting a letter that holds nothing is an error to VeraCrypt.
    assert_eq!(bench.dismount('T'), ChildEnd::Exited(1));
    assert_eq!(bench.dismount('U'), ChildEnd::Exited(0));
    assert!(veracrypt::volumes().is_empty());
}

#[test]
#[ignore = "needs installed VeraCrypt and a free T: and U:"]
fn veracrypt_reads_a_keyfile_from_the_pipe_and_from_nowhere_else() {
    let mut bench = Bench::new();
    // Not a real key: 64 bytes of an obvious fixture.
    let key: Vec<u8> = b"test-password-keyfile-"
        .iter()
        .copied()
        .cycle()
        .take(64)
        .collect();
    let on_disk = bench.dir.path().join("only-for-creating.key");
    std::fs::write(&on_disk, &key).expect("writes");
    let file = bench.create("keyed.hc", "", Some(&on_disk));
    // From here the key exists only in memory.
    std::fs::remove_file(&on_disk).expect("removes");

    let pipe = Arc::new(KeyPipe::serve(SecretSlice::from(key.clone())).expect("a pipe"));
    let mut spec = bench.veracrypt(&[
        "/v",
        &file.display().to_string(),
        "/l",
        "U",
        "/q",
        "/s",
        "/k",
        pipe.path(),
        "/tryemptypass",
        "y",
    ]);
    let expecting = Arc::clone(&pipe);
    spec.on_start = Some(Box::new(move |pid| expecting.expect(pid)));
    let (end, took) = bench.run(spec);
    eprintln!("mount by pipe: {end:?} in {took:.1?}");
    if is_veracrypt('U') {
        bench.mounted.push('U');
    }
    let served = Arc::into_inner(pipe).expect("the only owner").finish();
    assert_eq!(end, ChildEnd::Exited(0));
    assert!(is_veracrypt('U'), "U: is {:?}", veracrypt::letter('U'));
    assert_eq!(
        served,
        Served {
            served: true,
            refused: 0
        }
    );
    assert_eq!(bench.dismount('U'), ChildEnd::Exited(0));

    // Another key doesn't open it, and neither does none.
    let wrong = bench.dir.path().join("wrong.key");
    std::fs::write(&wrong, b"test-password-keyfile-wrong").expect("writes");
    let wrong = wrong.display().to_string();
    for keyfile in [
        &["/k", wrong.as_str(), "/tryemptypass", "y"][..],
        &["/tryemptypass", "y"],
    ] {
        assert_eq!(bench.mount(&file, 'U', keyfile, None), ChildEnd::Exited(1));
        assert_eq!(veracrypt::letter('U'), LetterInfo::Free);
    }
}

#[test]
#[ignore = "needs installed VeraCrypt and a free T: and U:"]
fn a_password_with_a_space_a_quote_and_a_backslash_reaches_veracrypt_whole() {
    let mut bench = Bench::new();
    // The same quoting creates and mounts, so this shows the two agree and
    // that nothing is cut at the space; the parts are also tried alone.
    let password = r#"test-password-vc two "words" end\"#;
    let file = bench.create("spaced.hc", password, None);
    for part in ["test-password-vc", r#"test-password-vc two "words" end"#] {
        assert_eq!(
            bench.mount(&file, 'T', &[], Some(part)),
            ChildEnd::Exited(1)
        );
    }
    assert_eq!(
        bench.mount(&file, 'T', &[], Some(password)),
        ChildEnd::Exited(0)
    );
    assert!(is_veracrypt('T'));
    assert_eq!(bench.dismount('T'), ChildEnd::Exited(0));
}
