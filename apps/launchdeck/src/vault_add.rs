//! Adding a vault entry from the add window (`--vault-add`, FEAT-0033,
//! docs/specs/vault.md §3).
//!
//! [`prepare`] checks the fields on the UI thread and touches no file. The
//! rest, [`add_entry`], runs on the vault worker: it reads the keyfile, checks
//! the id against the vault as it is then, and saves. No message here holds a
//! secret; a path the user chose may appear in one.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use launchdeck_platform_win::tray::shorten_middle;
use launchdeck_platform_win::vault_window::{NewEntry, NewEntryKind};
use launchdeck_vault::{Container, Entry, EntryKind, MAX_KEYFILE, Vault};
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret, SecretSlice, SecretString};

/// The most of a path a message shows.
const SHOWN_PATH_MAX: usize = 48;

/// Why an entry wasn't added: the add window's status line. No secret.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    /// The two passwords didn't match: clear them for typing again.
    pub clear_passwords: bool,
}

impl Problem {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            clear_passwords: false,
        }
    }
}

/// The fields, checked. No `Debug`: it holds secrets.
pub struct Prepared {
    id: String,
    notes: Option<SecretString>,
    kind: PreparedKind,
}

enum PreparedKind {
    Container {
        volume: Option<String>,
        password: Option<SecretString>,
        keyfile: Option<PathBuf>,
        pim: Option<u32>,
        hash: Option<&'static str>,
    },
    GenericSecret {
        value: SecretString,
    },
}

impl Prepared {
    pub fn id(&self) -> &str {
        &self.id
    }
}

fn present(secret: SecretString) -> Option<SecretString> {
    (!secret.expose_secret().is_empty()).then_some(secret)
}

/// Checks what was typed, before anything is read or saved.
pub fn prepare(entry: NewEntry) -> Result<Prepared, Problem> {
    let NewEntry { id, notes, kind } = entry;
    if id.is_empty() {
        return Err(Problem::new("Type an id: a job names the entry by it."));
    }
    let kind = match kind {
        NewEntryKind::Container {
            volume,
            password,
            confirm,
            keyfile,
            pim,
            hash,
        } => {
            if password.expose_secret() != confirm.expose_secret() {
                return Err(Problem {
                    text: "The two passwords don't match. Type them again.".into(),
                    clear_passwords: true,
                });
            }
            drop(confirm);
            let password = present(password);
            if password.is_none() && keyfile.is_empty() {
                return Err(Problem::new(
                    "Give the container a password, a keyfile or both.",
                ));
            }
            let pim = if pim.is_empty() {
                None
            } else {
                match pim.parse::<u32>() {
                    Ok(n) if n > 0 => Some(n),
                    _ => {
                        return Err(Problem::new(
                            "The PIM is a whole number from 1 up. Leave it empty for VeraCrypt's default.",
                        ));
                    }
                }
            };
            PreparedKind::Container {
                volume: (!volume.is_empty()).then_some(volume),
                password,
                keyfile: (!keyfile.is_empty()).then(|| PathBuf::from(keyfile)),
                pim,
                hash,
            }
        }
        NewEntryKind::GenericSecret { value } => match present(value) {
            Some(value) => PreparedKind::GenericSecret { value },
            None => return Err(Problem::new("Type the secret's value.")),
        },
    };
    Ok(Prepared {
        id,
        notes: present(notes),
        kind,
    })
}

/// Reads a keyfile whole, refusing one over [`MAX_KEYFILE`]. One read, so the
/// size can't change between a check and the read.
pub fn read_keyfile(path: &Path) -> Result<SecretSlice<u8>, Problem> {
    // Cut in the middle, so the status line shows the reason (ui.md).
    let shown = shorten_middle(&path.display().to_string(), SHOWN_PATH_MAX);
    // Only a plain file: a pipe or a device could block the worker, which
    // holds the vault meanwhile.
    let is_file = std::fs::metadata(path).map(|m| m.is_file());
    if matches!(is_file, Ok(false)) {
        return Err(Problem::new(format!(
            "The keyfile {shown} isn't a file. Choose a file."
        )));
    }
    // Room for the most `take` reads, so the buffer never grows: growing
    // would free a copy of the key without wiping it.
    let mut buf = Zeroizing::new(Vec::with_capacity(MAX_KEYFILE + 1));
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_KEYFILE as u64 + 1).read_to_end(&mut buf))
        .map_err(|e| {
            Problem::new(format!(
                "Couldn't read the keyfile {shown}: {e}. Choose it again."
            ))
        })?;
    if buf.len() > MAX_KEYFILE {
        return Err(Problem::new(format!(
            "The keyfile {shown} is over 1 MiB, and VeraCrypt reads only the first 1 MiB. Choose a smaller keyfile."
        )));
    }
    // Sized exactly, so becoming a boxed slice doesn't reallocate and leave a
    // copy behind; `buf` is wiped when it drops.
    let mut exact = Vec::with_capacity(buf.len());
    exact.extend_from_slice(&buf);
    Ok(SecretSlice::from(exact))
}

/// Adds the entry and saves the vault, on the vault worker. An id already in
/// use is refused (changing an entry comes with M3's Vault page). A failed
/// save takes the entry out again, so memory matches the file.
pub fn add_entry(vault: &mut Vault, prepared: Prepared, path: &Path) -> Result<(), Problem> {
    let Prepared { id, notes, kind } = prepared;
    if vault.entry(&id).is_some() {
        return Err(Problem::new(format!(
            "The id '{id}' is already used by an entry. Choose another id; changing an entry comes with the Vault page."
        )));
    }
    let kind = match kind {
        PreparedKind::Container {
            volume,
            password,
            keyfile,
            pim,
            hash,
        } => EntryKind::Container(Container {
            volume,
            password,
            keyfile: keyfile.as_deref().map(read_keyfile).transpose()?,
            keyfile_paths: Vec::new(),
            pim,
            hash: hash.map(String::from),
        }),
        PreparedKind::GenericSecret { value } => EntryKind::GenericSecret { value },
    };
    let entry = Entry {
        id: id.clone(),
        created: String::new(),
        changed: String::new(),
        notes,
        kind,
    };
    vault
        .put(entry)
        .map_err(|e| Problem::new(format!("The entry wasn't added: {e}.")))?;
    if let Err(e) = vault.save(path) {
        vault.remove(&id);
        return Err(Problem::new(format!(
            "Couldn't save the vault, so the entry wasn't added: {e}."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use launchdeck_vault::KdfParams;

    const PASSWORD: &str = "test-password-vault-add";

    fn secret(s: &str) -> SecretString {
        SecretString::from(s.to_string())
    }

    fn container(id: &str, password: &str, confirm: &str, keyfile: &str, pim: &str) -> NewEntry {
        NewEntry {
            id: id.into(),
            notes: secret(""),
            kind: NewEntryKind::Container {
                volume: r"T:\test.hc".into(),
                password: secret(password),
                confirm: secret(confirm),
                keyfile: keyfile.into(),
                pim: pim.into(),
                hash: Some("sha512"),
            },
        }
    }

    fn generic(id: &str, value: &str) -> NewEntry {
        NewEntry {
            id: id.into(),
            notes: secret("test-notes"),
            kind: NewEntryKind::GenericSecret {
                value: secret(value),
            },
        }
    }

    fn problem(entry: NewEntry) -> Problem {
        match prepare(entry) {
            Ok(_) => panic!("refused"),
            Err(p) => p,
        }
    }

    fn new_vault(dir: &Path) -> (Vault, PathBuf) {
        let vault = Vault::create(
            &secret("test-password-vault-add-master"),
            KdfParams::MINIMUM,
        )
        .expect("vault");
        (vault, dir.join("vault.ldv"))
    }

    #[test]
    fn what_was_typed_is_checked_before_anything_is_read() {
        assert!(prepare(container("work", PASSWORD, PASSWORD, "", "")).is_ok());
        assert!(prepare(container("work", "", "", r"T:\key", "")).is_ok());
        assert!(prepare(generic("token", "test-password-token")).is_ok());

        let mismatch = problem(container("work", PASSWORD, "test-password-other", "", ""));
        assert!(mismatch.clear_passwords);
        assert!(mismatch.text.contains("don't match"), "{}", mismatch.text);

        let cases = [
            (container("", PASSWORD, PASSWORD, "", ""), "Type an id"),
            (
                container("work", "", "", "", ""),
                "a password, a keyfile or both",
            ),
            (container("work", PASSWORD, PASSWORD, "", "0"), "The PIM"),
            (
                container("work", PASSWORD, PASSWORD, "", "99999999999"),
                "The PIM",
            ),
            (generic("token", ""), "value"),
        ];
        for (entry, expected) in cases {
            let p = problem(entry);
            assert!(!p.clear_passwords);
            assert!(p.text.contains(expected), "{}", p.text);
            assert!(!p.text.contains(PASSWORD));
        }
    }

    #[test]
    fn a_container_is_added_with_its_keyfile_and_saved() {
        let dir = tempfile::tempdir().expect("temp dir");
        let keyfile = dir.path().join("test.key");
        std::fs::write(&keyfile, [7u8; 64]).expect("keyfile");
        let (mut vault, path) = new_vault(dir.path());
        let entry = container(
            "work",
            PASSWORD,
            PASSWORD,
            &keyfile.to_string_lossy(),
            "485",
        );
        add_entry(&mut vault, prepare(entry).expect("ok"), &path).expect("added");

        let saved = Vault::open(
            &path,
            &launchdeck_vault::Credential::Password(&secret("test-password-vault-add-master")),
        )
        .expect("opens");
        let entry = saved.entry("work").expect("saved");
        let EntryKind::Container(c) = &entry.kind else {
            panic!("a container");
        };
        assert_eq!(c.volume.as_deref(), Some(r"T:\test.hc"));
        assert_eq!(
            c.password.as_ref().map(|p| p.expose_secret()),
            Some(PASSWORD)
        );
        assert_eq!(
            c.keyfile.as_ref().map(|k| k.expose_secret().to_vec()),
            Some(vec![7u8; 64])
        );
        assert_eq!((c.pim, c.hash.as_deref()), (Some(485), Some("sha512")));
        assert!(entry.notes.is_none());
        assert!(!entry.created.is_empty());
    }

    #[test]
    fn a_keyfile_over_one_mib_is_refused_and_one_mib_is_kept() {
        let dir = tempfile::tempdir().expect("temp dir");
        let exact = dir.path().join("exact.key");
        let over = dir.path().join("over.key");
        std::fs::write(&exact, vec![1u8; MAX_KEYFILE]).expect("keyfile");
        std::fs::write(&over, vec![1u8; MAX_KEYFILE + 1]).expect("keyfile");
        assert_eq!(
            read_keyfile(&exact).expect("kept").expose_secret().len(),
            MAX_KEYFILE
        );
        let refused = read_keyfile(&over).expect_err("refused");
        assert!(refused.text.contains("over 1 MiB"), "{}", refused.text);
        let folder = read_keyfile(dir.path()).expect_err("refused");
        assert!(folder.text.contains("isn't a file"), "{}", folder.text);
        let missing = read_keyfile(&dir.path().join("none.key")).expect_err("refused");
        assert!(
            missing.text.contains("Couldn't read the keyfile"),
            "{}",
            missing.text
        );

        // Through add_entry, nothing is added and nothing is written.
        let (mut vault, path) = new_vault(dir.path());
        let entry = container("work", PASSWORD, PASSWORD, &over.to_string_lossy(), "");
        assert!(add_entry(&mut vault, prepare(entry).expect("ok"), &path).is_err());
        assert!(vault.entry("work").is_none());
        assert!(!path.exists());
    }

    #[test]
    fn an_id_already_used_is_refused_and_the_entry_kept() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut vault, path) = new_vault(dir.path());
        add_entry(
            &mut vault,
            prepare(generic("token", "test-password-first")).expect("ok"),
            &path,
        )
        .expect("added");
        let refused = add_entry(
            &mut vault,
            prepare(generic("token", "test-password-second")).expect("ok"),
            &path,
        )
        .expect_err("refused");
        assert!(
            refused.text.contains("'token' is already used"),
            "{}",
            refused.text
        );
        let EntryKind::GenericSecret { value } = &vault.entry("token").expect("kept").kind else {
            panic!("a generic secret");
        };
        assert_eq!(value.expose_secret(), "test-password-first");
    }

    #[test]
    fn a_failed_save_leaves_the_vault_as_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut vault, _) = new_vault(dir.path());
        // A folder that isn't there: the save can't write its file.
        let path = dir.path().join("missing").join("vault.ldv");
        let refused = add_entry(
            &mut vault,
            prepare(generic("token", "test-password-token")).expect("ok"),
            &path,
        )
        .expect_err("refused");
        assert!(
            refused.text.contains("Couldn't save the vault"),
            "{}",
            refused.text
        );
        assert!(!refused.text.contains("test-password"));
        assert!(vault.entry("token").is_none());
    }
}
