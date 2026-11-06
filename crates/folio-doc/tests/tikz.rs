//! Spec tests for the TikZ subset (SPEC §5.11) and the stroke primitive (§6.1,
//! ADR-0015): picture boxes have pgf's bounding box, paths become `Fill`/`Stroke`
//! whatsits, nodes are typeset text, styles and loops expand, beamer overlays hide.
//! Expected sizes are pdflatex's (`\setbox0\hbox{\tikz..}\the\wd0`).
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_layout::{BoxNode, FileKind, FileResolver, Node as L, PageBox, Scaled, Whatsit};

fn build(src: &str) -> (folio_doc::Document, folio_syntax::Ast, DiagSink) {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    (doc, ex.ast, sink)
}

/// The pages and diagnostics of a document, or `None` without the TeX fonts.
fn pages(src: &str) -> Option<(Vec<PageBox>, Vec<String>)> {
    let k = folio_layout::KpseResolver::new("pdflatex");
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let (doc, ast, sink) = build(src);
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    let mut diags: Vec<String> = sink
        .diagnostics()
        .iter()
        .map(|d| d.message.clone())
        .collect();
    diags.extend(r.laid.diags.iter().map(|d| d.message.clone()));
    Some((r.laid.pages, diags))
}

fn doc(body: &str) -> String {
    format!(
        "\\documentclass{{article}}\\usepackage{{tikz}}\\usetikzlibrary{{positioning}}\
         \\begin{{document}}{body}\\end{{document}}"
    )
}

/// The picture boxes: hboxes that hold vector whatsits, outermost first.
fn pictures<'a>(list: &'a [L], out: &mut Vec<&'a BoxNode>) {
    for n in list {
        if let L::HList(b) | L::VList(b) = n {
            let vector = b.list.iter().any(|n| {
                matches!(n, L::Whatsit(w) if matches!(**w, Whatsit::Fill(_) | Whatsit::Stroke(_)))
            });
            if vector {
                out.push(b);
            } else {
                pictures(&b.list, out);
            }
        }
    }
}

fn all_pictures(p: &[PageBox]) -> Vec<BoxNode> {
    let mut v = Vec::new();
    for page in p {
        let mut out = Vec::new();
        pictures(&page.content.list, &mut out);
        v.extend(out.into_iter().cloned());
    }
    v
}

fn strokes(b: &BoxNode) -> usize {
    b.list
        .iter()
        .filter(|n| matches!(n, L::Whatsit(w) if matches!(**w, Whatsit::Stroke(_))))
        .count()
}

fn pt(s: Scaled) -> f64 {
    s.to_pt_f64()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.05
}

// SPEC §5.11 *Size*: a stroked line counts half its width; an undrawn node is its shape
// without outer sep; a drawn one adds half its line width
#[test]
fn s5_11_picture_box_is_pgfs_bounding_box() {
    let Some((p, _)) = pages(&doc(
        "\\tikz\\draw (0,0) -- (1,0); \\tikz\\node {x}; \\tikz\\node[draw] {x}; \
         \\tikz\\fill (0,0) rectangle (1,1); \\tikz\\draw[line width=4pt] (0,0) -- (1,0);",
    )) else {
        return;
    };
    let mut v = Vec::new();
    for page in &p {
        // the undrawn node has no vector whatsit: find every hbox in the paragraph line
        fn walk<'a>(l: &'a [L], out: &mut Vec<&'a BoxNode>) {
            for n in l {
                if let L::HList(b) | L::VList(b) = n {
                    out.push(b);
                    walk(&b.list, out);
                }
            }
        }
        walk(&page.content.list, &mut v);
    }
    let dims: Vec<(f64, f64)> = v.iter().map(|b| (pt(b.width), pt(b.height))).collect();
    for (w, h) in [
        (28.852_74, 0.4),
        (11.943_76, 10.9715),
        (12.343_75, 11.371_49),
        (28.452_74, 28.452_74),
        (32.452_74, 4.0),
    ] {
        assert!(
            dims.iter().any(|&(a, b)| close(a, w) && close(b, h)),
            "no picture of {w}x{h} in {dims:?}"
        );
    }
}

// SPEC §5.11 *Reading*, *Keys*: styles with arguments, `\foreach` ranges, unknown keys
// warn once and the picture is still drawn
#[test]
fn s5_11_styles_loops_and_unknown_keys() {
    let Some((p, diags)) = pages(&doc("\\tikzset{l/.style={draw=#1, thick}, l/.default=red}\
         \\begin{tikzpicture}\\foreach \\x in {1,...,4} \\draw[l, frobnicate] (\\x,0) -- (\\x,1);\
         \\draw[l=blue, frobnicate] (0,0) -- (1,1);\\end{tikzpicture}"))
    else {
        return;
    };
    let pics = all_pictures(&p);
    assert_eq!(pics.len(), 1);
    assert_eq!(strokes(&pics[0]), 5);
    assert_eq!(
        diags.iter().filter(|d| d.contains("frobnicate")).count(),
        1,
        "{diags:?}"
    );
    // four lines 1cm apart plus the diagonal from 0: 4cm wide, plus the line width
    assert!(
        close(pt(pics[0].width), 4.0 * 28.452_74 + 0.8),
        "{}",
        pt(pics[0].width)
    );
}

// SPEC §5.11 *Coordinates*, *Path operations*: nodes are typeset text, lines between
// nodes end at their borders, positioning places nodes border to border
#[test]
fn s5_11_nodes_and_positioning() {
    let Some((p, _)) = pages(&doc(
        "\\begin{tikzpicture}[node distance=1cm]\\node[draw] (a) {A};\
         \\node[draw, right=of a] (b) {B};\\draw[->] (a) -- (b);\\end{tikzpicture}",
    )) else {
        return;
    };
    let pics = all_pictures(&p);
    assert_eq!(pics.len(), 1);
    // two node borders, the line and its tip
    assert!(strokes(&pics[0]) >= 3);
    // the text of both nodes is in the box
    let glyphs = pics[0]
        .list
        .iter()
        .filter(|n| matches!(n, L::HList(_)))
        .count();
    assert_eq!(glyphs, 2);
    // width: A's box, 1cm, B's box (each text + 2 inner sep + line width)
    let w = pt(pics[0].width);
    assert!(w > 28.4 + 2.0 * 13.0 && w < 28.4 + 2.0 * 15.0, "{w}");
}

// SPEC §5.11 *beamer*: `\draw<2>` is only on slide 2; covered paths keep their room
#[test]
fn s5_11_beamer_overlays_hide_and_show() {
    let src = "\\documentclass{beamer}\\begin{document}\\begin{frame}\
               \\begin{tikzpicture}\\draw (0,0) -- (1,0);\\draw<2> (0,0) -- (0,1);\
               \\uncover<3>{\\draw (0,0) -- (2,0);}\\end{tikzpicture}\\end{frame}\\end{document}";
    let Some((p, _)) = pages(src) else {
        return;
    };
    assert_eq!(p.len(), 3, "three slides");
    let pics = all_pictures(&p);
    let n: Vec<usize> = pics.iter().map(strokes).collect();
    assert_eq!(n, vec![1, 2, 2]);
    // slide 1 already has the room of the covered 2cm line
    assert!(
        close(pt(pics[0].width), 2.0 * 28.452_74 + 0.4),
        "{}",
        pt(pics[0].width)
    );
}
