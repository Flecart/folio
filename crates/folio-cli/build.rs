//! Embeds the git commit for `folio --version` as `FOLIO_GIT_COMMIT`.
//!
//! `cargo xtask dist release` sets it explicitly (the source tarball has no `.git`; its
//! `.cargo/config.toml` carries it in `[env]`). Otherwise it is read from git, if any.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=FOLIO_GIT_COMMIT");
    if std::env::var_os("FOLIO_GIT_COMMIT").is_some() {
        return;
    }
    let git = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.git");
    for f in ["HEAD", "logs/HEAD"] {
        if git.join(f).is_file() {
            println!("cargo:rerun-if-changed={}", git.join(f).display());
        }
    }
    let commit = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "unknown".to_string(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        );
    println!("cargo:rustc-env=FOLIO_GIT_COMMIT={commit}");
}
