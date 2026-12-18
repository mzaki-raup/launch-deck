//! Writes a throwaway vault for checking mount jobs by hand, until
//! `--vault-add` exists (FEAT-0033). Not part of the exe.
//!
//!     cargo run -p launchdeck --example make_test_vault -- <data-dir> [--remember]
//!
//! It makes `<data-dir>\vault\vault.ldv` with two container entries, and
//! never replaces a vault that is there. Everything in it is a
//! `test-password-…` fixture, written below; use it only with test
//! containers.
//!
//! | Entry | Opens a container made with |
//! |---|---|
//! | `test-container` | the password `test-password-app-check-container` |
//! | `test-keyfile-container` | no password and a keyfile of 64 bytes: `test-password-keyfile-` repeated |
//!
//! The master password is `test-password-app-check-master`. With
//! `--remember`, this PC's saved key is written too, so the agent unlocks
//! without asking.

use std::path::Path;

use launchdeck_platform_win::dpapi::{self, ThisPc};
use launchdeck_vault::{Container, Entry, EntryKind, FILE_NAME, KdfParams, Vault};
use secrecy::{SecretSlice, SecretString};

fn container(id: &str, password: Option<&str>, keyfile: Option<Vec<u8>>) -> Entry {
    Entry {
        id: id.into(),
        created: String::new(),
        changed: String::new(),
        notes: None,
        kind: EntryKind::Container(Container {
            volume: None,
            password: password.map(SecretString::from),
            keyfile: keyfile.map(SecretSlice::from),
            keyfile_paths: Vec::new(),
            pim: None,
            hash: None,
        }),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(data_dir) = args.next() else {
        eprintln!("usage: make_test_vault <data-dir> [--remember]");
        std::process::exit(2);
    };
    let remember = args.next().as_deref() == Some("--remember");
    let dir = Path::new(&data_dir).join("vault");
    let path = dir.join(FILE_NAME);
    if path.exists() {
        eprintln!("{} exists; this never replaces a vault", path.display());
        std::process::exit(1);
    }
    std::fs::create_dir_all(&dir).expect("the vault folder");

    let master = SecretString::from("test-password-app-check-master");
    let mut vault = Vault::create(&master, KdfParams::DEFAULT).expect("create");
    let key: Vec<u8> = b"test-password-keyfile-"
        .iter()
        .copied()
        .cycle()
        .take(64)
        .collect();
    for entry in [
        container(
            "test-container",
            Some("test-password-app-check-container"),
            None,
        ),
        container("test-keyfile-container", None, Some(key)),
    ] {
        vault.put(entry).expect("an entry");
    }
    if remember {
        let pc = ThisPc::detect().expect("this PC");
        let wrapped = dpapi::wrap(vault.vault_key(), &pc).expect("wrap");
        std::fs::write(dir.join(pc.file_name()), wrapped).expect("the saved key");
    }
    vault.save(&path).expect("save");
    println!("wrote {}", path.display());
}
