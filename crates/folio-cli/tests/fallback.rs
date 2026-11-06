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
        .env("FOLIO_PACKS", "never") // no downloads in tests (ADR-0005, ADR-0013)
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

// SPEC §9.3: a class with no module and no file is unsupported: natively W0114 (and the
// native PDF); under `auto` without an engine W0802 names the fallback it would take.
#[test]
fn s9_3_unsupported_class_needs_the_fallback() {
    let d = workdir(
        "class",
        "\\documentclass{nosuchclassfolio}\n\\begin{document}\nHello.\n\\end{document}\n",
    );
    let (_, err) = folio(&d, "/nonexistent", &["--fallback=never"]);
    assert!(
        err.contains("W0114") && err.contains("nosuchclassfolio"),
        "{err}"
    );
    assert!(d.join("doc.pdf").is_file());
    let (_, err) = folio(&d, "/nonexistent", &[]);
    assert!(err.contains("W0802") && err.contains("W0114"), "{err}");
    // a native class is supported: no W0114
    std::fs::write(
        d.join("doc.tex"),
        "\\documentclass{article}\n\\begin{document}\nHello.\n\\end{document}\n",
    )
    .unwrap();
    let (_, err) = folio(&d, "/nonexistent", &[]);
    assert!(!err.contains("W0114") && !err.contains("W0802"), "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3: `--synctex` and pdflatex's `-synctex=N` are accepted. A native compile
// writes the PDF and warns W0807; the fallback engine's `.synctex.gz` lands next to the PDF.
#[test]
fn s9_3_synctex_flag() {
    let d = workdir(
        "synctex",
        "\\documentclass{article}\n\\begin{document}\nHello.\n\\end{document}\n",
    );
    for flag in ["--synctex", "-synctex=1", "--synctex=-1"] {
        let (code, err) = folio(&d, "/nonexistent", &["--fallback=never", flag]);
        assert_ne!(code, Some(2), "{flag}: {err}");
        assert!(err.contains("W0807"), "{flag}: {err}");
        assert!(d.join("doc.pdf").is_file());
        assert!(!d.join("doc.synctex.gz").exists());
    }
    let (code, err) = folio(&d, "/nonexistent", &["--fallback=never", "-synctex=0"]);
    assert_ne!(code, Some(2), "{err}");
    assert!(!err.contains("W0807"), "{err}");
    let (code, err) = folio(&d, "/nonexistent", &["-synctex=x"]);
    assert_eq!(code, Some(2), "{err}");
    let path = std::env::var("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|p| p.join("pdflatex").is_file()) {
        let (code, err) = folio(&d, &path, &["--fallback=pdflatex", "-synctex=1"]);
        assert_eq!(code, Some(0), "{err}");
        assert!(!err.contains("W0807"), "{err}");
        let gz = std::fs::read(d.join("doc.synctex.gz")).unwrap();
        assert_eq!(gz.get(..2), Some(&[0x1f, 0x8b][..]), "a gzip file");
    } else {
        folio_testkit::skip("pdflatex (TeX Live)");
    }
    let _ = std::fs::remove_dir_all(&d);
}
