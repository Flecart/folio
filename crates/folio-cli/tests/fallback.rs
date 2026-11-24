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

// SPEC §9.3, §9.4: `--synctex` and pdflatex's `-synctex=N` are accepted. A native compile
// writes the PDF and its `.synctex.gz` (`-synctex=0` turns it off); the fallback engine's
// `.synctex.gz` lands next to the PDF.
#[test]
fn s9_3_synctex_flag() {
    let d = workdir(
        "synctex",
        "\\documentclass{article}\n\\begin{document}\nHello.\n\\end{document}\n",
    );
    for flag in ["--synctex", "-synctex=1", "--synctex=-1"] {
        let _ = std::fs::remove_file(d.join("doc.synctex.gz"));
        let (code, err) = folio(&d, "/nonexistent", &["--fallback=never", flag]);
        assert_ne!(code, Some(2), "{flag}: {err}");
        assert!(!err.contains("W0807"), "{flag}: {err}");
        assert!(d.join("doc.pdf").is_file());
        let gz = std::fs::read(d.join("doc.synctex.gz")).unwrap();
        assert_eq!(gz.get(..2), Some(&[0x1f, 0x8b][..]), "{flag}: a gzip file");
    }
    let _ = std::fs::remove_file(d.join("doc.synctex.gz"));
    let (code, err) = folio(&d, "/nonexistent", &["--fallback=never", "-synctex=0"]);
    assert_ne!(code, Some(2), "{err}");
    assert!(!d.join("doc.synctex.gz").exists());
    let (code, err) = folio(&d, "/nonexistent", &["-synctex=x"]);
    assert_eq!(code, Some(2), "{err}");
    let path = std::env::var("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|p| p.join("pdflatex").is_file()) {
        let _ = std::fs::remove_file(d.join("doc.synctex.gz"));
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

/// `PATH` when it has every one of `tools`, else a skip notice (a failure under
/// `FOLIO_REQUIRE_TEXLIVE=1`).
fn path_with(tools: &[&str]) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let missing: Vec<&str> = tools
        .iter()
        .copied()
        .filter(|n| !std::env::split_paths(&path).any(|d| d.join(n).is_file()))
        .collect();
    if missing.is_empty() {
        Some(path)
    } else {
        folio_testkit::skip(&missing.join(", "));
        None
    }
}

/// Pages of an uncompressed PDF (the documents set `\pdfobjcompresslevel=0`).
fn pages(pdf: &Path) -> usize {
    let b = std::fs::read(pdf).unwrap();
    let s = String::from_utf8_lossy(&b);
    s.match_indices("/Type /Page")
        .filter(|(i, m)| !s[i + m.len()..].starts_with('s'))
        .count()
}

const UNCOMPRESSED: &str = "\\pdfcompresslevel=0 \\pdfobjcompresslevel=0\n";

// SPEC §9.3 "The fallback driver": an index is made with makeindex (the document's
// same-stem `.ist` honoured), then the engine reruns; the note names the tools.
#[test]
fn s9_3_driver_runs_makeindex() {
    let Some(path) = path_with(&["pdflatex", "makeindex"]) else {
        return;
    };
    let d = workdir(
        "index",
        &format!(
            "{UNCOMPRESSED}\\documentclass{{article}}\\usepackage{{makeidx}}\\makeindex\n\
             \\begin{{document}}\nAlpha\\index{{alpha}} beta\\index{{beta}}.\n\\printindex\n\
             \\end{{document}}\n"
        ),
    );
    // a style whose heading letters would fail makeindex if it were not found
    std::fs::write(d.join("doc.ist"), "headings_flag 1\n").unwrap();
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        err.contains("makeindex doc.idx") && !err.contains("(failed)"),
        "{err}"
    );
    // the index starts a page of its own (article's two-column `theindex`)
    assert_eq!(pages(&d.join("doc.pdf")), 2, "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3 "The fallback driver": imakeidx's `\write18` makeindex run (with its
// options) is replayed where the `.idx` is.
#[test]
fn s9_3_driver_replays_imakeidx() {
    let Some(path) = path_with(&["pdflatex", "makeindex"]) else {
        return;
    };
    let d = workdir(
        "imakeidx",
        &format!(
            "{UNCOMPRESSED}\\documentclass{{article}}\\usepackage{{imakeidx}}\n\
             \\makeindex[name=extra,title=Extra,options=-s doc.ist]\n\
             \\begin{{document}}\nAlpha\\index[extra]{{alpha}}.\n\\printindex[extra]\n\
             \\end{{document}}\n"
        ),
    );
    std::fs::write(d.join("doc.ist"), "headings_flag 1\n").unwrap();
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("makeindex -s doc.ist extra.idx"), "{err}");
    assert_eq!(pages(&d.join("doc.pdf")), 2, "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3 "The fallback driver": the glossaries package's `.glo` goes to
// makeglossaries.
#[test]
fn s9_3_driver_runs_makeglossaries() {
    let Some(path) = path_with(&["pdflatex", "makeindex", "makeglossaries"]) else {
        return;
    };
    let d = workdir(
        "glossary",
        &format!(
            "{UNCOMPRESSED}\\documentclass{{article}}\\usepackage{{glossaries}}\\makeglossaries\n\
             \\newglossaryentry{{x}}{{name=ex,description={{an entry}}}}\n\
             \\begin{{document}}\nSee \\gls{{x}}.\\newpage\\printglossaries\n\\end{{document}}\n"
        ),
    );
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        err.contains("makeglossaries") && !err.contains("(failed)"),
        "{err}"
    );
    // without the tool `\printglossaries` prints nothing and there is one page
    assert_eq!(pages(&d.join("doc.pdf")), 2, "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3 "The fallback driver": biblatex's `.bcf` goes to biber; the shipped `.bbl`
// of a source without its databases is kept (no bibtex).
#[test]
fn s9_3_driver_bibliography_tools() {
    let Some(path) = path_with(&["pdflatex", "biber", "bibtex"]) else {
        return;
    };
    let d = workdir(
        "biber",
        &format!(
            "{UNCOMPRESSED}\\documentclass{{article}}\\usepackage[backend=biber]{{biblatex}}\n\
             \\addbibresource{{refs.bib}}\n\\begin{{document}}\nSee \\cite{{k}}.\\newpage\n\
             \\printbibliography\n\\end{{document}}\n"
        ),
    );
    std::fs::write(
        d.join("refs.bib"),
        "@book{k, author={A. Author}, title={T}, year={2000}, publisher={P}}\n",
    )
    .unwrap();
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        err.contains(", biber") && !err.contains("(failed)"),
        "{err}"
    );
    assert_eq!(pages(&d.join("doc.pdf")), 2, "{err}");
    let _ = std::fs::remove_dir_all(&d);
    let d = workdir(
        "shippedbbl",
        &format!(
            "{UNCOMPRESSED}\\documentclass{{article}}\n\\begin{{document}}\nSee \\cite{{k}}.\
             \\newpage\n\\bibliographystyle{{plain}}\\bibliography{{absent}}\n\\end{{document}}\n"
        ),
    );
    std::fs::write(
        d.join("doc.bbl"),
        "\\begin{thebibliography}{1}\n\\bibitem{k} A. Author. \\newblock T.\n\\end{thebibliography}\n",
    )
    .unwrap();
    let (code, err) = folio(&d, &path, &["--fallback=pdflatex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(!err.contains("bibtex"), "the shipped .bbl is kept: {err}");
    assert_eq!(pages(&d.join("doc.pdf")), 2, "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

// SPEC §9.3 "The fallback driver": a tool the document needs that is not installed is
// skipped with W0808; the PDF is still written.
#[test]
fn s9_3_driver_missing_tool_warns() {
    let Some(path) = path_with(&["pdflatex"]) else {
        return;
    };
    let real = std::env::split_paths(&path)
        .map(|p| p.join("pdflatex"))
        .find(|p| p.is_file())
        .unwrap();
    let d = workdir(
        "notool",
        "\\documentclass{article}\\usepackage{makeidx}\\makeindex\n\\begin{document}\n\
         Alpha\\index{alpha}.\n\\printindex\n\\end{document}\n",
    );
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("pdflatex"),
        format!("#!/bin/sh\nexec '{}' \"$@\"\n", real.display()),
    )
    .unwrap();
    let mut perm = std::fs::metadata(bin.join("pdflatex"))
        .unwrap()
        .permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
    std::fs::set_permissions(bin.join("pdflatex"), perm).unwrap();
    let (code, err) = folio(
        &d,
        &bin.to_string_lossy(),
        &["--fallback=pdflatex", "--color=never"],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("W0808") && err.contains("makeindex"), "{err}");
    assert!(d.join("doc.pdf").is_file());
    let _ = std::fs::remove_dir_all(&d);
}
