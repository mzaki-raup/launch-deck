//! Vault entries and the body's TOML (docs/specs/vault.md §4.4).

use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::VaultError;
use crate::codec;

/// The most keyfile bytes an entry holds: VeraCrypt reads no more.
pub const MAX_KEYFILE: usize = 1024 * 1024;

/// One entry. Secret fields are `secrecy` types, so this has no `Debug`.
pub struct Entry {
    pub id: String,
    pub created: String,
    pub changed: String,
    pub notes: Option<SecretString>,
    pub kind: EntryKind,
}

pub enum EntryKind {
    Container(Container),
    GenericSecret { value: SecretString },
}

pub struct Container {
    pub volume: Option<String>,
    pub password: Option<SecretString>,
    pub keyfile: Option<SecretSlice<u8>>,
    pub keyfile_paths: Vec<String>,
    pub pim: Option<u32>,
    pub hash: Option<String>,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            EntryKind::Container(_) => "container",
            EntryKind::GenericSecret { .. } => "generic_secret",
        };
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("type", &kind)
            .finish_non_exhaustive()
    }
}

// ---- The body as TOML ----

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawBody {
    pub format: u32,
    #[serde(default)]
    pub entry: Vec<RawEntry>,
    /// The PCs this vault is remembered on (DESIGN §6.2). Optional, so a
    /// format 1 body with or without it opens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remembered_pc: Vec<RememberedPc>,
}

/// A PC where "unlock on this PC" is on: its name and since when. Not a
/// secret, but it lives inside the encrypted body (DESIGN §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(deny_unknown_fields)]
pub struct RememberedPc {
    pub name: String,
    pub since: String,
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawEntry {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    created: String,
    changed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keyfile: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keyfile_paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pim: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
}

fn secret(s: &Option<String>) -> Option<SecretString> {
    s.as_ref().map(|v| SecretString::from(v.clone()))
}

fn shown(s: &Option<SecretString>) -> Option<String> {
    s.as_ref().map(|v| v.expose_secret().to_string())
}

impl Entry {
    /// Checks an entry's fields; the message names the entry, never a value.
    pub fn check(&self) -> Result<(), VaultError> {
        let bad = |why: &str| VaultError::Entry(format!("entry '{}' {why}", self.id));
        if self.id.trim().is_empty() {
            return Err(VaultError::Entry("an entry needs an id".into()));
        }
        if let EntryKind::Container(c) = &self.kind {
            if c.password.is_none() && c.keyfile.is_none() {
                return Err(bad("needs a password, a keyfile or both"));
            }
            if c.keyfile
                .as_ref()
                .is_some_and(|k| k.expose_secret().len() > MAX_KEYFILE)
            {
                return Err(bad(
                    "has a keyfile over 1 MiB; VeraCrypt reads only the first 1 MiB",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn to_raw(&self) -> RawEntry {
        let mut raw = RawEntry::default();
        raw.id = self.id.clone();
        raw.created = self.created.clone();
        raw.changed = self.changed.clone();
        raw.notes = shown(&self.notes);
        match &self.kind {
            EntryKind::Container(c) => {
                raw.kind = "container".into();
                raw.volume = c.volume.clone();
                raw.password = shown(&c.password);
                raw.keyfile = c
                    .keyfile
                    .as_ref()
                    .map(|k| codec::base64_encode(k.expose_secret()).to_string());
                raw.keyfile_paths = c.keyfile_paths.clone();
                raw.pim = c.pim;
                raw.hash = c.hash.clone();
            }
            EntryKind::GenericSecret { value } => {
                raw.kind = "generic_secret".into();
                raw.value = Some(value.expose_secret().to_string());
            }
        }
        raw
    }

    pub(crate) fn from_raw(raw: &RawEntry) -> Result<Self, VaultError> {
        let bad = |why: &str| VaultError::Entry(format!("entry '{}' {why}", raw.id));
        let kind = match raw.kind.as_str() {
            "container" => {
                if raw.value.is_some() {
                    return Err(bad("is a container, which has no value field"));
                }
                let keyfile = match &raw.keyfile {
                    None => None,
                    Some(text) => {
                        let bytes = codec::base64_decode(text)
                            .ok_or_else(|| bad("has a keyfile that isn't valid base64"))?;
                        Some(SecretSlice::from(bytes.to_vec()))
                    }
                };
                EntryKind::Container(Container {
                    volume: raw.volume.clone(),
                    password: secret(&raw.password),
                    keyfile,
                    keyfile_paths: raw.keyfile_paths.clone(),
                    pim: raw.pim,
                    hash: raw.hash.clone(),
                })
            }
            "generic_secret" => {
                let container_field = raw.volume.is_some()
                    || raw.password.is_some()
                    || raw.keyfile.is_some()
                    || !raw.keyfile_paths.is_empty()
                    || raw.pim.is_some()
                    || raw.hash.is_some();
                if container_field {
                    return Err(bad("is a generic_secret, which has only a value"));
                }
                let value = secret(&raw.value).ok_or_else(|| bad("needs a value"))?;
                EntryKind::GenericSecret { value }
            }
            _ => return Err(bad("has a type that isn't container or generic_secret")),
        };
        let entry = Self {
            id: raw.id.clone(),
            created: raw.created.clone(),
            changed: raw.changed.clone(),
            notes: secret(&raw.notes),
            kind,
        };
        entry.check()?;
        Ok(entry)
    }
}

pub(crate) fn body_to_toml(
    entries: &[Entry],
    pcs: &[RememberedPc],
) -> Result<Zeroizing<String>, VaultError> {
    let raw = RawBody {
        format: 1,
        entry: entries.iter().map(Entry::to_raw).collect(),
        remembered_pc: pcs.to_vec(),
    };
    toml::to_string(&raw)
        .map(Zeroizing::new)
        .map_err(|e| VaultError::Entry(format!("couldn't write the entries: {e}")))
}

pub(crate) fn body_from_toml(text: &str) -> Result<(Vec<Entry>, Vec<RememberedPc>), VaultError> {
    // A toml error quotes the text around it, which could be a secret, so
    // only the line number is kept.
    let raw: RawBody = toml::from_str(text).map_err(|e| {
        let line = e.span().map(|s| {
            text.as_bytes()[..s.start.min(text.len())]
                .iter()
                .filter(|&&b| b == b'\n')
                .count()
                + 1
        });
        VaultError::Entry(match line {
            Some(l) => format!("the decrypted entries don't parse (line {l})"),
            None => "the decrypted entries don't parse".into(),
        })
    })?;
    if raw.format != 1 {
        return Err(VaultError::Entry(format!(
            "the entries have format {}, which this version doesn't know",
            raw.format
        )));
    }
    let mut seen = std::collections::HashSet::with_capacity(raw.entry.len());
    let mut entries = Vec::with_capacity(raw.entry.len());
    for r in &raw.entry {
        if !seen.insert(r.id.as_str()) {
            return Err(VaultError::Entry(format!(
                "two entries have the id '{}'",
                r.id
            )));
        }
        entries.push(Entry::from_raw(r)?);
    }
    Ok((entries, raw.remembered_pc.clone()))
}
