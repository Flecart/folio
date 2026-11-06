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
//! This module does not own the golden snapshots (`tests/golden.rs`) or the conformance
//! harness (`xtask/src/conform/`).

use crate::packages::{splice_packages, SpliceMode};
use crate::tree::Document;
use folio_diag::{DiagSink, Diagnostic, SourceMap};
use folio_layout::{FileKind, FileResolver, Node as LNode};
use std::sync::OnceLock;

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
                Some(crate::fixpoint(
                    &self.doc,
                    &self.ast,
                    &k,
                    &crate::LayoutOptions::default(),
                ))
            })
            .as_ref()
    }

    /// The text lines of every page, in order (glyphs as text, glue as a space), or
    /// `None` without the TeX fonts. Under `FOLIO_REQUIRE_TEXLIVE=1` (`cargo xtask
    /// ci`) a missing font is a failure, not a skip.
    pub fn lines(&self) -> Option<Vec<String>> {
        let Some(r) = self.resolved() else {
            assert!(
                std::env::var_os("FOLIO_REQUIRE_TEXLIVE").is_none_or(|v| v != "1"),
                "TeX Live input missing: cmr10.tfm (FOLIO_REQUIRE_TEXLIVE=1)"
            );
            eprintln!("skip: TeX Live input missing: cmr10.tfm");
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
