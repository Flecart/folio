//! Spec tests for the incremental re-layout of the §7 fixpoint (SPEC §7 "Incremental
//! re-layout", ADR-0019): an iteration that starts from the previous one's checkpoints
//! gives the pages a layout from the start gives.
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_doc::typeset::{Engine, LayoutOptions};
use folio_layout::{FileKind, FileResolver};

/// The fixpoint's pages, and those of the same fixpoint with every iteration laid out
/// from the start; `None` without the TeX fonts.
fn both(src: &str) -> Option<(String, String, usize)> {
    let k = folio_doc::testing::resolver();
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    let opts = LayoutOptions::default();
    let r = folio_doc::fixpoint(&doc, &ex.ast, &k, &opts);
    let full = folio_doc::resolve::fixpoint_with(folio_doc::resolve::MAX_ITERATIONS, |refs| {
        Engine::new(&doc, &ex.ast, &k, opts.clone(), refs).run()
    });
    assert_eq!(r.iterations, full.iterations);
    assert_eq!(r.laid.refs, full.laid.refs);
    assert_eq!(r.laid.diags, full.laid.diags);
    Some((
        format!("{:?}", r.laid.pages),
        format!("{:?}", full.laid.pages),
        r.layouts,
    ))
}

/// Paragraphs of filler text, `n` of them.
fn filler(n: usize, tag: &str) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    for i in 0..n {
        let _ = write!(
            s,
            "Paragraph {tag}{i} of the filler\\index{{filler {}}}: the quick brown fox \
             jumps over the lazy dog, and again the quick brown fox jumps over the lazy \
             dog while the text goes on for a few lines more.\n\n",
            i % 7
        );
    }
    s
}

#[test]
fn s7_incremental_relayout_equals_a_full_layout() {
    // page references forward and back, an index at the end and a margin note with a
    // left text (its side is a page read in a two-sided document)
    let src = format!(
        "\\documentclass[twoside]{{article}}\n\\usepackage{{makeidx}}\\makeindex\n\
         \\begin{{document}}\n{}\\section{{One}}\\label{{one}}\nSee page~\\pageref{{two}} \
         and page~\\pageref{{one}}.\\marginpar[left]{{right}}\n\n{}\\section{{Two}}\\label{{two}}\n\
         Back to page~\\pageref{{one}}, on to page~\\pageref{{three}}.\n\n{}\
         \\section{{Three}}\\label{{three}}\n{}\\printindex\n\\end{{document}}\n",
        filler(40, "a"),
        filler(60, "b"),
        filler(60, "c"),
        filler(20, "d"),
    );
    let Some((inc, full, layouts)) = both(&src) else {
        return;
    };
    assert!(layouts >= 2);
    assert!(
        inc == full,
        "the incremental layout differs from a full one"
    );
}

#[test]
fn s7_incremental_relayout_without_page_reads() {
    // nothing reads a page value: one layout, nothing recorded
    let src = format!(
        "\\documentclass{{article}}\n\\begin{{document}}\n{}\\end{{document}}\n",
        filler(30, "x")
    );
    let Some((inc, full, layouts)) = both(&src) else {
        return;
    };
    assert_eq!(layouts, 1);
    assert!(inc == full);
}
