//! Spec tests for float placement and the output routine (SPEC §6.3 item 2,
//! `spec/floats.md`), each checked against pdflatex. The documents under
//! `tests/floats/` are reductions of generated documents (random paragraphs, floats of
//! random sizes and specifiers, footnotes, `\clearpage`) on which folio and pdflatex
//! placed a float differently.
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_layout::{FileKind, FileResolver, Node as L, Scaled};

/// The pages of `src`, or `None` when the TeX fonts are missing.
fn pages(src: &str) -> Option<Vec<folio_layout::PageBox>> {
    let k = folio_layout::KpseResolver::new("pdflatex");
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    let r = folio_doc::fixpoint(&doc, &ex.ast, &k, &folio_doc::LayoutOptions::default());
    Some(r.laid.pages)
}

fn fixture(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/floats")
        .join(name);
    std::fs::read_to_string(p).unwrap()
}

fn glyphs(list: &[L], s: &mut String) {
    for n in list {
        match n {
            L::Glyph(g) => s.push(char::from(u8::try_from(g.ch).unwrap_or(b'?'))),
            L::HList(b) | L::VList(b) => glyphs(&b.list, s),
            _ => {}
        }
    }
}

/// The characters of each page, in the order of its boxes (top to bottom within a
/// column).
fn texts(p: &[folio_layout::PageBox]) -> Vec<String> {
    p.iter()
        .map(|pg| {
            let mut s = String::new();
            glyphs(&pg.content.list, &mut s);
            s
        })
        .collect()
}

fn pos(s: &str, w: &str) -> usize {
    s.find(w).unwrap_or_else(|| panic!("{w} not in {s}"))
}

/// floats.md §F.6: `\@makefcolumn` keeps the test `\ht > \@colht`, so at the end of a
/// two-column document a 350pt table under a page's 315pt `figure*` waits for a page
/// of its own instead of a float column that runs off the page (it was lost).
#[test]
fn s6_3_floats_f6_float_column_never_taller_than_the_column() {
    let Some(p) = pages(&fixture("fcolumn_height.tex")) else {
        return;
    };
    let t = texts(&p);
    assert!(t.iter().any(|s| s.contains("F13q")), "{t:?}");
    assert_eq!(p.len(), 4, "{t:?}");
}

/// floats.md §F.7: `\@doclearpage` returns `\@toplist\@botlist\@deferlist` in that
/// order, not sorted by number: a float placed at the top of the new column goes on the
/// float page before the earlier deferred ones.
#[test]
fn s6_3_floats_f7_clearpage_keeps_the_list_order() {
    let Some(p) = pages(&fixture("clear_order.tex")) else {
        return;
    };
    let t = texts(&p);
    assert!(pos(&t[1], "F3q") < pos(&t[1], "F1q"), "{}", t[1]);
}

/// floats.md §F.7: `\newpage` skips back over the last line's depth before its
/// `\vfil`, so the page breaks there; the floats then land as pdflatex places them.
#[test]
fn s6_3_floats_f7_newpage_skips_the_depth() {
    let Some(p) = pages(&fixture("newpage_depth.tex")) else {
        return;
    };
    let t = texts(&p);
    assert_eq!(p.len(), 3);
    assert!(pos(&t[2], "F11q") < pos(&t[2], "F8q"), "{}", t[2]);
}

/// floats.md §F.4: a float read where the page is overfull fires the page at its best
/// earlier break, and the material after it is built with the next column's goal (not
/// frozen with the old one, which overflowed the column).
#[test]
fn s6_3_floats_f4_float_point_after_an_overfull_page() {
    let Some(p) = pages(&fixture("float_point.tex")) else {
        return;
    };
    let t = texts(&p);
    assert_eq!(p.len(), 3, "{t:?}");
    assert!(t[2].contains("F12q"), "{t:?}");
}

/// floats.md §F.4: a top float that leaves less than `1.5\baselineskip` for text makes
/// the column hold only floats (`\@emptycol`); the text starts on the next page.
#[test]
fn s6_3_floats_f4_text_page_contains_only_floats() {
    let Some(p) = pages(&fixture("only_floats.tex")) else {
        return;
    };
    let t = texts(&p);
    assert_eq!(p.len(), 2);
    assert!(!t[0].contains("Text"), "{}", t[0]);
    assert!(t[1].contains("Textafter"), "{}", t[1]);
}

/// floats.md §F.11.2: a float that ends inside a paragraph is placed after the line in
/// which it ends; the rest of the paragraph follows it.
#[test]
fn s6_3_floats_f11_2_float_after_its_line() {
    let w = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
             omicron pi rho sigma tau upsilon phi chi psi omega";
    let src = format!(
        "\\documentclass{{article}}\\begin{{document}}{w} {w} word \\begin{{table}}[h]\
         \\centering\\rule{{1pt}}{{20pt}}\\caption{{T}}\\end{{table}} after more words {w} \
         {w} last.\\end{{document}}"
    );
    let Some(p) = pages(&src) else {
        return;
    };
    let t = &texts(&p)[0];
    // the float's line ends with "alpha" (as pdflatex breaks it); "last" follows the table
    assert!(pos(t, "aftermore") < pos(t, "Table1"), "{t}");
    assert!(pos(t, "Table1") < pos(t, "last"), "{t}");
}

/// floats.md §F.11.12: `\begin{figure} [t]` takes the placement after the space.
#[test]
fn s6_3_floats_f11_12_placement_after_a_space() {
    let Some(p) = pages(
        "\\documentclass{article}\\begin{document}Text.\
         \\begin{figure*} [t]\\centering\\rule{1cm}{1cm}\\caption{C}\\end{figure*}\\end{document}",
    ) else {
        return;
    };
    let t = texts(&p).concat();
    assert!(!t.contains('['), "{t}");
}

/// floats.md §F.1: at 12pt the standard classes' `\intextsep` is 14pt plus 4pt minus
/// 4pt (size12.clo); an `H` float is set between two of them.
#[test]
fn s6_3_floats_f1_intextsep_at_12pt() {
    let Some(p) = pages(
        "\\documentclass[12pt]{article}\\usepackage{float}\\begin{document}Before.\
         \\begin{figure}[H]\\centering\\rule{1cm}{1cm}\\end{figure}After.\\end{document}",
    ) else {
        return;
    };
    // the glue right before the float's box
    let mut seps = Vec::new();
    find_seps(&p[0].content.list, &mut seps);
    assert!(seps.contains(&Scaled::pt(14)), "{seps:?}");
}

fn find_seps(list: &[L], out: &mut Vec<Scaled>) {
    for n in list {
        match n {
            L::Glue(g) if g.spec.stretch == Scaled::pt(4) && g.spec.shrink == Scaled::pt(4) => {
                out.push(g.spec.width);
            }
            L::HList(b) | L::VList(b) => find_seps(&b.list, out),
            _ => {}
        }
    }
}
