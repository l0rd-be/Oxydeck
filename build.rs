//! Displayed version: `OXYDECK_VERSION` (the published tag) if given; otherwise Cargo.toml's version followed by "-dev" and the commit.
use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=OXYDECK_VERSION");
    let tag = env::var("OXYDECK_VERSION").unwrap_or_default();
    let version = match tag.split_whitespace().next() {
        Some(tag) => tag.trim_start_matches('v').to_string(),
        None => development(),
    };
    println!("cargo::rustc-env=OXYDECK_BUILD_VERSION={version}");
}

fn development() -> String {
    let number = env::var("CARGO_PKG_VERSION").expect("set by cargo");
    // Without a .git folder, git would walk up to another repository and return its commit.
    match Path::new(".git").exists().then(commit).flatten() {
        Some(commit) => format!("{number}-dev ({commit})"),
        None => format!("{number}-dev"),
    }
}

/// `None` if git is not installed or the repository has no commit yet.
fn commit() -> Option<String> {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8(out.stdout).ok()?.trim().to_string()).filter(|s| !s.is_empty())
    };
    // This log changes on every commit and every branch switch.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]).filter(|log| Path::new(log).exists()) {
        println!("cargo::rerun-if-changed={log}");
    }
    git(&["rev-parse", "--short", "HEAD"])
}
