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
    let k = folio_doc::testing::resolver();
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

/// The page positions (left, from the top, in pt) of the first point of every `Fill`.
#[allow(clippy::many_single_char_names, clippy::cast_precision_loss)]
fn fill_points(list: &[L], b: &BoxNode, h0: i64, v0: i64, vert: bool, out: &mut Vec<(f64, f64)>) {
    let (mut h, mut v) = (h0, v0);
    for n in list {
        match n {
            L::HList(c) | L::VList(c) => {
                let is_h = matches!(n, L::HList(_));
                if vert {
                    if is_h {
                        v += i64::from(c.height.0);
                        fill_points(&c.list, c, h + i64::from(c.shift.0), v, false, out);
                        v += i64::from(c.depth.0);
                    } else {
                        fill_points(&c.list, c, h + i64::from(c.shift.0), v, true, out);
                        v += i64::from((c.height + c.depth).0);
                    }
                } else {
                    if is_h {
                        fill_points(&c.list, c, h, v + i64::from(c.shift.0), false, out);
                    } else {
                        let top = v + i64::from(c.shift.0) - i64::from(c.height.0);
                        fill_points(&c.list, c, h, top, true, out);
                    }
                    h += i64::from(c.width.0);
                }
            }
            L::Glue(g) => {
                let w = i64::from(b.glue_set.set_width(&g.spec).0);
                if vert {
                    v += w;
                } else {
                    h += w;
                }
            }
            L::Kern(k) => {
                if vert {
                    v += i64::from(k.width.0);
                } else {
                    h += i64::from(k.width.0);
                }
            }
            L::Glyph(g) if !vert => h += i64::from(g.width.0),
            L::Whatsit(w) => {
                if let Whatsit::Fill(f) = &**w {
                    if let Some(folio_layout::PathSeg::MoveTo(x, y)) = f.segments.first() {
                        let px = (h + i64::from(x.0)) as f64 / 65536.0;
                        let py = (v - i64::from(y.0)) as f64 / 65536.0;
                        out.push((px, py));
                    }
                }
            }
            _ => {}
        }
    }
}

// SPEC §5.11 *Size* (D-130): an `overlay` picture takes no room and is drawn when its
// page is composed, its `current page` node the media box: the square lands in the
// page's corner wherever the picture is read
#[test]
fn s5_11_overlay_pictures_are_drawn_on_the_page() {
    let pic = "\\begin{tikzpicture}[remember picture,overlay]\
               \\fill (current page.south west) rectangle ++(1cm,1cm);\\end{tikzpicture}";
    for pre in [
        "",
        "Some text.\\par Another paragraph of text.\\par\\vspace{3cm}Here ",
    ] {
        let Some((p, _)) = pages(&doc(&format!("{pre}{pic}After."))) else {
            return;
        };
        let pb = &p[0];
        let mut pts = Vec::new();
        fill_points(
            &pb.content.list,
            &pb.content,
            i64::from(pb.x.0),
            i64::from(pb.y.0),
            true,
            &mut pts,
        );
        assert_eq!(pts.len(), 1, "{pts:?}");
        let (x, y) = pts[0];
        assert!(
            close(x, 0.0) && close(y, pt(pb.height)),
            "{pts:?} {}",
            pt(pb.height)
        );
    }
}

// SPEC §5.11 *Statements*: LaTeX counters set in a picture (`\setcounter`,
// `\pgfmathsetcounter`) are read back by `\the<counter>` in later statements, and a
// `coordinate[pos=t]` after a segment lies on that segment (texample's rotated squares).
#[test]
fn s5_11_counters_and_coordinates_on_segments() {
    let Some((p, diags)) = pages(&doc("\\newcounter{density}\\setcounter{density}{20}\
         \\begin{tikzpicture}\
         \\path[coordinate] (0,0) coordinate(A) ++(90:2cm) coordinate(B) ++(0:2cm) coordinate(C)\
         ++(-90:2cm) coordinate(D);\
         \\foreach \\x in {1,...,3}{\\pgfmathsetcounter{density}{\\thedensity+20}\
         \\path[coordinate] coordinate(X) at (A){};\
         \\path[coordinate] (A) -- (B) coordinate[pos=.10](A) -- (C) coordinate[pos=.10](B)\
         -- (D) coordinate[pos=.10](C) -- (X) coordinate[pos=.10](D);\
         \\draw[fill=red!\\thedensity] (A)--(B)--(C)--(D)--cycle;}\
         \\end{tikzpicture}"))
    else {
        return;
    };
    assert!(
        !diags.iter().any(|d| d.contains("not supported")),
        "{diags:?}"
    );
    let pics = all_pictures(&p);
    assert_eq!(pics.len(), 1);
    // the rotated squares stay inside the first one: 2cm plus the line width
    assert!(
        close(pt(pics[0].width), 2.0 * 28.452_74 + 0.4),
        "{}",
        pt(pics[0].width)
    );
}
