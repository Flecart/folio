//! SPEC §9.3: the `--fallback` modes of the `folio` command.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn workdir(name: &str, tex: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("folio-fallback-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("doc.tex"), tex).unwrap();
    d
}

fn folio(dir: &Path, path: &str, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(dir)
        .env("PATH", path)
        .env_remove("FOLIO_FALLBACK")
        .env_remove("FOLIO_PDFLATEX")
        .args(args)
        .arg("doc.tex")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const PLAIN: &str = "Hello plain \\TeX.\n\\bye\n";

// SPEC §9.3: without an engine on PATH the fallback is unavailable: W0802, then the
// native compile.
#[test]
fn s9_3_fallback_unavailable_compiles_natively() {
    let d = workdir("none", PLAIN);
    let (code, err) = folio(&d, "/nonexistent", &[]);
    assert!(err.contains("W0802"), "{err}");
    assert!(d.join("doc.pdf").is_file());
    assert_ne!(code, Some(2), "{err}");
    let (code, err) = folio(&d, "/nonexistent", &["--fallback=pdflatex"]);
    assert_eq!(code, Some(2), "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3: plain TeX goes to an installed `pdftex`, a LaTeX document under
// `--fallback=pdflatex` to `pdflatex`; the PDF lands where folio writes it and the
// auxiliary files do not.
#[test]
fn s9_3_fallback_runs_the_installed_engine() {
    let path = std::env::var("PATH").unwrap_or_default();
    let has = |n: &str| std::env::split_paths(&path).any(|d| d.join(n).is_file());
    if !has("pdftex") || !has("pdflatex") {
        folio_testkit::skip("pdftex/pdflatex (TeX Live)");
        return;
    }
    let d = workdir("plain", PLAIN);
    let (code, err) = folio(&d, &path, &[]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("pdftex"), "{err}");
    let pdf = std::fs::read(d.join("doc.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("pdfTeX"));
    assert!(
        !d.join("doc.log").exists(),
        "aux files stay in the temporary directory"
    );
    let _ = std::fs::remove_dir_all(&d);
    let d = workdir(
        "latex",
        "\\documentclass{article}\\begin{document}Hello \\LaTeX.\\end{document}\n",
    );
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    let pdf = std::fs::read(d.join("doc.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("pdfTeX"));
    let _ = std::fs::remove_dir_all(&d);
}
