//! Writes `tests/fixtures/format1.ldv`, the committed vault that pins format 1
//! (docs/specs/vault.md §9). Run once; the test opens the committed bytes.
//!
//!     cargo run -p launchdeck-vault --example make_fixture

use launchdeck_vault::{Container, Entry, EntryKind, KdfParams, Vault};
use secrecy::{SecretSlice, SecretString};

fn main() {
    let password = SecretString::from("test-password-fixture-format1");
    let mut vault = Vault::create(&password, KdfParams::MINIMUM).expect("create");
    vault
        .put(Entry {
            id: "fixture-container".into(),
            created: String::new(),
            changed: String::new(),
            notes: Some(SecretString::from("test-notes-fixture")),
            kind: EntryKind::Container(Container {
                volume: Some(r"{LD_DRIVE}\vaults\fixture.hc".into()),
                password: Some(SecretString::from("test-password-fixture-container")),
                keyfile: Some(SecretSlice::from(vec![1u8, 2, 3, 4, 5])),
                keyfile_paths: vec![r"{LD_DRIVE}\keys\fixture.key".into()],
                pim: Some(485),
                hash: Some("sha512".into()),
            }),
        })
        .expect("container");
    vault
        .put(Entry {
            id: "fixture-token".into(),
            created: String::new(),
            changed: String::new(),
            notes: None,
            kind: EntryKind::GenericSecret {
                value: SecretString::from("test-password-fixture-token"),
            },
        })
        .expect("token");
    let bytes = vault.to_bytes().expect("bytes");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format1.ldv");
    std::fs::write(&out, bytes).expect("write");
    println!("wrote {}", out.display());
}
