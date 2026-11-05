//! `cargo xtask fuzz <target>`: wrapper around `cargo +nightly fuzz run`.
//!
//! cargo-fuzz needs a nightly toolchain (for `-Zsanitizer`) and the `cargo-fuzz` binary.
//! Neither is required for anything else, so we check for them and print install
//! instructions instead of installing toolchains behind the user's back.

use std::process::Command;

use crate::util::{self, Result};

const TARGETS: &[&str] = &["lex", "parse", "pipeline"];

const INSTALL: &str = "\
cargo-fuzz needs a nightly toolchain and the cargo-fuzz binary (per-user installs):

    rustup toolchain install nightly --profile minimal
    cargo +nightly install cargo-fuzz --locked

The fuzz targets are compiled against the minimal folio_syntax API only when the
`wired` feature is on; see fuzz/README.md for what to wire up.";

fn has_nightly() -> bool {
    util::capture(Command::new("rustup").args(["toolchain", "list"]))
        .is_some_and(|s| s.lines().any(|l| l.starts_with("nightly")))
}

fn has_cargo_fuzz() -> bool {
    util::capture(Command::new("cargo").args(["+nightly", "fuzz", "--version"])).is_some()
        || util::which("cargo-fuzz").is_some()
}

pub fn main(args: &[String]) -> Result<()> {
    let Some(target) = args.first() else {
        return Err(format!(
            "usage: cargo xtask fuzz <{}> [--time SECS] [libFuzzer args..]",
            TARGETS.join("|")
        ));
    };
    if target == "--list" {
        for t in TARGETS {
            println!("{t}");
        }
        return Ok(());
    }
    if !TARGETS.contains(&target.as_str()) {
        return Err(format!(
            "unknown fuzz target `{target}` (known: {})",
            TARGETS.join(", ")
        ));
    }
    let mut time = None;
    let mut extra = Vec::new();
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        if a == "--time" {
            time = Some(it.next().ok_or("--time needs a value")?.clone());
        } else {
            extra.push(a.clone());
        }
    }
    let nightly = has_nightly();
    let fuzz = nightly && has_cargo_fuzz();
    if !fuzz {
        return Err(format!(
            "nightly toolchain: {}, cargo-fuzz: {}\n\n{INSTALL}",
            if nightly { "found" } else { "MISSING" },
            if nightly {
                "MISSING"
            } else {
                "unknown (needs nightly)"
            }
        ));
    }
    let root = util::root();
    let corpus = root.join("fuzz/corpus").join(target);
    std::fs::create_dir_all(&corpus).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("cargo");
    // `rust-toolchain.toml` pins stable; `+nightly` overrides it for this command only.
    cmd.current_dir(&root)
        .args(["+nightly", "fuzz", "run", "--features", "wired", target]);
    cmd.arg(&corpus);
    // Seed from the conformance corpus: real documents are the best starting inputs.
    cmd.arg(root.join("tests/corpus"));
    cmd.arg("--");
    if let Some(t) = time {
        cmd.arg(format!("-max_total_time={t}"));
    }
    cmd.args(extra);
    util::run(&mut cmd)
}
