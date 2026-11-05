//! Layout spec tests for tables (SPEC §5.8 *tabular*, *multirow*, booktabs, colortbl)
//! and tcolorbox's standard skin (SPEC §5.8, §6.1 `Whatsit::Fill`), plus the builder
//! cases of tcolorbox styles, `\definecolor` with tcolorbox and the verbatim `\doi`.
#![allow(clippy::unwrap_used, clippy::default_trait_access)]

use folio_diag::{codes, DiagSink, SourceMap};
use folio_doc::tree::Node;
use folio_layout::{FileKind, FileResolver, Node as L, PathSeg, Scaled, Whatsit};

fn build(src: &str) -> (folio_doc::Document, folio_syntax::Ast, DiagSink) {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    (doc, ex.ast, sink)
}

/// The pages of `src`, or `None` when the TeX fonts are missing.
fn pages(src: &str) -> Option<Vec<folio_layout::PageBox>> {
    let k = folio_layout::KpseResolver::new("pdflatex");
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let (doc, ast, _) = build(src);
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    Some(r.laid.pages)
}

/// Every box (depth first) of a list.
fn boxes<'a>(list: &'a [L], out: &mut Vec<&'a folio_layout::BoxNode>) {
    for n in list {
        if let L::HList(b) | L::VList(b) = n {
            out.push(b);
            boxes(&b.list, out);
        }
    }
}

/// The table: the first vlist whose items are rows (hlists) and rules.
fn table(p: &folio_layout::PageBox) -> folio_layout::BoxNode {
    let mut all = Vec::new();
    boxes(&p.content.list, &mut all);
    all.into_iter()
        .find(|b| {
            b.list.iter().filter(|n| matches!(n, L::HList(_))).count() >= 3
                && b.list.iter().any(|n| matches!(n, L::Rule(_)))
                && b.list.iter().all(|n| !matches!(n, L::Glue(_)))
        })
        .cloned()
        .expect("a table")
}

/// The x of every hbox directly in a row (the cells), summing kerns and widths.
fn cell_xs(row: &folio_layout::BoxNode) -> Vec<Scaled> {
    let mut x = Scaled::ZERO;
    let mut v = Vec::new();
    for n in &row.list {
        match n {
            L::Kern(k) => x += k.width,
            L::Rule(r) => x += r.width.unwrap_or(Scaled::ZERO),
            L::HList(b) | L::VList(b) => {
                v.push(x);
                x += b.width;
            }
            _ => {}
        }
    }
    v
}

/// Every filled path of a list, in output order.
fn fill_paths(list: &[L], out: &mut Vec<folio_layout::FillPath>) {
    for n in list {
        match n {
            L::Whatsit(w) => {
                if let Whatsit::Fill(f) = w.as_ref() {
                    out.push(f.as_ref().clone());
                }
            }
            L::HList(b) | L::VList(b) => fill_paths(&b.list, out),
            _ => {}
        }
    }
}

fn glyphs(list: &[L], s: &mut String) {
    for n in list {
        match n {
            L::Glyph(g) => s.push(char::from(g.ch as u8)),
            L::Ligature(l) => s.extend(l.orig.iter().map(|&c| char::from(c as u8))),
            L::Glue(_) => s.push(' '),
            L::HList(b) | L::VList(b) => glyphs(&b.list, s),
            _ => {}
        }
    }
}

// SPEC §5.8 *tabular*: a `\multicolumn{2}{c}` replaces the templates of the columns it
// spans, so the header cells start where the cells of columns 1, 3 and 5 start (the old
// layout drifted by two `\tabcolsep`s per span); consecutive `\cmidrule`s share a line.
#[test]
fn s5_8_multicolumn_templates_and_cmidrules_on_one_line() {
    let Some(p) = pages(
        r"\documentclass{article}\usepackage{booktabs}\begin{document}
\begin{tabular}{lcccccc}\toprule
 & \multicolumn{2}{c}{Group One Wide} & \multicolumn{2}{c}{Two} & \multicolumn{2}{c}{Third Group}\\
\cmidrule(lr){2-3}\cmidrule(lr){4-5}\cmidrule(lr){6-7}
Item & U & N & U & N & U & N\\ \bottomrule
\end{tabular}\end{document}",
    ) else {
        return;
    };
    let t = table(&p[0]);
    let rows: Vec<_> = t
        .list
        .iter()
        .filter_map(|n| match n {
            L::HList(b) if b.list.len() > 3 => Some(b.as_ref().clone()),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].width, rows[1].width);
    let (head, data) = (cell_xs(&rows[0]), cell_xs(&rows[1]));
    assert_eq!(head.len(), 4);
    assert_eq!(data.len(), 7);
    assert_eq!(head[1], data[1]);
    assert_eq!(head[2], data[3]);
    assert_eq!(head[3], data[5]);
    // three cmidrule lines, the later ones pulled back by the rule width
    let cmid = Scaled(19_660); // .03em of cmr10 (TeX factor 1966/2^16)
    let lines = t
        .list
        .iter()
        .filter(|n| matches!(n, L::HList(b) if b.height == cmid && b.depth == Scaled::ZERO))
        .count();
    assert_eq!(lines, 3);
    let backs = t
        .list
        .iter()
        .filter(|n| matches!(n, L::Kern(k) if k.width == -cmid))
        .count();
    assert_eq!(backs, 2);
}

// SPEC §5.8 booktabs: the rule widths are those of the normal-size roman font when the
// package is loaded, not of the table's `\small` font (.08em of cmr10 = 0.80002pt).
#[test]
fn s5_8_booktabs_dimensions_from_load_time_font() {
    let Some(p) = pages(
        r"\documentclass{article}\usepackage{booktabs}\begin{document}
{\small\begin{tabular}{ll}\toprule a & b\\ \midrule c & d\\ e & f\\ \bottomrule\end{tabular}}
\end{document}",
    ) else {
        return;
    };
    let t = table(&p[0]);
    let heights: Vec<Scaled> = t
        .list
        .iter()
        .filter_map(|n| match n {
            L::Rule(r) => r.height,
            _ => None,
        })
        .collect();
    assert_eq!(
        heights,
        vec![Scaled(52_430), Scaled(32_770), Scaled(52_430)]
    );
}

// SPEC §5.8 *tabular*: `p` cells are hyphenated paragraphs: `\@finalstrut` puts `\nobreak`
// before its strut, so the last word can be hyphenated (pdflatex: "Strat-egy").
#[test]
fn s5_8_paragraph_cells_hyphenate_the_last_word() {
    let Some(p) = pages(
        r"\documentclass{article}\begin{document}
\begin{tabular}{p{4cm}}Nash / Dominant Strategy \\\end{tabular}\end{document}",
    ) else {
        return;
    };
    let mut s = String::new();
    glyphs(&p[0].content.list, &mut s);
    assert!(s.contains("Strat-"), "{s}");
}

// SPEC §5.8 *tabular*: the `\@arstrutbox` is \arraystretch × the strut (TeX's factor
// arithmetic): with \arraystretch 2 at 10pt every row is 16.79993pt + 7.20007pt (pdflatex).
#[test]
fn s5_8_arraystretch_scales_the_row_struts() {
    let Some(p) = pages(
        r"\documentclass{article}\begin{document}
\renewcommand{\arraystretch}{2}\begin{tabular}{|l|}\hline a\\ b\\ c\\ \hline\end{tabular}
\end{document}",
    ) else {
        return;
    };
    let t = table(&p[0]);
    for n in &t.list {
        if let L::HList(b) = n {
            assert_eq!(b.height, Scaled(1_101_000), "2 × 8.39996pt");
            assert_eq!(b.depth, Scaled(471_864), "2 × 3.60004pt");
        }
    }
}

// SPEC §5.8 tcolorbox, §6.1: the standard skin draws the frame and the interior as
// filled paths, rounded (Bézier `c`) only at the corners not made sharp, with
// `\parskip` between consecutive boxes (\noindent starts their paragraph).
#[test]
fn s5_8_tcolorbox_standard_skin_paths() {
    let Some(p) = pages(
        r"\documentclass{article}\usepackage{tcolorbox}\setlength{\parskip}{5pt}
\begin{document}Text.

\begin{tcolorbox}[title=T,sharp corners=south,arc=3mm]A\end{tcolorbox}
\begin{tcolorbox}B\end{tcolorbox}
\end{document}",
    ) else {
        return;
    };
    let mut fills = Vec::new();
    fill_paths(&p[0].content.list, &mut fills);
    // frame + titled interior, then frame + interior
    assert_eq!(fills.len(), 4);
    let curves = |f: &folio_layout::FillPath| {
        f.segments
            .iter()
            .filter(|s| matches!(s, PathSeg::CurveTo(_)))
            .count()
    };
    assert_eq!(curves(&fills[0]), 2, "frame: north corners only");
    assert_eq!(
        curves(&fills[1]),
        0,
        "titled interior: sharp south, square north"
    );
    assert_eq!(curves(&fills[2]), 4);
    assert_eq!(curves(&fills[3]), 4);
    // the frame of the second box is gray 25% (black!75!white)
    assert_eq!(fills[2].color, folio_layout::Color::Gray(16_384));
}

// SPEC §5.8 tcolorbox: pgfkeys styles (`/.style`, `/.append style`, a style with `#1`)
// and the default of `\newtcolorbox`'s optional argument.
#[test]
fn s5_8_tcolorbox_pgfkeys_styles() {
    let (doc, _, sink) = build(
        r"\documentclass{article}\usepackage{tcolorbox}
\tcbset{base/.style={colback=red, arc=2pt}, kind/.style={colframe=#1},
  base/.append style={boxsep=3pt}, tinted/.style={colback=blue, colbacktitle=blue}}
\newtcolorbox{pb}[2][tinted]{base, #1, title={#2}}
\begin{document}
\begin{pb}{One}x\end{pb}
\begin{pb}[kind=green]{Two}y\end{pb}
\end{document}",
    );
    let b: Vec<_> = doc
        .body
        .iter()
        .filter_map(|n| match n {
            Node::TcBox(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].colback, "blue", "default optional argument `tinted`");
    assert!(b[0].title_filled);
    assert_eq!(b[0].arc.0, "2pt");
    assert_eq!(b[0].boxsep.0, "3pt", "appended style");
    assert_eq!(b[1].colback, "red");
    assert_eq!(b[1].colframe, "green", "style argument");
    assert!(!sink
        .diagnostics()
        .iter()
        .any(|d| d.message.contains(".style")));
}

// SPEC §5.9: tcolorbox (like tikz and colortbl) loads xcolor, so `\definecolor` is known
// (regression: `\definecolor{c}{HTML}{1F5C5C}` was an unknown command).
#[test]
fn s5_9_definecolor_after_tcolorbox() {
    let (_, _, sink) = build(
        r"\documentclass{article}\usepackage{tcolorbox}
\definecolor{citecolor}{HTML}{1F5C5C}
\begin{document}\textcolor{citecolor}{x}\end{document}",
    );
    let bad: Vec<_> = sink
        .diagnostics()
        .iter()
        .filter(|d| d.message.contains("definecolor") || d.message.contains("HTML"))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

// SPEC §7.1: a .bbl's `\doi{..}` takes its argument verbatim, like `\url`
// (regression: `_` in a DOI was "subscript outside math").
#[test]
fn s7_1_doi_argument_is_verbatim() {
    let (doc, _, sink) = build(
        r"\documentclass{article}\begin{document}
See \doi{10.1162/tacl_a_00681}.\end{document}",
    );
    assert!(!sink
        .diagnostics()
        .iter()
        .any(|d| d.code == codes::SCRIPT_OUTSIDE_MATH));
    let t = folio_doc::tree::plain_text(&doc.body);
    assert!(t.contains("doi: 10.1162/tacl_a_00681"), "{t}");
}
