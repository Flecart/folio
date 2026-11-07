//! Snippet compilation for package tests (SPEC §5.8, ADR-0016; `docs/PACKAGES.md`):
//! compile a small document the way the CLI does and assert on its document tree, its
//! diagnostics or its laid-out text, in one line:
//!
//! ```
//! let c = folio_doc::testing::compile_body("natbib", r"\citet{k}");
//! assert!(c.tree().contains("Cite"));
//! // the laid-out text needs the TeX fonts: `None` (skip) without them
//! if let Some(t) = c.text() {
//!     assert!(!t.is_empty());
//! }
//! ```
//!
//! The pipeline is the CLI's without its file system: the §5.8 splice (so a module's
//! `Module::preludes` are in), expansion, the build, and, for [`Compiled::text`] and
//! [`Compiled::lines`], the §7 fixpoint. No package file is executed from TeX Live
//! (`SpliceMode::None`), so a test sees exactly what folio's own modules do. To compare
//! a whole document with pdflatex, use `cargo xtask package-check <name>`.
//!
//! Tests that lay out documents take their file resolver from [`resolver`]: it records
//! every TeX input (TFM, `.fd`, hyphenation patterns) that was looked up and not found,
//! and when it is dropped reports them through `folio_testkit::check_inputs`: a failure
//! naming the files and their Debian packages under `FOLIO_REQUIRE_TEXLIVE=1`, instead
//! of a font substitution or a different hyphenation that shows up only as a changed
//! line break or snapshot. [`Compiled`] and `tests/golden.rs` also fail on the
//! diagnostics such a miss causes ([`degraded`]: `W0310`, missing patterns or `.bst`).
//!
//! This module does not own the golden snapshots (`tests/golden.rs`) or the conformance
//! harness (`xtask/src/conform/`).

use crate::packages::{splice_packages, SpliceMode};
use crate::tree::Document;
use folio_diag::{DiagSink, Diagnostic, SourceMap};
use folio_layout::{FileKind, FileResolver, Node as LNode};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// A [`FileResolver`] that records the TeX inputs it did not find (see the module
/// docs). Only lookups whose miss changes the output count ([`is_required_input`]).
pub struct RecordingResolver<R: FileResolver = folio_layout::KpseResolver> {
    inner: R,
    what: String,
    misses: Mutex<BTreeSet<String>>,
    checked: std::sync::atomic::AtomicBool,
}

impl<R: FileResolver> std::fmt::Debug for RecordingResolver<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingResolver")
            .field("what", &self.what)
            .field("misses", &self.misses())
            .finish_non_exhaustive()
    }
}

/// The system TeX Live resolver of the tests (`KpseResolver::new("pdflatex")`),
/// recording misses and reporting them when dropped (the module docs).
#[track_caller]
pub fn resolver() -> RecordingResolver {
    let at = std::panic::Location::caller();
    RecordingResolver::new(
        folio_layout::KpseResolver::new("pdflatex"),
        &format!("the test at {}:{}", at.file(), at.line()),
    )
}

/// Whether a failed lookup of `name` changes the output: a font's metrics, a font
/// definition file, hyphenation patterns. Virtual fonts are optional and `.sty`/`.tex`
/// probes miss by design (as the CLI's `W0801`).
pub fn is_required_input(name: &str, kind: FileKind) -> bool {
    match kind {
        FileKind::Tfm => true,
        FileKind::Vf => false,
        FileKind::Tex => {
            let ext = Path::new(name).extension().and_then(|e| e.to_str());
            ext.is_some_and(|e| e.eq_ignore_ascii_case("fd"))
                || (name.starts_with("hyph") && ext == Some("tex"))
        }
    }
}

/// The diagnostics that mean the output degraded for a missing TeX input: a font
/// substitution (`W0310`), hyphenation patterns or a BibTeX style not found.
pub fn degraded(diags: &[Diagnostic]) -> Vec<String> {
    use folio_diag::codes;
    diags
        .iter()
        .filter(|d| {
            d.code == codes::DOC_FONT_SUBST
                || d.code == codes::DATA_MISSING
                || (d.code == codes::BIB_NO_STYLE && d.message.starts_with("bibliography style"))
                || (d.code == codes::DOC_UNSUPPORTED
                    && d.message.starts_with("hyphenation patterns"))
        })
        .map(|d| format!("{} {}", d.code.id, d.message))
        .collect()
}

impl<R: FileResolver> RecordingResolver<R> {
    /// Wraps `inner`; `what` names the document or test in the report.
    pub fn new(inner: R, what: &str) -> Self {
        RecordingResolver {
            inner,
            what: what.to_string(),
            misses: Mutex::new(BTreeSet::new()),
            checked: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The wrapped resolver.
    pub fn inner(&self) -> &R {
        &self.inner
    }

    /// The required inputs not found so far (file names).
    pub fn misses(&self) -> Vec<String> {
        self.misses
            .lock()
            .map(|m| m.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Reports the misses and the [`degraded`] ones of `diags` now (instead of at the
    /// drop): `folio_testkit::check_inputs`.
    ///
    /// # Panics
    /// Under `FOLIO_REQUIRE_TEXLIVE=1` when an input was missing.
    #[track_caller]
    pub fn check(&self, diags: &[Diagnostic]) {
        self.checked
            .store(true, std::sync::atomic::Ordering::Relaxed);
        folio_testkit::check_inputs(&self.what, &self.misses(), &degraded(diags));
    }

    fn note(&self, name: &str, kind: FileKind, found: Option<&PathBuf>) {
        if found.is_none() && is_required_input(name, kind) {
            if let Ok(mut m) = self.misses.lock() {
                m.insert(name.to_string());
            }
        }
    }
}

impl<R: FileResolver> FileResolver for RecordingResolver<R> {
    fn find(&self, name: &str, kind: FileKind) -> Option<PathBuf> {
        let r = self.inner.find(name, kind);
        self.note(name, kind, r.as_ref());
        r
    }

    fn find_beside(&self, name: &str, kind: FileKind, beside: &Path) -> Option<PathBuf> {
        let r = self.inner.find_beside(name, kind, beside);
        self.note(name, kind, r.as_ref());
        r
    }

    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.inner.read(path)
    }
}

/// The PDF writer's lookups: font programs, encodings, maps and PK fonts are required
/// inputs too (TrueType/OpenType lookups are probes).
impl<R: FileResolver + folio_pdf::FontFiles> folio_pdf::FontFiles for RecordingResolver<R> {
    fn find_font_file(&self, name: &str, kind: folio_pdf::FileKind) -> Option<PathBuf> {
        use folio_pdf::FileKind as K;
        let r = self.inner.find_font_file(name, kind);
        let required = matches!(kind, K::FontMap | K::Enc | K::Type1 | K::Pk { .. });
        if r.is_none() && required {
            if let Ok(mut m) = self.misses.lock() {
                m.insert(name.to_string());
            }
        }
        r
    }

    fn find_tex(&self, name: &str) -> Option<PathBuf> {
        self.inner.find_tex(name)
    }

    fn fallback_map_files(&self, map: &str) -> Vec<PathBuf> {
        self.inner.fallback_map_files(map)
    }

    fn bitmap_in_data_tree(&self, tfm: &str, dpi: u32) -> bool {
        self.inner.bitmap_in_data_tree(tfm, dpi)
    }
}

impl<R: FileResolver> Drop for RecordingResolver<R> {
    fn drop(&mut self) {
        if std::thread::panicking() || *self.checked.get_mut() {
            return;
        }
        folio_testkit::check_inputs(&self.what, &self.misses(), &[]);
    }
}

/// A compiled snippet: its tree and diagnostics, and its layout on demand.
#[allow(missing_debug_implementations)] // the tree and AST have their own dumps
pub struct Compiled {
    /// The document tree.
    pub doc: Document,
    /// The expanded AST the tree was built from.
    pub ast: folio_syntax::Ast,
    /// The diagnostics of parsing, expansion and building.
    pub diags: Vec<Diagnostic>,
    laid: OnceLock<Option<crate::Resolved>>,
}

/// Compiles a complete document (`\documentclass` ... `\end{document}`).
pub fn compile(src: &str) -> Compiled {
    let none = |_: &str| None;
    let dirs = crate::SearchDirs::single(std::path::Path::new("."));
    let (text, _) = splice_packages(src, &dirs, &none, SpliceMode::None);
    let mut sm = SourceMap::new();
    let mut sink = DiagSink::new();
    let f = sm
        .add_file("snippet.tex", &text)
        .expect("a test snippet fits the source map");
    let (ast, d) = folio_syntax::parse(&sm, f);
    sink.extend(d);
    let ex = folio_syntax::expand(&ast, &mut sink);
    let opts = crate::BuildOptions {
        today: (2026, 1, 2),
        ..Default::default()
    };
    let doc = crate::build(&ex.ast, opts, &mut sink);
    Compiled {
        doc,
        ast: ex.ast,
        diags: sink.diagnostics().to_vec(),
        laid: OnceLock::new(),
    }
}

/// Compiles `body` in an `article` that loads `packages` (a `\usepackage` argument:
/// `"natbib"`, `"[numbers]{natbib}"` is not accepted; use [`compile`] for options).
pub fn compile_body(packages: &str, body: &str) -> Compiled {
    let uses = if packages.is_empty() {
        String::new()
    } else {
        format!("\\usepackage{{{packages}}}\n")
    };
    compile(&format!(
        "\\documentclass{{article}}\n{uses}\\begin{{document}}\n{body}\n\\end{{document}}\n"
    ))
}

impl Compiled {
    /// The tree dump (`Document::dump`), the format of the golden `.tree` snapshots.
    pub fn tree(&self) -> String {
        self.doc.dump()
    }

    /// The body's text as `tree::plain_text` reads it (text, spaces, groups, boxes and
    /// links; not lists, floats, footnotes or references), without layout.
    pub fn plain(&self) -> String {
        crate::tree::plain_text(&self.doc.body)
    }

    /// The diagnostic codes, in order (`"W0301"`).
    pub fn codes(&self) -> Vec<&'static str> {
        self.diags.iter().map(|d| d.code.id).collect()
    }

    /// The laid-out document, or `None` when the TeX fonts (`cmr10.tfm`) are missing.
    pub fn resolved(&self) -> Option<&crate::Resolved> {
        self.laid
            .get_or_init(|| {
                let k = folio_layout::KpseResolver::new("pdflatex");
                k.find("cmr10.tfm", FileKind::Tfm)?;
                let k = RecordingResolver::new(k, "a `folio_doc::testing` snippet");
                let r = crate::fixpoint(&self.doc, &self.ast, &k, &crate::LayoutOptions::default());
                let mut diags = self.diags.clone();
                diags.extend(r.laid.diags.iter().cloned());
                k.check(&diags);
                Some(r)
            })
            .as_ref()
    }

    /// The text lines of every page, in order (glyphs as text, glue as a space), or
    /// `None` without the TeX fonts. Under `FOLIO_REQUIRE_TEXLIVE=1` (`cargo xtask
    /// ci`) a missing font is a failure, not a skip.
    pub fn lines(&self) -> Option<Vec<String>> {
        let Some(r) = self.resolved() else {
            folio_testkit::skip("cmr10.tfm");
            return None;
        };
        let mut out = Vec::new();
        for p in &r.laid.pages {
            collect_lines(&p.content.list, &mut out);
        }
        Some(out)
    }

    /// [`Compiled::lines`] joined with newlines.
    pub fn text(&self) -> Option<String> {
        self.lines().map(|l| l.join("\n"))
    }

    /// The number of pages, or `None` without the TeX fonts.
    pub fn pages(&self) -> Option<usize> {
        self.resolved().map(|r| r.laid.pages.len())
    }
}

/// The text lines of a vlist: every hlist that holds glyphs directly is one line.
fn collect_lines(list: &[LNode], out: &mut Vec<String>) {
    for n in list {
        match n {
            LNode::HList(b) => {
                let mut s = String::new();
                if line_text(&b.list, &mut s) {
                    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !s.is_empty() {
                        out.push(s);
                    }
                } else {
                    collect_lines(&b.list, out);
                }
            }
            LNode::VList(b) => collect_lines(&b.list, out),
            LNode::Insert(ins) => collect_lines(&ins.list, out),
            _ => {}
        }
    }
}

/// Appends the text of an hlist; `true` if it holds glyphs.
fn line_text(list: &[LNode], s: &mut String) -> bool {
    let mut any = false;
    for n in list {
        match n {
            LNode::Glyph(g) => {
                push_char(g.ch, s);
                any = true;
            }
            LNode::Ligature(l) => {
                for c in &l.orig {
                    push_char(*c, s);
                }
                any = true;
            }
            LNode::Glue(_) => s.push(' '),
            LNode::HList(b) => any |= line_text(&b.list, s),
            LNode::Disc(d) => {
                for x in &d.replace {
                    if let LNode::Glyph(g) = x {
                        push_char(g.ch, s);
                    }
                }
            }
            _ => {}
        }
    }
    any
}

/// A character code as text (the font's code; ASCII for the text fonts' letters).
fn push_char(c: u16, s: &mut String) {
    match u8::try_from(c) {
        Ok(b) if (0x20..0x7f).contains(&b) => s.push(b as char),
        _ => s.push(char::from_u32(u32::from(c)).unwrap_or('?')),
    }
}
