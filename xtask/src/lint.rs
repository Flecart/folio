//! `cargo xtask lint` (ENGINEERING.md "Tests and lint"): the clippy tiers and the comment
//! rule of [`crate::comments`]. Core crates (every `crates/*` but `folio-testkit`) must be clean:
//! `-D warnings` with the workspace lints, pedantic included, and no refused comment. The other
//! code (`folio-testkit`, `xtask`, `fuzz/`) only warns. `--fix-comments` deletes refused comments in the core crates,
//! writing a file only when `syn` parses the same tokens before and after, then runs
//! `rustfmt --check` on what it rewrote; `--list-comments` prints every plain comment with its
//! verdict. `cargo xtask ci` runs the comment rule as its `comments` gate.

use crate::comments;
use crate::util::{self, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Crates that only warn: test support and tooling, not the compiler.
const NON_CORE_CRATES: &[&str] = &["folio-testkit"];

/// Non-crate code that only warns, relative to the root.
const NON_CORE_DIRS: &[&str] = &["xtask", "fuzz"];

/// Files whose comments are data or that are generated (files with `@generated` in their first
/// lines are skipped as well).
const EXEMPT: &[&str] = &[];

const USAGE: &str = "usage: cargo xtask lint [--fix-comments] [--list-comments] [--no-clippy]";

/// A unit of code the rules apply to.
struct Unit {
    name: String,
    dir: PathBuf,
    core: bool,
}

fn units() -> Result<Vec<Unit>> {
    let root = util::root();
    let mut out = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .map_err(|e| format!("crates/: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("Cargo.toml").is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push(Unit {
            core: !NON_CORE_CRATES.contains(&name.as_str()),
            name,
            dir,
        });
    }
    for d in NON_CORE_DIRS {
        out.push(Unit {
            name: (*d).to_string(),
            dir: root.join(d),
            core: false,
        });
    }
    Ok(out)
}

pub fn main(args: &[String]) -> Result<()> {
    if let Some(bad) = args
        .iter()
        .find(|a| !["--fix-comments", "--list-comments", "--no-clippy"].contains(&a.as_str()))
    {
        return Err(format!("unknown option `{bad}`\n{USAGE}"));
    }
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let units = units()?;
    let mut failed = Vec::new();
    if !has("--no-clippy") {
        if let Err(e) = clippy(&units) {
            eprintln!("xtask: {e}");
            failed.push("clippy");
        }
    }
    if let Err(e) = comment_rule(&units, has("--fix-comments"), has("--list-comments")) {
        eprintln!("xtask: {e}");
        failed.push("comments");
    }
    if failed.is_empty() {
        eprintln!("lint: ok");
        Ok(())
    } else {
        Err(format!("lint failed: {}", failed.join(", ")))
    }
}

/// The `comments` gate of `cargo xtask ci`.
pub fn comments_gate() -> Result<()> {
    comment_rule(&units()?, false, false)
}

/// Core crates with `-D warnings` (mandatory), the other workspace crates with plain warnings.
fn clippy(units: &[Unit]) -> Result<()> {
    let packages = |core: bool| -> Vec<String> {
        units
            .iter()
            .filter(|u| u.core == core && u.dir.parent() == Some(&util::root().join("crates")))
            .flat_map(|u| ["-p".to_string(), u.name.clone()])
            .collect()
    };
    eprintln!("==> clippy, core crates (mandatory: -D warnings, pedantic included)");
    let mut core = util::cargo();
    core.arg("clippy")
        .args(packages(true))
        .args(["--all-targets", "--", "-D", "warnings"]);
    let core_ok = util::run(&mut core);
    eprintln!("==> clippy, folio-testkit and xtask (advisory)");
    let mut rest = util::cargo();
    rest.arg("clippy")
        .args(packages(false))
        .args(["-p", "xtask", "--all-targets"]);
    if let Err(e) = util::run(&mut rest) {
        eprintln!("warning: {e}");
    }
    core_ok
}

/// Every `.rs` file under `path`, skipping `target` directories.
fn rust_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path.extension().is_some_and(|e| e == "rs") {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.file_name().is_some_and(|n| n == "target") {
            continue;
        }
        rust_files(&p, out);
    }
}

fn is_generated(src: &str) -> bool {
    src.lines().take(5).any(|l| l.contains("@generated"))
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("").trim_end()
}

/// Applies the comment rule; `Err` when a core file keeps a refused comment.
fn comment_rule(units: &[Unit], fix: bool, list: bool) -> Result<()> {
    let root = util::root();
    let mut failures = 0usize;
    let mut changed = Vec::new();
    for unit in units {
        let mut files = Vec::new();
        rust_files(&unit.dir, &mut files);
        let level = if unit.core { "error" } else { "warning" };
        for file in files {
            let rel = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .to_string_lossy()
                .into_owned();
            if EXEMPT.contains(&rel.as_str()) {
                continue;
            }
            let src = std::fs::read_to_string(&file).map_err(|e| format!("{rel}: {e}"))?;
            if is_generated(&src) {
                continue;
            }
            let found = comments::scan(&src);
            if list {
                for c in &found {
                    let verdict = if c.allowed { "allowed" } else { "refused" };
                    println!("{rel}:{}: [{verdict}] {}", c.line, first_line(&c.text));
                }
            }
            let refused = found.iter().filter(|c| !c.allowed).count();
            if refused == 0 {
                continue;
            }
            if fix && unit.core {
                if let Some(new) = comments::strip(&src, &found) {
                    match comments::same_code(&src, &new) {
                        Ok(true) => {
                            std::fs::write(&file, new).map_err(|e| format!("{rel}: {e}"))?;
                            eprintln!("fixed: {rel}: removed {refused} comment(s)");
                            changed.push(file);
                            continue;
                        }
                        Ok(false) => {
                            eprintln!("{level}: {rel}: not written, the code would change");
                        }
                        Err(e) => eprintln!("{level}: {rel}: not written, does not parse: {e}"),
                    }
                }
            }
            if !list {
                for c in found.iter().filter(|c| !c.allowed) {
                    eprintln!(
                        "{level}: {rel}:{}: comment needs a doc comment or a marker (keep:, SAFETY:, TODO(name):, SPEC §): {}",
                        c.line,
                        first_line(&c.text)
                    );
                }
            }
            if unit.core {
                failures += refused;
            }
        }
    }
    if !changed.is_empty() {
        eprintln!("==> rustfmt --check on {} rewritten file(s)", changed.len());
        let formatted = Command::new("rustfmt")
            .current_dir(&root)
            .args(["--edition", "2021", "--check"])
            .args(&changed)
            .status()
            .is_ok_and(|s| s.success());
        if !formatted {
            return Err(format!(
                "rustfmt --check failed on {} rewritten file(s): run rustfmt on them",
                changed.len()
            ));
        }
    }
    if failures == 0 {
        Ok(())
    } else {
        Err(format!("{failures} refused comment(s) in core crates"))
    }
}
