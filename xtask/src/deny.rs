//! `cargo xtask deny`: licence, ban and source checks with cargo-deny (`deny.toml`).
//!
//! cargo-deny is an optional tool: when it is not installed the gate prints a notice and
//! passes, so `cargo xtask ci` works on a fresh machine. CI installs it.

use std::process::Command;

use crate::util::{self, cargo, Result};

fn installed() -> bool {
    util::capture(cargo().args(["deny", "--version"])).is_some()
}

/// The ci gate: `cargo deny check licenses bans sources` (offline checks only).
pub fn gate() -> Result<()> {
    main(&[])
}

pub fn main(args: &[String]) -> Result<()> {
    if let Some(a) = args.first() {
        return Err(format!("`deny` takes no arguments (got `{a}`)"));
    }
    if !installed() {
        eprintln!(
            "deny: cargo-deny is not installed; skipping (install: \
             `cargo +stable install --locked cargo-deny`)"
        );
        return Ok(());
    }
    let mut cmd: Command = cargo();
    cmd.current_dir(util::root()).args([
        "deny",
        "--all-features",
        "check",
        "licenses",
        "bans",
        "sources",
    ]);
    util::run(&mut cmd)
}
