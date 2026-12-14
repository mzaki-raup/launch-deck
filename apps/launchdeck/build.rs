//! Links the exe icon (assets/icon/LaunchDeck.res, built by
//! scripts/make-icons.py) into LaunchDeck.exe on Windows MSVC targets.
//! The compiled resource is committed, so a build needs no resource compiler.

use std::env;
use std::path::PathBuf;

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let res = PathBuf::from(manifest).join("../../assets/icon/LaunchDeck.res");
    println!("cargo:rerun-if-changed={}", res.display());
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
