//! docs/specs/vault.md §9. Every test uses the KDF minimum (19 MiB, 1 pass)
//! through the normal checks, temp folders, and `test-password-…` fixtures.

use std::path::Path;

use launchdeck_vault::{
    Container, Credential, Entry, EntryKind, KdfParams, Vault, VaultError, bak_path, tmp_path,
};
use secrecy::{ExposeSecret, SecretSlice, SecretString};

const PASSWORD: &str = "test-password-vault-tests";

fn pw(s: &str) -> SecretString {
    SecretString::from(s.to_string())
}

fn container(id: &str) -> Entry {
    Entry {
        id: id.into(),
        created: String::new(),
        changed: String::new(),
        notes: Some(pw("test-password-in-notes")),
        kind: EntryKind::Container(Container {
            volume: Some(r"{LD_DRIVE}\vaults\test.hc".into()),
            password: Some(pw("test-password-container")),
            keyfile: Some(SecretSlice::from((0..=255u8).collect::<Vec<_>>())),
            keyfile_paths: vec![r"D:\keys\test.key".into()],
            pim: Some(500),
            hash: Some("sha512".into()),
        }),
    }
}

fn token(id: &str) -> Entry {
    Entry {
        id: id.into(),
        created: String::new(),
        changed: String::new(),
        notes: None,
        kind: EntryKind::GenericSecret {
            value: pw("test-password-token"),
        },
    }
}

/// A saved vault with two entries in a temp folder.
fn saved(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("vault.ldv");
    let mut v = Vault::create(&pw(PASSWORD), KdfParams::MINIMUM).expect("create");
    v.put(container("c1")).expect("put");
    v.put(token("t1")).expect("put");
    v.save(&path).expect("save");
    path
}

fn open(path: &Path, password: &str) -> Result<Vault, VaultError> {
    Vault::open(path, &Credential::Password(&pw(password)))
}

/// Opens a copy of the vault with the recovery key, so the original keeps
/// its password (the recovery key always sets a new one, Q18).
fn recover_copy(path: &Path, rk: &SecretString) -> Result<Vault, VaultError> {
    let copy = path.with_file_name("recovered-copy.ldv");
    std::fs::copy(path, &copy).expect("copy");
    Vault::open_with_recovery_key(
        &copy,
        rk,
        &pw("test-password-recovered-copy"),
        KdfParams::MINIMUM,
    )
}

#[test]
fn round_trip_keeps_every_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    assert!(path.is_file(), "the vault landed at {}", path.display());
    let v = open(&path, PASSWORD).expect("opens");
    assert_eq!(v.entries().len(), 2);
    let c = v.entry("c1").expect("c1");
    assert!(
        c.created.ends_with('Z') && c.created.len() == 20,
        "{}",
        c.created
    );
    assert_eq!(
        c.notes.as_ref().map(|n| n.expose_secret()),
        Some("test-password-in-notes")
    );
    let EntryKind::Container(c) = &c.kind else {
        panic!("container")
    };
    assert_eq!(
        c.password.as_ref().map(|p| p.expose_secret()),
        Some("test-password-container")
    );
    let keyfile: Vec<u8> = (0..=255u8).collect();
    assert_eq!(
        c.keyfile.as_ref().map(|k| k.expose_secret().to_vec()),
        Some(keyfile)
    );
    assert_eq!(c.volume.as_deref(), Some(r"{LD_DRIVE}\vaults\test.hc"));
    assert_eq!(c.keyfile_paths, vec![r"D:\keys\test.key".to_string()]);
    assert_eq!((c.pim, c.hash.as_deref()), (Some(500), Some("sha512")));
    let EntryKind::GenericSecret { value } = &v.entry("t1").expect("t1").kind else {
        panic!("token")
    };
    assert_eq!(value.expose_secret(), "test-password-token");
    assert_eq!(v.kdf(), KdfParams::MINIMUM);
}

#[test]
fn the_file_holds_no_secret_in_clear() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    v.put(container("entry-id-leak-check")).expect("put");
    v.save(&path).expect("save");
    let bytes = std::fs::read(&path).expect("read");
    // Markers of 6 bytes or more only: a 2-byte string turns up by chance in
    // a kilobyte of ciphertext about 1.5 % of the time (docs/GOTCHAS.md).
    for secret in ["test-password", "sha512", "entry-id-leak-check", "LD_DRIVE"] {
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "a value is readable in the file"
        );
    }
}

#[test]
fn a_wrong_password_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    assert!(matches!(
        open(&path, "test-password-wrong"),
        Err(VaultError::WrongPassword)
    ));
}

#[test]
fn every_flipped_byte_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let good = std::fs::read(&path).expect("read");
    let flipped_path = dir.path().join("flipped.ldv");
    // Every header byte, and the first, a middle and the last body byte.
    let positions: Vec<usize> = (0..208)
        .chain([208, good.len() / 2 + 104, good.len() - 1])
        .collect();
    for at in positions {
        let mut bad = good.clone();
        bad[at] ^= 1;
        std::fs::write(&flipped_path, &bad).expect("write");
        assert!(
            open(&flipped_path, PASSWORD).is_err(),
            "byte {at} flipped still opens"
        );
    }
}

#[test]
fn a_tampered_body_is_damaged_and_names_the_backup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    // A second save leaves the first as .bak.
    let mut v = open(&path, PASSWORD).expect("opens");
    v.save(&path).expect("save");
    let mut bytes = std::fs::read(&path).expect("read");
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, &bytes).expect("write");
    let err = open(&path, PASSWORD).expect_err("damaged");
    let message = err.to_string();
    assert!(
        matches!(
            err,
            VaultError::DamagedWithBackup {
                backup: Some(_),
                ..
            }
        ),
        "{message}"
    );
    assert!(message.contains("vault.ldv.bak"), "{message}");
    assert!(
        bak_path(&path).is_file() && path.is_file(),
        "nothing was deleted"
    );
    assert!(Vault::open(&bak_path(&path), &Credential::Password(&pw(PASSWORD))).is_ok());
}

#[test]
fn every_save_uses_a_fresh_body_nonce_and_keeps_a_backup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let first = std::fs::read(&path).expect("read");
    let mut v = open(&path, PASSWORD).expect("opens");
    v.save(&path).expect("save");
    let second = std::fs::read(&path).expect("read");
    assert_ne!(first[184..208], second[184..208], "body nonce reused");
    // No password or recovery change: both wraps are copied byte for byte.
    assert_eq!(first[0..184], second[0..184]);
    assert_eq!(std::fs::read(bak_path(&path)).expect("bak"), first);
    assert!(!tmp_path(&path).exists());
}

#[test]
fn changing_the_password_keeps_the_recovery_key_and_the_entries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    let rk = v.set_recovery_key().expect("recovery key");
    let rk = pw(rk.shown());
    v.save(&path).expect("save");
    assert!(matches!(
        v.change_password(
            &pw("test-password-not-the-old-one"),
            &pw("x"),
            KdfParams::MINIMUM
        ),
        Err(VaultError::WrongPassword)
    ));
    v.change_password(&pw(PASSWORD), &pw("test-password-new"), KdfParams::MINIMUM)
        .expect("change");
    v.save(&path).expect("save");
    assert!(matches!(
        open(&path, PASSWORD),
        Err(VaultError::WrongPassword)
    ));
    assert_eq!(
        open(&path, "test-password-new")
            .expect("new")
            .entries()
            .len(),
        2
    );
    let by_rk = recover_copy(&path, &rk).expect("recovery key");
    assert_eq!(by_rk.entries().len(), 2);
}

#[test]
fn adding_a_recovery_key_after_a_key_only_unlock_keeps_the_password() {
    // The DPAPI path: no password, so no password KEK, is ever derived.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let key = open(&path, PASSWORD).expect("opens").vault_key().clone();
    let mut v = Vault::open(&path, &Credential::VaultKey(&key)).expect("key only");
    let rk = v.set_recovery_key().expect("recovery key");
    v.save(&path).expect("save");
    drop(v);
    assert_eq!(
        open(&path, PASSWORD)
            .expect("password still opens")
            .entries()
            .len(),
        2
    );
    assert!(recover_copy(&path, &pw(rk.shown())).is_ok());
    let mut v = open(&path, PASSWORD).expect("opens");
    v.remove_recovery_key();
    v.save(&path).expect("save");
    assert!(matches!(
        recover_copy(&path, &pw(rk.shown())),
        Err(VaultError::NoRecoveryKey)
    ));
    assert!(open(&path, PASSWORD).is_ok());
}

#[test]
fn a_wrong_vault_key_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let wrong = zeroize::Zeroizing::new([9u8; 32]);
    assert!(matches!(
        Vault::open(&path, &Credential::VaultKey(&wrong)),
        Err(VaultError::KeyDoesNotOpen)
    ));
}

#[test]
fn the_recovery_key_forces_a_new_master_password() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    let rk = pw(v.set_recovery_key().expect("rk").shown());
    v.save(&path).expect("save");
    let typed = pw(&rk.expose_secret().to_lowercase().replace('-', " "));
    assert!(matches!(
        recover_copy(&path, &pw("0000-0000")),
        Err(VaultError::WrongRecoveryKey)
    ));
    let v = Vault::open_with_recovery_key(
        &path,
        &typed,
        &pw("test-password-after-recovery"),
        KdfParams::MINIMUM,
    )
    .expect("recovered");
    assert_eq!(v.entries().len(), 2);
    assert!(matches!(
        open(&path, PASSWORD),
        Err(VaultError::WrongPassword)
    ));
    assert!(open(&path, "test-password-after-recovery").is_ok());
    assert!(
        recover_copy(&path, &rk).is_ok(),
        "the recovery key still works"
    );
}

#[test]
fn a_failed_password_change_leaves_the_vault_as_it_was() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    let out_of_bounds = KdfParams {
        memory_kib: 8 * 1024,
        passes: 1,
        lanes: 1,
    };
    assert!(matches!(
        v.change_password(&pw(PASSWORD), &pw("test-password-new"), out_of_bounds),
        Err(VaultError::Kdf(_))
    ));
    assert_eq!(v.kdf(), KdfParams::MINIMUM);
    v.put(token("t2")).expect("put");
    v.save(&path).expect("save");
    v.save(&path).expect("a second save replaces the .bak too");
    assert_eq!(
        open(&path, PASSWORD)
            .expect("the old password still opens")
            .entries()
            .len(),
        3
    );
}

#[test]
fn a_crash_mid_password_change_opens_with_the_old_password_from_bak() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    v.change_password(&pw(PASSWORD), &pw("test-password-new"), KdfParams::MINIMUM)
        .expect("change");
    // Steps 1 and 2 of the save, then the crash.
    std::fs::write(tmp_path(&path), v.to_bytes().expect("bytes")).expect("tmp");
    std::fs::rename(&path, bak_path(&path)).expect("to bak");
    let v = open(&path, PASSWORD).expect("the old password opens the .bak");
    assert_eq!(v.entries().len(), 2);
    assert!(
        path.is_file() && bak_path(&path).is_file(),
        "the .bak is copied, not moved"
    );
}

#[test]
fn a_crash_after_the_old_file_moved_recovers_from_tmp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens");
    v.put(token("t2")).expect("put");
    // Step 1 and 2 of a save, then the crash.
    std::fs::write(tmp_path(&path), v.to_bytes().expect("bytes")).expect("tmp");
    std::fs::rename(&path, bak_path(&path)).expect("to bak");
    assert!(!path.exists());
    let v = open(&path, PASSWORD).expect("recovers");
    assert_eq!(v.entries().len(), 3, "the newer .tmp won");
    assert!(path.is_file(), "saved back as vault.ldv");
}

#[test]
fn a_crash_mid_write_recovers_from_bak() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let good = std::fs::read(&path).expect("read");
    std::fs::rename(&path, bak_path(&path)).expect("to bak");
    std::fs::write(tmp_path(&path), &good[..good.len() / 2]).expect("half a tmp");
    let v = open(&path, PASSWORD).expect("recovers");
    assert_eq!(v.entries().len(), 2);
    assert!(path.is_file());
    assert!(bak_path(&path).is_file(), "the .bak is never deleted");
}

#[test]
fn a_crash_before_the_rename_leaves_the_old_vault() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    std::fs::write(tmp_path(&path), b"half").expect("tmp");
    assert_eq!(open(&path, PASSWORD).expect("opens").entries().len(), 2);
}

#[test]
fn no_vault_at_all_is_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = open(&dir.path().join("vault.ldv"), PASSWORD).expect_err("none");
    assert!(matches!(err, VaultError::Missing { .. }), "{err}");
}

#[test]
fn headers_are_checked_before_the_kdf_runs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let good = std::fs::read(&path).expect("read");
    let case = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut b = good.clone();
        edit(&mut b);
        let p = dir.path().join("case.ldv");
        std::fs::write(&p, &b).expect("write");
        let started = std::time::Instant::now();
        let err = open(&p, PASSWORD).expect_err("refused");
        (err, started.elapsed())
    };
    for (memory, passes, lanes) in [
        (1024 * 1024 + 1, 1, 1),
        (19 * 1024 - 1, 1, 1),
        (19 * 1024, 11, 1),
        (19 * 1024, 1, 5),
        (u32::MAX, 1, 1),
    ] {
        let (err, took) = case(&|b| {
            b[12..16].copy_from_slice(&u32::to_le_bytes(memory));
            b[16..20].copy_from_slice(&u32::to_le_bytes(passes));
            b[20..24].copy_from_slice(&u32::to_le_bytes(lanes));
        });
        assert!(matches!(err, VaultError::Malformed { .. }), "{err}");
        assert!(took.as_millis() < 500, "the KDF ran for {memory} KiB");
    }
    let (err, _) = case(&|b| b[0] = b'X');
    assert!(matches!(err, VaultError::NotAVault { .. }), "{err}");
    let (err, _) = case(&|b| b[8..10].copy_from_slice(&2u16.to_le_bytes()));
    assert!(matches!(err, VaultError::TooNew { found: 2, .. }), "{err}");
    let (err, _) = case(&|b| b[11] = 0x80);
    assert!(matches!(err, VaultError::Malformed { .. }), "{err}");
    let (err, _) = case(&|b| b.truncate(220));
    assert!(matches!(err, VaultError::Malformed { .. }), "{err}");
    let (err, _) = case(&|b| b.resize(16 * 1024 * 1024 + 1, 0));
    assert!(matches!(err, VaultError::Malformed { .. }), "{err}");
}

#[test]
fn creating_with_parameters_outside_the_bounds_is_refused() {
    let tiny = KdfParams {
        memory_kib: 8 * 1024,
        passes: 1,
        lanes: 1,
    };
    assert!(matches!(
        Vault::create(&pw(PASSWORD), tiny),
        Err(VaultError::Kdf(_))
    ));
    assert_eq!(KdfParams::DEFAULT.check(), Ok(()));
}

#[test]
fn entry_rules_and_messages_carry_no_value() {
    let mut v = Vault::create(&pw(PASSWORD), KdfParams::MINIMUM).expect("create");
    let mut empty = container("c-empty");
    if let EntryKind::Container(c) = &mut empty.kind {
        c.password = None;
        c.keyfile = None;
    }
    let err = v.put(empty).expect_err("needs a secret");
    assert!(err.to_string().contains("c-empty"), "{err}");
    let mut big = container("c-big");
    if let EntryKind::Container(c) = &mut big.kind {
        c.keyfile = Some(SecretSlice::from(vec![
            0u8;
            launchdeck_vault::MAX_KEYFILE + 1
        ]));
    }
    assert!(v.put(big).is_err());
    v.put(container("c1")).expect("put");
    let before = v.entry("c1").expect("c1").created.clone();
    v.put(container("c1")).expect("replace");
    assert_eq!(v.entries().len(), 1);
    assert_eq!(
        v.entry("c1").expect("c1").created,
        before,
        "created is kept"
    );
    assert!(v.remove("c1"));
    assert!(!v.remove("c1"));
    let shown = format!("{v:?} {:?}", container("c2"));
    assert!(!shown.contains("test-password"), "{shown}");
}

#[test]
fn remembered_pcs_round_trip_and_bodies_without_them_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = saved(dir.path());
    let mut v = open(&path, PASSWORD).expect("opens a body without the list");
    assert!(v.remembered_pcs().is_empty());
    v.remember_pc("TEST-PC-1");
    v.remember_pc("TEST-PC-2");
    v.remember_pc("TEST-PC-1");
    v.save(&path).expect("save");
    let mut v = open(&path, PASSWORD).expect("opens a body with the list");
    let names: Vec<_> = v.remembered_pcs().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["TEST-PC-1", "TEST-PC-2"]);
    assert!(v.forget_pc("TEST-PC-1"));
    assert!(!v.forget_pc("TEST-PC-1"));
    v.save(&path).expect("save");
    assert_eq!(
        open(&path, PASSWORD).expect("opens").remembered_pcs().len(),
        1
    );
}

#[test]
fn the_committed_format_1_fixture_still_opens() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format1.ldv");
    let bytes = std::fs::read(&path).expect("the fixture is committed");
    let v = Vault::from_bytes(
        &bytes,
        &Credential::Password(&pw("test-password-fixture-format1")),
        "format1.ldv",
    )
    .expect("format 1 still opens");
    assert_eq!(v.kdf(), KdfParams::MINIMUM);
    let EntryKind::Container(c) = &v.entry("fixture-container").expect("container").kind else {
        panic!("container")
    };
    assert_eq!(
        c.password.as_ref().map(|p| p.expose_secret()),
        Some("test-password-fixture-container")
    );
    assert_eq!(
        c.keyfile.as_ref().map(|k| k.expose_secret().to_vec()),
        Some(vec![1, 2, 3, 4, 5])
    );
    assert_eq!(c.pim, Some(485));
    let EntryKind::GenericSecret { value } = &v.entry("fixture-token").expect("token").kind else {
        panic!("token")
    };
    assert_eq!(value.expose_secret(), "test-password-fixture-token");
}
