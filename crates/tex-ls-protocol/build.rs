//! The workspace libraries are unpublished and stay at 0.1.0; only the root
//! `tex-ls` package carries the released version. Both hosts answer
//! `initialize` through this crate, so read that one version here.
use std::{env, fs, path::Path};

fn main() {
    let manifest = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let text = fs::read_to_string(&manifest).expect("the workspace manifest is readable");
    let version = text
        .lines()
        .skip_while(|line| line.trim() != "[package]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "version").then(|| value.trim().trim_matches('"').to_owned())
        })
        .expect("the workspace manifest declares the tex-ls package version");
    println!("cargo:rustc-env=TEX_LS_VERSION={version}");
}
