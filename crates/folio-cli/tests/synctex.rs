//! SPEC §9.4: the `.synctex.gz` of a native compile, read by the `synctex` tool.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// A project with its main file in a subfolder: `paper/main.tex` inputs a file relative
/// to its folder (`sections/intro`) and one next to it (`same`).
fn project() -> PathBuf {
    let d = std::env::temp_dir().join(format!("folio-synctex-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("paper/sections")).unwrap();
    std::fs::write(
        d.join("paper/main.tex"),
        "\\documentclass{article}\n\\begin{document}\n\\section{Introduction}\n\
         The main file has a first paragraph of words.\n\
         It runs on for a while so that it fills more than a single\n\
         line of output in the typeset document.\n\n\
         \\input{sections/intro}\n\n\
         \\input{same}\n\n\
         Final words of the main file.\n\\end{document}\n",
    )
    .unwrap();
    std::fs::write(
        d.join("paper/sections/intro.tex"),
        "\\section{Background}\nThe background starts here.\n\n\
         A second paragraph of the background.\n",
    )
    .unwrap();
    std::fs::write(
        d.join("paper/same.tex"),
        "Words of the file next to the main file.\n",
    )
    .unwrap();
    d
}

/// Runs `folio` in `dir` with `args`; the exit code and stderr.
fn folio(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(dir)
        .env("FOLIO_PACKS", "never") // no downloads in tests (ADR-0005, ADR-0013)
        .env("SOURCE_DATE_EPOCH", "0")
        .env_remove("FOLIO_FALLBACK")
        .args(["--color=never", "--fallback=never"])
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `synctex <args>` in `dir`: the `key:value` lines of its first record.
fn synctex(dir: &Path, args: &[&str]) -> Vec<(String, String)> {
    let out = Command::new("synctex")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut fields = Vec::new();
    for l in text.lines() {
        if let Some((k, v)) = l.split_once(':') {
            if fields.iter().any(|(f, _): &(String, String)| f == k) {
                break; // the next record
            }
            fields.push((k.to_string(), v.to_string()));
        }
    }
    fields
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// `synctex view` finds each line of `lines` (file relative to `dir`, line, a word of
/// it) in `pdf`, and `synctex edit` at that point returns the same file and line.
fn round_trip(dir: &Path, pdf: &str, lines: &[(String, u32, &str)]) {
    for (file, line, word) in lines {
        let view = synctex(dir, &["view", "-i", &format!("{line}:0:{file}"), "-o", pdf]);
        assert_eq!(
            field(&view, "Page"),
            Some("1"),
            "{file}:{line} ({word}): {view:?}"
        );
        let (x, y) = (field(&view, "x").unwrap(), field(&view, "y").unwrap());
        let edit = synctex(dir, &["edit", "-o", &format!("1:{x}:{y}:{pdf}")]);
        // input files are named as opened, relative ones with `./`
        assert_eq!(
            field(&edit, "Input"),
            Some(format!("./{file}").as_str()),
            "{file}:{line} ({word}): {edit:?}"
        );
        assert_eq!(
            field(&edit, "Line"),
            Some(line.to_string().as_str()),
            "{file}:{line} ({word}): {edit:?}"
        );
    }
}

/// The lines checked, with the main file's folder `dir` (`""` or `"paper/"`).
fn lines(dir: &str) -> Vec<(String, u32, &'static str)> {
    [
        ("main.tex", 3, "Introduction"),
        ("main.tex", 4, "first"),
        ("main.tex", 6, "line"),
        ("main.tex", 12, "Final"),
        ("sections/intro.tex", 1, "Background"),
        ("sections/intro.tex", 2, "background"),
        ("sections/intro.tex", 4, "second"),
        ("same.tex", 1, "Words"),
    ]
    .into_iter()
    .map(|(f, l, w)| (format!("{dir}{f}"), l, w))
    .collect()
}

/// SPEC §9.4: compiled from the project root, a main file in a subfolder gets
/// `paper/main.synctex.gz` next to its PDF (which `--synctex` leaves unchanged), naming
/// its inputs as opened; `synctex view` and `synctex edit` round-trip every line. The
/// same from the main file's folder.
#[test]
fn s9_4_synctex_round_trips_with_inputs_in_a_subfolder() {
    let d = project();
    let (code, err) = folio(&d, &["-o", "paper/plain.pdf", "paper/main.tex"]);
    assert_eq!(code, Some(0), "{err}");
    let (code, err) = folio(&d, &["--synctex", "-o", "paper/main.pdf", "paper/main.tex"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(
        std::fs::read(d.join("paper/plain.pdf")).unwrap(),
        std::fs::read(d.join("paper/main.pdf")).unwrap(),
        "the PDF must not depend on --synctex"
    );
    assert!(!d.join("paper/plain.synctex.gz").exists());
    let gz = std::fs::read(d.join("paper/main.synctex.gz")).unwrap();
    assert_eq!(gz.get(..3), Some(&[0x1f, 0x8b, 8][..]), "a gzip file");
    let sub = d.join("paper");
    let (code, err) = folio(&sub, &["--synctex", "-o", "here.pdf", "main.tex"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(sub.join("here.synctex.gz").is_file());
    let path = std::env::var("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|p| p.join("synctex").is_file()) {
        round_trip(&d, "paper/main.pdf", &lines("paper/"));
        round_trip(&sub, "here.pdf", &lines(""));
    } else {
        folio_testkit::skip("synctex (TeX Live)");
    }
    let _ = std::fs::remove_dir_all(&d);
}
