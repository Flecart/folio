//! `cargo xtask ci` (all gates) and `cargo xtask pre-commit` (fast gates on staged crates;
//! `ci-deps` when test documents, `dist/manifest.tsv` or the workflow are staged).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use crate::util::{self, cargo, Result};

/// Set for the test gate: TeX-Live-dependent tests fail instead of skipping (R5).
const TEXLIVE_ENV: &str = "FOLIO_REQUIRE_TEXLIVE";
/// `--fail-under` for the spec-coverage gate.
const SPEC_COVERAGE_MIN: &str = "93%";

struct Gate {
    name: &'static str,
    cmd: Command,
}

fn fmt_fuzz_targets() -> Option<Command> {
    // fuzz/ is its own workspace (cargo-fuzz requires that) and is not a member, so
    // `cargo fmt --all` skips it. Check its sources with rustfmt directly; this needs no
    // nightly and no dependency resolution.
    let files = util::walk(&util::root().join("fuzz"), &|p| {
        p.extension().is_some_and(|e| e == "rs")
    });
    if files.is_empty() {
        return None;
    }
    let mut cmd = Command::new("rustfmt");
    cmd.current_dir(util::root())
        .args(["--check", "--edition", "2021"]);
    cmd.args(files);
    Some(cmd)
}

/// `-p <member>` for every workspace member (the workspace has no path dependencies
/// outside it; `-p` keeps it that way should one ever be added).
fn workspace_fmt_args() -> Vec<String> {
    let meta = util::capture(cargo().args(["metadata", "--no-deps", "--format-version", "1"]))
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let root = util::root();
    let names: Vec<String> = meta
        .as_ref()
        .and_then(|m| m["packages"].as_array())
        .map(|pkgs| {
            pkgs.iter()
                .filter(|p| {
                    p["manifest_path"]
                        .as_str()
                        .is_some_and(|m| std::path::Path::new(m).starts_with(&root))
                })
                .filter_map(|p| p["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        // Metadata failed (e.g. a broken manifest): let cargo fmt report the real error.
        return vec!["--all".into()];
    }
    names
        .into_iter()
        .flat_map(|n| ["-p".to_string(), n])
        .collect()
}

/// Run gates in order; keep going after a failure so one run shows every problem.
fn run_gates(gates: Vec<Gate>, extra: &[(&'static str, &dyn Fn() -> Result<()>)]) -> Result<()> {
    let mut results: Vec<(&str, bool, f64)> = Vec::new();
    for mut g in gates {
        eprintln!("\n==> {}", g.name);
        let t = Instant::now();
        let ok = match util::run(&mut g.cmd) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("xtask: {e}");
                false
            }
        };
        results.push((g.name, ok, t.elapsed().as_secs_f64()));
    }
    for (name, f) in extra {
        eprintln!("\n==> {name}");
        let t = Instant::now();
        let ok = match f() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("xtask: {e}");
                false
            }
        };
        results.push((name, ok, t.elapsed().as_secs_f64()));
    }
    eprintln!("\n==> summary");
    for (name, ok, secs) in &results {
        eprintln!(
            "  {:<4} {name:<16} {secs:6.1}s",
            if *ok { "ok" } else { "FAIL" }
        );
    }
    let failed: Vec<&str> = results.iter().filter(|r| !r.1).map(|r| r.0).collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("gates failed: {}", failed.join(", ")))
    }
}

pub fn ci(args: &[String]) -> Result<()> {
    if let Some(a) = args.first() {
        return Err(format!("`ci` takes no arguments (got `{a}`)"));
    }
    let mut gates = Vec::new();

    let mut fmt = cargo();
    fmt.arg("fmt")
        .args(workspace_fmt_args())
        .args(["--", "--check"]);
    gates.push(Gate {
        name: "fmt",
        cmd: fmt,
    });
    if let Some(cmd) = fmt_fuzz_targets() {
        gates.push(Gate {
            name: "fmt (fuzz/)",
            cmd,
        });
    }

    let mut clippy = cargo();
    clippy.args([
        "clippy",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]);
    gates.push(Gate {
        name: "clippy",
        cmd: clippy,
    });

    // R5: a test whose TeX Live input is missing fails here instead of skipping
    // (folio-testkit). Install TeX Live basics + cm-super to run ci locally.
    let mut test = cargo();
    // --no-fail-fast: one run lists every failing test, not just the first binary's
    test.env(TEXLIVE_ENV, "1")
        .args(["test", "--workspace", "--no-fail-fast"]);
    gates.push(Gate {
        name: "test",
        cmd: test,
    });

    let mut doc = cargo();
    doc.env("RUSTDOCFLAGS", "-D warnings")
        .args(["doc", "--workspace", "--no-deps"]);
    gates.push(Gate {
        name: "doc",
        cmd: doc,
    });

    // fuzz/ is its own workspace: make sure its targets keep compiling (stable is
    // enough for `check`; running them needs nightly, see fuzz/README.md)
    let mut fuzz = cargo();
    fuzz.current_dir(util::root())
        .args(["check", "--manifest-path", "fuzz/Cargo.toml", "--bins"]);
    gates.push(Gate {
        name: "check (fuzz/)",
        cmd: fuzz,
    });

    // Gate at the current coverage (42/45 sections, 93%; ROADMAP decisions log). Raise it
    // as sections gain tests, never lower it.
    let cov = || crate::spec_coverage::main(&["--fail-under".into(), SPEC_COVERAGE_MIN.into()]);
    let deny = crate::deny::gate;
    let map = || crate::codemap::main(&["--check".into()]);
    let comments = crate::lint::comments_gate;
    run_gates(
        gates,
        &[
            ("spec-coverage", &cov),
            ("codemap", &map),
            ("comments", &comments),
            ("deny", &deny),
        ],
    )
}

/// Map staged paths to workspace package names. `None` means "everything" (a root
/// manifest, lockfile or toolchain change can affect every crate).
fn staged_packages(paths: &[String]) -> Option<BTreeSet<String>> {
    let root = util::root();
    let mut pkgs = BTreeSet::new();
    for p in paths {
        let path = Path::new(p);
        let mut comps = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        match comps.next().as_deref() {
            Some(
                "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml" | "rustfmt.toml" | ".cargo",
            ) => return None,
            Some("xtask") => {
                pkgs.insert("xtask".to_string());
            }
            Some("crates") => {
                if let Some(dir) = comps.next() {
                    let manifest = root.join("crates").join(&dir).join("Cargo.toml");
                    if let Some(name) = package_name(&manifest) {
                        pkgs.insert(name);
                    }
                }
            }
            _ => {}
        }
    }
    Some(pkgs)
}

/// Whether staged paths change the TeX inputs of the tests or CI's package list: test
/// documents (`.tex` under `tests/` or a crate's `tests/`), the data-tree manifest, the
/// workflow (`cargo xtask ci-deps` then runs in the pre-commit hook).
fn touches_tex_inputs(paths: &[String]) -> bool {
    paths.iter().any(|p| {
        let tex = Path::new(p).extension().is_some_and(|e| e == "tex");
        (tex && (p.starts_with("tests/") || p.contains("/tests/")))
            || p == "dist/manifest.tsv"
            || p == ".github/workflows/ci.yml"
    })
}

/// Read `name = "..."` from the `[package]` table of a manifest (no TOML dependency).
fn package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_package = l == "[package]";
        } else if in_package {
            if let Some(rest) = l.strip_prefix("name") {
                let v = rest.trim_start().strip_prefix('=')?.trim();
                return Some(v.trim_matches('"').to_string());
            }
        }
    }
    None
}

pub fn pre_commit(args: &[String]) -> Result<()> {
    if let Some(a) = args.first() {
        return Err(format!("`pre-commit` takes no arguments (got `{a}`)"));
    }
    let staged = util::capture(Command::new("git").current_dir(util::root()).args([
        "diff",
        "--cached",
        "--name-only",
        "--diff-filter=ACMR",
    ]))
    .ok_or("`git diff --cached` failed")?;
    let paths: Vec<String> = staged.lines().map(str::to_string).collect();
    let fuzz_touched = paths.iter().any(|p| p.starts_with("fuzz/"));

    let pkg_args: Vec<String> = match staged_packages(&paths) {
        None => {
            eprintln!("pre-commit: workspace-level files staged, checking the whole workspace");
            vec!["--workspace".into()]
        }
        Some(set) if set.is_empty() => {
            if !fuzz_touched && !touches_tex_inputs(&paths) {
                eprintln!("pre-commit: no Rust crates staged, nothing to check");
                return Ok(());
            }
            Vec::new()
        }
        Some(set) => {
            eprintln!(
                "pre-commit: checking {}",
                set.iter().cloned().collect::<Vec<_>>().join(", ")
            );
            set.into_iter()
                .flat_map(|p| ["-p".to_string(), p])
                .collect()
        }
    };

    let mut gates = Vec::new();
    if fuzz_touched {
        if let Some(cmd) = fmt_fuzz_targets() {
            gates.push(Gate {
                name: "fmt (fuzz/)",
                cmd,
            });
        }
    }
    if !pkg_args.is_empty() {
        // `cargo fmt` takes `--all` rather than `--workspace`.
        let fmt_pkgs: Vec<String> = if pkg_args[0] == "--workspace" {
            workspace_fmt_args()
        } else {
            pkg_args.clone()
        };
        let mut fmt = cargo();
        fmt.arg("fmt").args(&fmt_pkgs).args(["--", "--check"]);
        gates.push(Gate {
            name: "fmt",
            cmd: fmt,
        });

        let mut clippy = cargo();
        clippy
            .arg("clippy")
            .args(&pkg_args)
            .args(["--all-targets", "--", "-D", "warnings"]);
        gates.push(Gate {
            name: "clippy",
            cmd: clippy,
        });

        // Fast tests: unit + integration tests, no doctests, no benches. `--tests` is
        // every target with tests (lib, bins, tests/); `--lib` would fail for a
        // binary-only package such as xtask.
        let mut test = cargo();
        test.arg("test").args(&pkg_args).arg("--tests");
        gates.push(Gate {
            name: "test (fast)",
            cmd: test,
        });
    }
    // ci-deps traces ~130 documents (tens of seconds, too slow for every commit or for
    // `ci`): run it only when a commit changes what the tests read or what CI installs
    let deps = || crate::cideps::main(&[]);
    let extra: Vec<(&'static str, &dyn Fn() -> Result<()>)> = if touches_tex_inputs(&paths) {
        vec![("ci-deps", &deps)]
    } else {
        Vec::new()
    };
    run_gates(gates, &extra)
        .map_err(|e| format!("{e}\n(bypass once with `git commit --no-verify`)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_documents_and_the_workflow_trigger_ci_deps() {
        assert!(touches_tex_inputs(&[
            "crates/folio-doc/tests/golden/pkg_x.tex".into()
        ]));
        assert!(touches_tex_inputs(&[".github/workflows/ci.yml".into()]));
        assert!(!touches_tex_inputs(&[
            "crates/folio-doc/src/build.rs".into()
        ]));
    }

    #[test]
    fn workspace_files_mean_everything() {
        assert!(staged_packages(&["Cargo.lock".into()]).is_none());
        assert!(staged_packages(&[".cargo/config.toml".into()]).is_none());
    }

    #[test]
    fn non_rust_files_mean_nothing() {
        let s = staged_packages(&["spec/SPEC.md".into(), "tests/corpus/x.tex".into()]);
        assert_eq!(s, Some(BTreeSet::new()));
    }

    #[test]
    fn crate_paths_map_to_package_names() {
        let s = staged_packages(&[
            "xtask/src/main.rs".into(),
            "crates/folio-cli/src/main.rs".into(),
        ])
        .unwrap_or_default();
        assert!(s.contains("xtask"));
        assert!(s.contains("folio-cli"));
    }
}
