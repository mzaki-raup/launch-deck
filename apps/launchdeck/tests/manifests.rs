//! A `path` dependency that also carries a `version` breaks the first minor
//! release and nothing before it (docs/GOTCHAS.md, Release Pipeline). The
//! version lives once, in `[workspace.package]`.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("apps/launchdeck sits two levels below the workspace root")
        .to_path_buf()
}

fn manifests(root: &Path) -> Vec<PathBuf> {
    let mut found = vec![root.join("Cargo.toml")];
    for group in ["apps", "crates"] {
        let Ok(entries) = std::fs::read_dir(root.join(group)) else {
            continue;
        };
        for entry in entries.flatten() {
            let manifest = entry.path().join("Cargo.toml");
            if manifest.is_file() {
                found.push(manifest);
            }
        }
    }
    found
}

fn offending_dependencies(manifest: &toml::Table) -> Vec<String> {
    let mut tables: Vec<(&str, &toml::Table)> = Vec::new();
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = manifest.get(key).and_then(toml::Value::as_table) {
            tables.push((key, t));
        }
    }
    if let Some(t) = manifest
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table)
    {
        tables.push(("workspace.dependencies", t));
    }
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(t) = target.get(key).and_then(toml::Value::as_table) {
                    tables.push((key, t));
                }
            }
        }
    }
    tables
        .into_iter()
        .flat_map(|(section, deps)| {
            deps.iter().filter_map(move |(name, spec)| {
                let spec = spec.as_table()?;
                (spec.contains_key("path") && spec.contains_key("version"))
                    .then(|| format!("{section}.{name}"))
            })
        })
        .collect()
}

#[test]
fn no_path_dependency_carries_a_version() {
    let root = workspace_root();
    let mut problems = Vec::new();
    for manifest in manifests(&root) {
        let text = std::fs::read_to_string(&manifest).expect("manifest is readable");
        let parsed: toml::Table = text.parse().expect("manifest is valid TOML");
        for dep in offending_dependencies(&parsed) {
            problems.push(format!("{}: {dep}", manifest.display()));
        }
    }
    assert!(
        problems.is_empty(),
        "path dependencies must not carry a version: {problems:?}"
    );
}

#[test]
fn the_check_catches_a_versioned_path_dependency() {
    let bad: toml::Table = r#"
        [dependencies]
        launchdeck-core = { path = "../core", version = "0.1.0" }
        fine = { path = "../fine" }
    "#
    .parse()
    .expect("fixture parses");
    assert_eq!(
        offending_dependencies(&bad),
        ["dependencies.launchdeck-core"]
    );
}
