//! Spec tests from `cargo xtask difftest` (SPEC §9.2): the documents under
//! `tests/difftest/` are reductions of generated documents on which folio placed a
//! marker word (`P3q`, `Ia12q`, ..) at another height than pdflatex. Each test measures
//! the distance between two markers' baselines in folio's pages and compares it with
//! pdflatex's (`pdftotext -bbox` of the reference, in bp; the value is in the test).
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_layout::{BoxNode, FileKind, FileResolver, Node as L, PageBox, Scaled};

/// The pages of `src`, or `None` when the TeX fonts are missing.
fn pages(src: &str) -> Option<Vec<PageBox>> {
    let k = folio_doc::testing::resolver();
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
        .join("tests/difftest")
        .join(name);
    std::fs::read_to_string(p).unwrap()
}

/// The characters of an hlist (and the hlists in it), and the vlists in it with their
/// top edges, for a line whose baseline is `base`.
fn hlist_text(list: &[L], base: Scaled, text: &mut String, inner: &mut Vec<(Scaled, BoxNode)>) {
    for n in list {
        match n {
            L::Glyph(g) => text.push(char::from(u8::try_from(g.ch).unwrap_or(b'?'))),
            L::HList(b) => hlist_text(&b.list, base + b.shift, text, inner),
            L::VList(b) => inner.push((base + b.shift - b.height, (**b).clone())),
            L::Glue(_) => text.push(' '),
            _ => {}
        }
    }
}

/// Every line of a vlist whose top edge is at `top`: (its text, its baseline), with the
/// glue set as the box sets it.
fn lines(b: &BoxNode, top: Scaled, out: &mut Vec<(String, Scaled)>) {
    let mut y = top;
    for n in &b.list {
        match n {
            L::Glue(g) => y += b.glue_set.set_width(&g.spec),
            L::Kern(k) => y += k.width,
            L::Rule(r) => y += r.height.unwrap_or_default() + r.depth.unwrap_or_default(),
            L::VList(v) => {
                lines(v, y, out);
                y += v.height + v.depth;
            }
            L::HList(h) => {
                let base = y + h.height;
                let mut text = String::new();
                let mut inner = Vec::new();
                hlist_text(&h.list, base, &mut text, &mut inner);
                out.push((text, base));
                for (t, v) in inner {
                    lines(&v, t, out);
                }
                y += h.height + h.depth;
            }
            _ => {}
        }
    }
}

/// The page (0-based) and baseline (pt from the page top) of the line holding `marker`.
fn marker(p: &[PageBox], marker: &str) -> (usize, f64) {
    for (i, pg) in p.iter().enumerate() {
        let mut out = Vec::new();
        lines(&pg.content, pg.y, &mut out);
        if let Some((_, y)) = out
            .iter()
            .find(|(t, _)| t.split(' ').any(|w| w.trim_end_matches('.') == marker))
        {
            return (i, f64::from(y.0) / 65536.0);
        }
    }
    panic!("{marker} not found")
}

/// TeX points to PDF big points (the unit of `pdftotext -bbox`).
fn bp(pt: f64) -> f64 {
    pt * 72.0 / 72.27
}

/// The distance in bp from `a`'s baseline down to `b`'s (same page).
fn gap(p: &[PageBox], a: &str, b: &str) -> f64 {
    let (pa, ya) = marker(p, a);
    let (pb, yb) = marker(p, b);
    assert_eq!(pa, pb, "{a} and {b} on different pages");
    bp(yb - ya)
}

fn assert_gap(name: &str, a: &str, b: &str, pdflatex: f64) {
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    let g = gap(&p, a, b);
    assert!(
        (g - pdflatex).abs() < 0.05,
        "{name}: {a}→{b} is {g:.3}bp, pdflatex {pdflatex:.3}bp"
    );
}

/// SPEC §4.5: `\\[12pt]` in a paragraph is `\vadjust{\vskip 12pt}` after its line.
#[test]
fn s4_5_newline_with_skip_adds_it_after_the_line() {
    assert_gap("newline_skip.tex", "P1q", "Br2q", 25.505);
}

/// SPEC §5.8: the kernel's `\newtheorem` (no amsthm) is a trivlist that starts in the
/// current mode: after text no `\partopsep` (after a blank line it is added); the head
/// is `\bfseries Theorem 1` without a period, then `\labelsep`.
#[test]
fn s5_8_kernel_theorem_skips_and_head() {
    assert_gap("kernel_theorem.tex", "Z2q", "T3q", 22.515);
    assert_gap("kernel_theorem.tex", "Z2q", "P5q", 58.580);
    assert_gap("kernel_theorem.tex", "P5q", "T6q", 25.505);
}

/// SPEC §5.8: an anchor at the end of a paragraph (the theorem's `\refstepcounter`)
/// does not keep the space before it: no empty line before the theorem.
#[test]
fn s5_8_anchor_at_paragraph_end_adds_no_line() {
    assert_gap("theorem_at_end.tex", "Z2q", "T3q", 22.515);
}

/// SPEC §5.8: amsthm's `remark` style skips `0.5\topsep` above and below.
#[test]
fn s5_8_amsthm_remark_skips_half_topsep() {
    assert_gap("amsthm_remark.tex", "P1q", "T2q", 15.94);
    assert_gap("amsthm_remark.tex", "T2q", "P3q", 15.94);
}

/// SPEC §5.8: `quotation` sets `\parsep` to 0pt plus 1pt.
#[test]
fn s5_8_quotation_parsep() {
    assert_gap("quotation.tex", "Qn2q", "Qn3q", 11.955);
}

/// SPEC §5.8: in a two-column standard class `\leftmargini` is 2em (the item text is
/// wider: the lines break as pdflatex's).
#[test]
fn s5_8_two_column_first_level_margin() {
    assert_gap("twocol_lists.tex", "Ia2q", "Z3q", 43.337);
    assert_gap("twocol_lists.tex", "Ib4q", "Z5q", 43.337);
}

/// SPEC §5.6: after a display TeX is in the (empty) paragraph it resumes: a heading's
/// `\addvspace` meets the `\belowdisplayskip` (the larger wins), a list or theorem
/// starts in horizontal mode (no `\partopsep`) and its first paragraph gets `\parskip`;
/// folio's anchors (`\refstepcounter`) are not a `\lastskip` barrier.
#[test]
fn s5_6_after_a_display() {
    assert_gap("after_display.tex", "B2q", "P4q", 66.722);
    assert_gap("after_display.tex", "B5q", "La6q", 43.836);
    assert_gap("after_display.tex", "B8q", "T9q", 43.836);
}

/// SPEC §6.3 item 5: a chapter in two columns is `\@topnewpage[\@makechapterhead]`, a
/// full-width box above the columns; after `\clearpage` the next page has full columns.
#[test]
fn s6_3_two_column_chapter_head() {
    assert_gap("twocol_chapter.tex", "P2q", "Z3q", 57.783);
    let Some(p) = pages(&fixture("twocol_chapter.tex")) else {
        return;
    };
    let (_, top) = marker(&p, "P5q");
    let (_, under_head) = marker(&p, "P2q");
    // keep: pdflatex: the first line under the head 161.51bp lower than a page's first line
    let d = bp(under_head - top);
    assert!((d - 161.510).abs() < 0.05, "{d}");
    assert_eq!(p.len(), 3);
}

/// SPEC §5.7: `\part` is `\null\vfil` title `\vfil\newpage`: the empty box takes
/// `\topskip` and interline glue, `\newpage` skips back the title's depth; `openany`
/// leaves no empty page after it.
#[test]
fn s5_7_part_page() {
    let Some(p) = pages(&fixture("part.tex")) else {
        return;
    };
    assert_eq!(p.len(), 2);
    let (_, y) = marker(&p, "Pt1q");
    let (_, body) = marker(&p, "P2q");
    // keep: pdflatex: the title's yMax 228.645bp below the first line's; pdftotext puts
    // yMax 0.1933 of the font size under the baseline, so the baselines are
    // 228.645 − 0.1933 × (24.88 − 10.95) = 225.953bp apart
    let d = bp(y - body);
    assert!((d - 225.953).abs() < 0.05, "{d}");
}

/// SPEC §5.8: a run-in heading that has no text yet when a list, a theorem or another
/// heading starts is a line of its own (`\if@noskipsec \leavevmode \fi`), and the next
/// heading's before-skip applies (`\@nobreakfalse`).
#[test]
fn s5_8_run_in_heading_before_a_block() {
    assert_gap("runin_list.tex", "Pa2q", "Ia3q", 19.925);
    assert_gap("runin_list.tex", "Sp5q", "La6q", 19.926);
    assert_gap("runin_list.tex", "Pa8q", "T9q", 19.925);
    assert_gap("runin_heading.tex", "P1q", "Pa2q", 25.896);
    assert_gap("runin_heading.tex", "Pa2q", "P4q", 46.278);
    assert_gap("runin_heading.tex", "Sp5q", "Pa6q", 25.896);
}

/// SPEC §5.8: a theorem, `center` or `quote` right after a heading is `\@nbitem`: no
/// `\topsep`, the heading's after-skip alone (also with amsthm).
#[test]
fn s5_8_trivlist_after_a_heading() {
    for f in ["heading_trivlist.tex", "heading_trivlist_amsthm.tex"] {
        assert_gap(f, "Sss2q", "T3q", 20.594);
        assert_gap(f, "P4q", "C6q", 49.807);
        assert_gap(f, "P7q", "Q9q", 58.724);
    }
}

/// SPEC §6.1: the interline glue takes `\lineskip` and `\lineskiplimit` from the class
/// (`IEEEtran`: both 0pt), also around a display whose fraction comes closer than the
/// limit.
#[test]
fn s6_1_class_lineskip() {
    assert_gap("ieeetran_lineskip.tex", "B2q", "P3q", 36.998);
    assert_gap("ieeetran_lineskip.tex", "B4q", "A5q", 37.360);
}

/// The x (bp from the page's left edge) of the first word `marker` starts.
fn marker_x(p: &[PageBox], marker: &str) -> f64 {
    fn words(list: &[L], x: Scaled, b: &BoxNode, out: &mut Vec<(String, Scaled)>) {
        let mut x = x;
        let mut cur: Option<(String, Scaled)> = None;
        for n in list {
            match n {
                L::Glyph(g) => {
                    let c = char::from(u8::try_from(g.ch).unwrap_or(b'?'));
                    cur.get_or_insert_with(|| (String::new(), x)).0.push(c);
                    x += g.width;
                }
                L::HList(h) => {
                    out.extend(cur.take());
                    words(&h.list, x, h, out);
                    x += h.width;
                }
                L::VList(v) => {
                    out.extend(cur.take());
                    walk(v, x, out);
                    x += v.width;
                }
                L::Glue(g) => {
                    out.extend(cur.take());
                    x += b.glue_set.set_width(&g.spec);
                }
                other => {
                    if !matches!(other, L::Kern(_)) {
                        out.extend(cur.take());
                    }
                    x += other.width();
                }
            }
        }
        out.extend(cur.take());
    }
    fn walk(b: &BoxNode, x: Scaled, out: &mut Vec<(String, Scaled)>) {
        for n in &b.list {
            match n {
                L::VList(v) => walk(v, x + v.shift, out),
                L::HList(h) => words(&h.list, x + h.shift, h, out),
                _ => {}
            }
        }
    }
    for pg in p {
        let mut out = Vec::new();
        walk(&pg.content, pg.x, &mut out);
        if let Some((_, x)) = out
            .iter()
            .find(|(w, _)| w.trim_end_matches(['.', ':']) == marker)
        {
            return bp(f64::from(x.0) / 65536.0);
        }
    }
    panic!("{marker} not found")
}

fn assert_x(p: &[PageBox], name: &str, m: &str, pdflatex: f64) {
    let x = marker_x(p, m);
    assert!(
        (x - pdflatex).abs() < 0.05,
        "{name}: {m} starts at {x:.3}bp, pdflatex {pdflatex:.3}bp"
    );
}

/// SPEC §5.7, §5.8: `IEEEtran`'s own `itemize`/`enumerate`/`description` (margins from the
/// label widths and `\IEEElabelindent`, `1)`/`a)` labels, a script-size bullet), its
/// journal section skip, the run-in `\paragraph` (`a)`, 2`\parindent`, `:\ \,`), the
/// `\leftmargini` of `quote` (2em) and the footnote's `\indent` before the mark.
#[test]
fn s5_8_ieeetran_lists_and_headings() {
    let name = "ieeetran_ied_lists.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    for (m, x) in [
        ("Ea6q", 73.203),
        ("Eb8q", 94.952),
        ("Ic10q", 105.011),
        ("Lb12q", 80.675),
        ("Pa14q", 82.169),
        ("P15q", 150.171),
        ("Q17q", 68.889),
        ("N20q", 60.421),
    ] {
        assert_x(&p, name, m, x);
    }
    assert_gap(name, "Z2q", "P4q", 40.498);
    assert_gap(name, "Ea6q", "Z7q", 47.821);
    assert_gap(name, "Eb8q", "Z9q", 35.866);
}

/// SPEC §5.6, §5.8: indentation against pdflatex: a paragraph after a two-column
/// `\chapter` (also after a heading without text before it), amsthm's *Proof.* at the
/// margin and `\labelsep` after it, the indented paragraph after a proof
/// (`\@endpefalse`), the kernel theorem's head as a box (its spaces do not stretch),
/// `\subparagraph` at `\parindent`, a starred run-in title without its trailing space,
/// the 12pt two-column `\parindent` (1em of `cmr12`).
#[test]
fn s5_8_indentation() {
    let name = "indents.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    for (m, x) in [
        ("P3q", 83.706),
        ("Pf5q", 108.649),
        ("P7q", 83.706),
        ("T9q", 138.572),
        ("Sp11q", 83.706),
        ("P12q", 166.480),
        ("P15q", 119.606),
    ] {
        assert_x(&p, name, m, x);
    }
}

/// SPEC §5.8: `quote` is a `\list`: its skips are the class's `\@listI`, not the
/// preamble's `\topsep`/`\parsep` (which `\normalsize` resets).
#[test]
fn s5_8_quote_takes_the_class_listi() {
    assert_gap("quote_listi.tex", "Z2q", "Q3q", 25.903);
    assert_gap("quote_listi.tex", "Z4q", "P5q", 25.903);
}

/// SPEC §5.7: two-column standard classes are `\sloppy` with `\emergencystretch` 3em of
/// the normal font (35.25pt at 12pt) and `\parindent` 1em: the lines break as
/// pdflatex's.
#[test]
fn s5_7_two_column_sloppy_12pt() {
    assert_gap("twocol12_sloppy.tex", "P1q", "Z2q", 130.012);
    assert_gap("twocol12_sloppy.tex", "P3q", "Z4q", 57.783);
}

/// SPEC §6.3 item 5: revtex balances the last page's columns (ltxgrid's
/// `\balance@two`): the first column ends where the bisection splits, both columns are
/// set to the taller part's height.
#[test]
fn s6_3_revtex_last_page_balanced() {
    let name = "revtex_balance.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    assert_eq!(p.len(), 1);
    assert_gap(name, "P1q", "P7q", 358.655);
    assert_gap(name, "P8q", "P13q", 356.264);
    let (_, top) = marker(&p, "P1q");
    let (_, z7) = marker(&p, "Z7q");
    assert!((z7 - top).abs() < 0.01, "{z7} {top}");
    assert_x(&p, name, "P8q", 326.976);
}

/// SPEC §5.2: a minipage starts in `\if@minipage`: the `verbatim` at its top adds no
/// `\topsep`, and `\end{minipage}`'s `\unskip` removes the closing one (lshort's
/// examples).
#[test]
fn s5_2_minipage_top_and_end_skips() {
    assert_gap("minipage_verbatim.tex", "AAq", "BBq", 23.910);
}

/// SPEC §7.1: right after its heading the bibliography's first item is `\@nbitem`
/// (no `\topsep`); the kernel's list ends with `\@topsepadd`, natbib's `\bibcleanup`
/// takes it back.
#[test]
fn s7_1_bibliography_list_skips() {
    // keep: \Large heading to 10pt text: pdftotext's yMax is 0.1933 of the size below each
    // baseline, so the baseline gap is the yMax gap plus 0.847bp
    assert_gap("bib_after_heading.tex", "References", "Firstq", 21.818);
    assert_gap("bib_after_heading.tex", "Secondq", "BBBq", 21.918);
    assert_gap(
        "bib_after_heading_natbib.tex",
        "References",
        "Firstq",
        21.818,
    );
    assert_gap("bib_after_heading_natbib.tex", "Secondq", "BBBq", 11.955);
}

/// SPEC §5.7: the standard `\@maketitle` sets an author as a `tabular[t]{c}` (a row
/// per `\\`), and its `center` ends with `\topsep` + `\partopsep`.
#[test]
fn s5_7_title_author_rows() {
    assert_gap("title_author_rows.tex", "Philip", "xyq", 27.895);
    // keep: \large date to 10pt text: the yMax gap (36.474bp) plus 0.385bp
    assert_gap("title_author_rows.tex", "Dq", "Zq", 36.859);
}

/// SPEC §5.6: a `\\` that ends a top-level amsmath display or `eqnarray` sets one more,
/// empty (numbered) row; `\\[len]` there is a `\noalign{\vskip len}` below the row; an
/// inner `aligned` ends with `\crcr` (no extra row).
#[test]
fn s5_6_amsmath_trailing_row_and_row_skip() {
    let name = "amsmath_rows.tex";
    assert_gap(name, "B2q", "A3q", 58.779);
    assert_gap(name, "B4q", "A5q", 62.765);
    assert_gap(name, "B6q", "A7q", 76.712);
    assert_gap(name, "B8q", "A9q", 62.765);
    assert_gap(name, "B10q", "A11q", 58.780);
    assert_gap(name, "B12q", "A13q", 29.888);
}

/// SPEC §4.5: `\vspace` after a space in a paragraph keeps that space before its
/// `\vadjust` (`\@bsphack`..`\@esphack`): a line break at the space puts the skip
/// after the next line.
#[test]
fn s4_5_vspace_in_a_paragraph_after_a_space() {
    let name = "vspace_in_par.tex";
    assert_gap(name, "Z2q", "Z3q", 21.918);
    assert_gap(name, "Z3q", "P4q", 11.955);
}

/// SPEC §5.8: amsthm's `\qed` is `\unskip\penalty9999\hbox{}\nobreak\hfill\quad□`: the
/// last word goes to a line of its own with the symbol when that is the better break.
#[test]
fn s5_8_amsthm_qed_penalty() {
    assert_gap("amsthm_qed.tex", "Pf1q", "Z2q", 13.55);
    assert_gap("amsthm_qed.tex", "Z2q", "P3q", 22.515);
}

/// SPEC §6.3 item 5: the column that ends a revtex document keeps its last skip (a
/// list's `\@endparenv`) and the last line's depth when ltxgrid balances the page, and
/// revtex's heading skips are exactly `0.8cm`/`0.5cm`.
#[test]
fn s6_3_revtex_balance_keeps_the_last_skip() {
    let name = "revtex_balance_tail.tex";
    assert_gap(name, "P2q", "Z3q", 47.821);
    assert_gap(name, "Ia6q", "Z9q", 67.871);
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    assert_x(&p, name, "Ia6q", 341.92);
}

/// SPEC §6.3: one-column `IEEEtran` starts the document with `\prevdepth` −1000pt, so a
/// `\vspace*` at the start is followed by no interline glue.
#[test]
fn s6_3_ieeetran_vspace_star_at_the_start() {
    let Some(p) = pages(&fixture("ieeetran_vspace_star.tex")) else {
        return;
    };
    // keep: pdflatex: P1q's yMax 78.366bp; Times (IEEEtran) puts yMax 2.152bp under the
    // baseline (`difftest --doc` agrees to 0.05bp); without the -1000pt the line
    // would be 5.06pt lower (its \baselineskip glue)
    let (_, y) = marker(&p, "P1q");
    let b = bp(y);
    assert!((b - 76.214).abs() < 0.05, "{b}");
    assert_gap("ieeetran_vspace_star.tex", "P1q", "P3q", 11.955);
}

/// SPEC §6.1, §5.6: `\linespread{1.3}` multiplies `\baselineskip` with TeX's
/// arithmetic (15.60004pt) and the amsmath rows' strut follows it.
#[test]
fn s6_1_linespread_display_strut() {
    let name = "linespread_display.tex";
    assert_gap(name, "B3q", "A4q", 51.008);
    assert_gap(name, "A4q", "Z5q", 93.251);
}

/// SPEC §5.8: the first `\item` of a trivlist right after a heading is `\@nbitem`
/// (`\@outerparskip − \parskip`): a theorem or `flushright` adds nothing to the
/// heading's after-skip, the paragraph inside still gets its `\parskip`; a `quote`
/// adds `\@outerparskip − \parsep`.
#[test]
fn s5_8_trivlist_first_item_after_a_heading() {
    let name = "heading_nbitem.tex";
    assert_gap(name, "Sss3q", "T4q", 25.156);
    assert_gap(name, "T4q", "C6q", 62.806);
    assert_gap(name, "C6q", "Q9q", 77.252);
    assert_gap(name, "Q9q", "P10q", 30.386);
}

/// SPEC §5.8: `\@sect` puts the heading's mark after its title, so the glue after the
/// mark is no page break: page 3 ends before `\section` (at its `\addpenalty`) and its
/// `\flushbottom` glue stretches as pdflatex's (a generated `floats` document).
#[test]
fn s5_8_heading_mark_after_the_title() {
    assert_gap("heading_mark_page.tex", "P10q", "P11q", 153.076);
}

/// SPEC §5.8: `\addpenalty` after a skip leaves the last line's depth between two list
/// ends (`\vskip-(L+d)\penalty\vskip d\vskip L`); page 3 breaks where pdflatex's does
/// (a generated `vspace` document).
#[test]
fn s5_8_addpenalty_keeps_the_depth() {
    assert_gap("addpenalty_depth.tex", "B61q", "A62q", 43.836);
}

/// SPEC §6.2: a paragraph that starts after a heading keeps `\clubpenalty` 10000 after
/// a display (TeX resumes it without `\everypar`), so the line after the display is no
/// breakpoint and the `\flushbottom` column ends at the display (a generated `floats`
/// document).
#[test]
fn s6_2_club_penalty_survives_a_display() {
    assert_gap("display_club.tex", "P19q", "P21q", 252.943);
}

/// floats.md §F.4 (SPEC §6.3): the output routine's `\addpenalty` after a float not
/// placed here lies before the held page's last skip (`\vskip-L\penalty\vskip L`,
/// no depth in `\output`), so the column still takes the next line (a generated
/// `floats` document).
#[test]
fn s6_3_float_point_addpenalty_before_the_skip() {
    assert_gap("float_addpenalty_skip.tex", "P22q", "W24q", 365.828);
}

/// SPEC §5.6: amsart is `leqno`, but an unnumbered `\[..\]` has no `\leqno` box, so
/// after a short line it takes the short skips (TeX §1203's `l` is only set by a
/// number on the left); after a long line the long ones.
#[test]
fn s5_6_leqno_class_unnumbered_display_takes_short_skips() {
    assert_gap("ams_display_short.tex", "P1q", "A1q", 47.92);
    assert_gap("ams_display_short.tex", "A1q", "A2q", 28.169);
    assert_gap("ams_display_short.tex", "A2q", "A3q", 47.921);
}

/// SPEC §6.5: amsmath scales cmex with the size (its own `<-8>cmex7..` font shape, as
/// amsfonts'): a `\displaystyle\sum` in a 12pt line is taller than cmex10's (the
/// exercises of a 12pt book).
#[test]
fn s6_5_amsmath_scales_cmex() {
    assert_gap("amsmath_cmex.tex", "P1q", "E1q", 32.855);
    assert_gap("amsmath_cmex.tex", "E1q", "E2q", 57.451);
    assert_gap("amsmath_cmex.tex", "E2q", "E3q", 34.559);
}

/// SPEC §3.2, §5.7: `\item[]\leavevmode\vskip 3pt` leaves an empty line, and an `\hbox`
/// after the blank line is a box on the vertical list, without `\parskip` (exam's
/// `\samplefoot`).
#[test]
fn s5_7_leavevmode_line_and_vertical_hbox() {
    assert_gap("samplefoot_leavevmode.tex", "P1q", "M1q", 41.843);
    assert_gap("samplefoot_leavevmode.tex", "M1q", "A1q", 24.409);
}

/// SPEC §5.8: a declaration between `\begin{trivlist}` and the first `\item` holds for
/// the list (`\footnotesize`: a 9.5pt line pitch).
#[test]
fn s5_8_list_declaration_before_the_first_item() {
    assert_gap("list_predecl.tex", "A1q", "A2q", 9.465);
}

/// SPEC §5.2: a float body is in LaTeX's `\if@minipage` state (`\@floatboxreset`'s
/// `\@setminipage`): a `center` at its top adds no `\topsep` (only its end skip before
/// the caption). Every revtex figure in arXiv 2607.26707v3 was 10pt too tall.
#[test]
fn s5_2_center_at_float_top_adds_no_topsep() {
    assert_gap("float_center.tex", "Alpha", "Pzero", 31.82);
}

/// SPEC §6.3: `\pagebreak[3]` inside a paragraph is `\vadjust{\penalty-301}`: the page
/// breaks after the line holding the request (diffyqs' chapter 7 overflowed by a page).
#[test]
fn s6_3_pagebreak_in_paragraph_is_vadjust() {
    let Some(p) = pages(&fixture("pagebreak_vadjust.tex")) else {
        return;
    };
    assert_eq!(marker(&p, "A37q").0, 0);
    assert_eq!(marker(&p, "end").0, 1, "the paragraph's rest starts page 2");
    assert_eq!(marker(&p, "N38q").0, 1);
}

/// SPEC §6.3 item 5: revtex's `\onecolumngrid` balances the page so far and continues
/// in one column on the same page (ltxgrid), as pdflatex.
#[test]
fn s6_3_onecolumngrid_continues_the_page() {
    let Some(p) = pages(&fixture("grid_switch.tex")) else {
        return;
    };
    assert_eq!(marker(&p, "W3q").0, 0);
    let g = gap(&p, "P1q", "W3q");
    assert!(
        (g - 47.82).abs() < 0.05,
        "P1q→W3q {g:.3}bp, pdflatex 47.82bp"
    );
}

/// SPEC §5.8 (tables): an `X` in a `\multicolumn` takes tabularx's width (with no `X`
/// template, the width that makes its row the target), `\hfill` in an `l` cell beats
/// the template's `\hfil`, a tabularx without `X` keeps its natural width, and
/// `\\ [len]` in a tabular takes its argument after the space.
#[test]
fn s5_8_tabularx_multicolumn_x_and_cells() {
    let name = "tabularx_multicolumn_x.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    for (a, b, g) in [
        ("H1q", "Z4q", 35.865),
        ("H5q", "Z8q", 35.865),
        ("B12q", "C13q", 21.918),
    ] {
        let x = gap(&p, a, b);
        assert!((x - g).abs() < 0.05, "{a}→{b} {x:.3}bp, pdflatex {g:.3}bp");
    }
    for (m, x) in [("R2q", 459.906), ("L9q", 264.515), ("N11q", 173.356)] {
        assert_x(&p, name, m, x);
    }
}

/// SPEC §5.8 (titlesec, enumitem), §6: titlesec ends the title with a `\strut` and sets
/// `\titlerule` under it with no interline glue, and an unstarred `\titlespacing` indents
/// the next paragraph; enumitem's `after=\strut` deepens the last item's line; `\strut`
/// is .7/.3 of the `\baselineskip`.
#[test]
fn s5_8_titlesec_struts_rule_and_list_after() {
    let name = "titlesec_strut_rule.tex";
    for (a, b, g) in [
        ("P1q", "V3q", 58.929),
        ("B5q", "T7q", 55.741),
        ("I8q", "N9q", 15.442),
        ("I11q", "N12q", 15.442),
    ] {
        assert_gap(name, a, b, g);
    }
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    for m in ["V3q", "T7q"] {
        assert_x(&p, name, m, 120.443);
    }
}

/// SPEC §5.8 (titlesec), §6: a titlesec format starts from `\normalsize` (the class's
/// `\large` subsection is not kept), the default format's title strut, an `after` code
/// with `\vspace` and `\rule` (a paragraph without indent, beginning with the title's
/// strut), and `\strut` in a fraction, at a paragraph's start and after `\large`.
#[test]
fn s5_8_titlesec_after_code_and_struts() {
    let name = "titlesec_after_code.tex";
    for (a, b, g) in [
        ("P1q", "T2q", 57.556),
        ("P4q", "P5q", 50.512),
        ("P5q", "M6q", 17.977),
        ("M6q", "V7q", 11.955),
        ("V7q", "W8q", 14.346),
    ] {
        assert_gap(name, a, b, g);
    }
}

/// SPEC §6.2: geometry's `scale=0.90` makes the text block 0.9 of the paper, centred.
#[test]
fn s6_2_geometry_scale() {
    let name = "geometry_scale.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    assert_x(&p, name, "L1q", 29.766);
    let g = gap(&p, "L1q", "Z2q");
    assert!(
        (g - 28.892).abs() < 0.05,
        "L1q→Z2q {g:.3}bp, pdflatex 28.892bp"
    );
}

/// SPEC §6.2: geometry's `hmarginratio`/`vmarginratio` (1:1) with `scale` and
/// `bindingoffset`: the text block of a two-sided report where pdflatex puts it (the
/// first baseline is 1in + `\topmargin` -3.63913pt + 12pt + 25pt + `\topskip` 10pt).
#[test]
fn s6_2_geometry_margin_ratios() {
    let name = "geometry_ratio.tex";
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    assert_x(&p, name, "L1q", 86.811);
    let (_, y) = marker(&p, "L1q");
    assert!(
        (y - 115.631).abs() < 0.05,
        "L1q baseline {y:.3}pt, pdflatex 115.631pt"
    );
    let g = gap(&p, "L1q", "Z2q");
    assert!(
        (g - 23.910).abs() < 0.05,
        "L1q→Z2q {g:.3}bp, pdflatex 23.910bp"
    );
}

/// SPEC §5.6, §5.7: a caption is set at `\normalsize` whatever size the float body
/// declared (`\@caption`), and amsfonts' `\checkmark` is a symbol in a formula and in
/// text (`\mathhexbox`), so its column has the symbol's width.
#[test]
fn s5_7_caption_resets_size_and_checkmark() {
    let name = "caption_size_checkmark.tex";
    for (a, b, g) in [("R2q", "R4q", 9.465), ("C6q", "E7q", 23.910)] {
        assert_gap(name, a, b, g);
    }
    let Some(p) = pages(&fixture(name)) else {
        return;
    };
    assert_x(&p, name, "X3q", 320.843);
    assert_x(&p, name, "X5q", 320.843);
}
