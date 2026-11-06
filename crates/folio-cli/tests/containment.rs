//! SPEC §10 (error containment), §9.3: a document whose body has text always comes out
//! with pages that carry most of the body's words, whatever errors its preamble, its
//! packages (§5.8) or its bibliography have. This is the pipeline-level invariant behind
//! D-007: an error degrades locally, it never discards the document.
//!
//! The documents: `tests/containment/*.tex` (one per error class that once emptied real
//! papers) and the conformance corpus `tests/corpus/*.tex`. With `FOLIO_ARXIV_INVARIANT=1`
//! the cached arXiv corpus (`cargo xtask arxiv`, `$FOLIO_ARXIV_CACHE` or
//! `~/.cache/folio/arxiv`) is checked too.
#![allow(clippy::unwrap_used, clippy::cast_precision_loss)] // test code; word counts are small

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Commands whose (first) braced argument is not typeset text.
const NO_TEXT_ARGS: &[&str] = &[
    "label",
    "ref",
    "eqref",
    "cref",
    "Cref",
    "autoref",
    "pageref",
    "cite",
    "citep",
    "citet",
    "nocite",
    "includegraphics",
    "begin",
    "end",
    "usepackage",
    "bibliography",
    "bibliographystyle",
    "input",
    "include",
    "vspace",
    "hspace",
    "setlength",
    "addtolength",
    "setcounter",
    "addtocounter",
    "newcommand",
    "renewcommand",
    "def",
    "url",
    "href",
    "hypersetup",
    "pagestyle",
    "thispagestyle",
    "color",
    "textcolor",
    "definecolor",
    "newtoggle",
    "newbool",
    "settoggle",
    "setbool",
    "toggletrue",
    "iftoggle",
    "ifbool",
    "resizebox",
    "scalebox",
    "rule",
    "fontsize",
    "linespread",
    "bibitem",
    "lstset",
    "newenvironment",
    "tikzset",
    "usetikzlibrary",
    "caption",
    "multicolumn",
    "node",
    "draw",
    "fill",
    "path",
    "coordinate",
    "pgfplotsset",
    "addplot",
    "column",
    "frametitle",
    "usetheme",
    "usecolortheme",
    "sisetup",
    "SI",
    "si",
    "num",
    "ifmystery",
    "item",
];

/// Environments whose body is not typeset as text (pictures, code, math, comments).
const NO_TEXT_ENVS: &[&str] = &[
    "tikzpicture",
    "axis",
    "verbatim",
    "lstlisting",
    "comment",
    "equation",
    "equation*",
    "align",
    "align*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "eqnarray",
    "math",
    "displaymath",
    "filecontents",
    "thebibliography",
    "frame",
    "tabular",
    "table",
];

/// The distinct words (5+ ASCII letters) of the body's running text: comments, math,
/// command names, optional arguments, the arguments of [`NO_TEXT_ARGS`] and the bodies
/// of [`NO_TEXT_ENVS`] removed. `None` without a `\begin{document}`.
fn body_words(src: &str) -> Option<BTreeSet<String>> {
    let b = src.find("\\begin{document}")? + "\\begin{document}".len();
    let body = &src[b..];
    let body = body.find("\\end{document}").map_or(body, |e| &body[..e]);
    // comments
    let mut text = String::new();
    for line in body.lines() {
        let mut prev = '\0';
        for c in line.chars() {
            if c == '%' && prev != '\\' {
                break;
            }
            text.push(c);
            prev = c;
        }
        text.push('\n');
    }
    // environments without text
    for env in NO_TEXT_ENVS {
        let (open, close) = (format!("\\begin{{{env}}}"), format!("\\end{{{env}}}"));
        while let Some(a) = text.find(&open) {
            let e = text[a..]
                .find(&close)
                .map_or(text.len(), |e| a + e + close.len());
            text.replace_range(a..e, " ");
        }
    }
    let c: Vec<char> = text.chars().collect();
    let mut words = BTreeSet::new();
    let mut i = 0;
    let mut word = String::new();
    let flush = |w: &mut String, words: &mut BTreeSet<String>| {
        if w.len() >= 5 {
            words.insert(std::mem::take(w));
        }
        w.clear();
    };
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' => {
                flush(&mut word, &mut words);
                let mut j = i + 1;
                while j < c.len() && c[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let name: String = c[i + 1..j].iter().collect();
                i = j.max(i + 2);
                if NO_TEXT_ARGS.contains(&name.as_str()) {
                    // skip `*`, `[..]` and the first `{..}`
                    while i < c.len() && (c[i] == '*' || c[i] == ' ') {
                        i += 1;
                    }
                    while i < c.len() && c[i] == '[' {
                        i = skip_group(&c, i, '[', ']');
                    }
                    if i < c.len() && c[i] == '{' {
                        i = skip_group(&c, i, '{', '}');
                    }
                }
            }
            '$' => {
                flush(&mut word, &mut words);
                let mut j = i + 1;
                while j < c.len() && c[j] != '$' {
                    j += 1;
                }
                i = j + 1;
            }
            '[' if i > 0 && c[i - 1] == '}' => {
                // an optional argument after an environment or command group
                i = skip_group(&c, i, '[', ']');
            }
            ch if ch.is_ascii_alphabetic() => {
                word.push(ch);
                i += 1;
            }
            _ => {
                flush(&mut word, &mut words);
                i += 1;
            }
        }
    }
    flush(&mut word, &mut words);
    Some(words)
}

fn skip_group(c: &[char], start: usize, open: char, close: char) -> usize {
    let mut depth = 0;
    let mut i = start;
    while i < c.len() {
        if c[i] == open {
            depth += 1;
        } else if c[i] == close {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    c.len()
}

/// The page count and words of the PDF's text (`pdftotext`, which ends every page with a
/// form feed), or `None` if poppler is not installed.
fn pdf_text(pdf: &Path) -> Option<(usize, BTreeSet<String>)> {
    let out = Command::new("pdftotext").arg(pdf).arg("-").output().ok()?;
    if !out.status.success() {
        return Some((0, BTreeSet::new()));
    }
    let t = String::from_utf8_lossy(&out.stdout)
        .replace("-\n", "")
        .replace('ﬁ', "fi")
        .replace('ﬂ', "fl")
        .replace('ﬀ', "ff")
        .replace('ﬃ', "ffi")
        .replace('ﬄ', "ffl");
    let pages = t.matches('\u{c}').count();
    let words = t
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| w.len() >= 5)
        .map(str::to_owned)
        .collect();
    Some((pages, words))
}

struct Outcome {
    pages: usize,
    found: usize,
    words: usize,
    stderr: String,
}

/// Compiles `main` (in its own directory, natively) and measures the outcome.
fn compile(main: &Path) -> Option<Outcome> {
    let src = std::fs::read(main).ok()?;
    let src = String::from_utf8_lossy(&src);
    if !src.contains("\\documentclass") {
        return None;
    }
    let words = body_words(&src)?;
    if words.is_empty() {
        return None;
    }
    let out_dir = std::env::temp_dir().join(format!("folio-contain-{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).unwrap();
    let stem = main.file_stem().unwrap().to_string_lossy().into_owned();
    let pdf = out_dir.join(format!("{stem}.pdf"));
    let _ = std::fs::remove_file(&pdf);
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(main.parent().unwrap())
        .env("FOLIO_PACKS", "never") // no downloads in tests (ADR-0005, ADR-0013)
        .args(["--fallback=never", "--quiet", "-o"])
        .arg(&pdf)
        .arg(main.file_name().unwrap())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let (pages, found) = match pdf_text(&pdf) {
        Some((p, w)) => (p, words.intersection(&w).count()),
        // without poppler: only that a PDF was written
        None => (usize::from(pdf.is_file()), words.len()),
    };
    let o = Outcome {
        pages,
        found,
        words: words.len(),
        stderr,
    };
    let _ = std::fs::remove_file(&pdf);
    Some(o)
}

/// Every document has a page; one with at least `min_words` body words has at least
/// `min_fraction` of them in its PDF.
fn check(docs: &[PathBuf], min_fraction: f64, min_words: usize) {
    let mut failures = Vec::new();
    for d in docs {
        let Some(o) = compile(d) else { continue };
        let frac = o.found as f64 / o.words as f64;
        if o.pages == 0 || (o.words >= min_words && frac < min_fraction) {
            failures.push(format!(
                "{}: {} page(s), {}/{} body words ({:.0}%)\n{}",
                d.display(),
                o.pages,
                o.found,
                o.words,
                frac * 100.0,
                o.stderr.lines().take(12).collect::<Vec<_>>().join("\n")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn tex_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "tex"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn s10_error_classes_never_lose_the_body() {
    // one document per error class that emptied real papers (SPEC §10)
    let docs = tex_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/containment"));
    assert!(docs.len() >= 10);
    check(&docs, 0.9, 1);
}

#[test]
fn s10_corpus_documents_have_pages_with_their_words() {
    // the conformance corpus, natively (§9.3 constructs are skipped, not fatal)
    let docs = tex_files(&root().join("tests/corpus"));
    assert!(!docs.is_empty());
    // (tiny bodies of a few special words, letterspaced or cited, are not measured)
    check(&docs, 0.6, 8);
}

#[test]
fn s10_arxiv_corpus_documents_have_pages_with_their_words() {
    // opt-in: the cached arXiv corpus is outside the repository
    if std::env::var_os("FOLIO_ARXIV_INVARIANT").is_none() {
        return;
    }
    let cache = std::env::var_os("FOLIO_ARXIV_CACHE").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache/folio/arxiv"),
        PathBuf::from,
    );
    let mut docs = Vec::new();
    for e in std::fs::read_dir(cache.join("src"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let info = std::fs::read_to_string(e.path().join(".folio-source.json")).unwrap_or_default();
        // "main": "x.tex" in the detection record
        if let Some(m) = info
            .split("\"main\": \"")
            .nth(1)
            .and_then(|r| r.split('"').next())
        {
            docs.push(e.path().join(m));
        }
    }
    docs.sort();
    check(&docs, 0.6, 8);
}

#[test]
fn s10_body_words_ignore_markup() {
    let w = body_words(
        "\\begin{document}\nHello \\textbf{world} % comment\n$x+y$ \\label{secret} \\cite{key}\n\\begin{tikzpicture}\\node{inside};\\end{tikzpicture} done.\n\\end{document}",
    )
    .unwrap();
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    assert_eq!(w, vec!["Hello", "world"]);
}
