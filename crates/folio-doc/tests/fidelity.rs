//! Layout spec tests for the page and spacing rules checked against pdflatex on real
//! papers (alpha.2 fidelity): `\flushbottom` (SPEC §6.3 item 1), bottom-float depth,
//! float pages with the preamble's `\@fpsep` (floats.md §F.11), `H` floats, displays
//! that start in vertical mode (§5.6), lists after headings and theorem skips (§5.8),
//! fancyhdr's defaults, `\addcontentsline` switched off, listings (§5.8), and the chapter
//! heads of the book classes (§5.7, §6.3).
#![allow(clippy::unwrap_used, clippy::default_trait_access)]

use folio_diag::{DiagSink, SourceMap};
use folio_doc::tree::{ColorDecl, LstContent, Node};
use folio_layout::{FileKind, FileResolver, GlueSign, Node as L, Order, Scaled, Whatsit};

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

/// The text block of a page: the `\vbox to\textheight` between the head and the foot.
fn text_block(p: &folio_layout::PageBox) -> &folio_layout::BoxNode {
    let inner = p
        .content
        .list
        .iter()
        .find_map(|n| match n {
            L::VList(b) => Some(b),
            _ => None,
        })
        .unwrap();
    inner
        .list
        .iter()
        .filter_map(|n| match n {
            L::VList(b) | L::HList(b) => Some(b),
            _ => None,
        })
        .nth(1)
        .unwrap()
}

/// The baselines (from the top of the block) of the boxes directly in a ragged text
/// block (its finite glue at natural size).
fn baselines(b: &folio_layout::BoxNode) -> Vec<Scaled> {
    let mut y = Scaled::ZERO;
    let mut out = Vec::new();
    for n in &b.list {
        match n {
            L::Glue(g) => y += g.spec.width,
            L::Kern(k) => y += k.width,
            L::HList(h) | L::VList(h) => {
                out.push(y + h.height);
                y += h.height + h.depth;
            }
            L::Rule(r) => y += r.height.unwrap_or_default() + r.depth.unwrap_or_default(),
            _ => {}
        }
    }
    out
}

fn near(a: Scaled, pt: f64) -> bool {
    (f64::from(a.0) / 65536.0 - pt).abs() < 0.02
}

const PARAS: &str = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
    omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon.\n\n";

/// SPEC §6.3 item 1: under `\flushbottom` the text block's own glue is set to fill
/// `\textheight`; under `\raggedbottom` (article's default) the `.0001fil` takes it.
#[test]
fn s6_3_flushbottom_sets_the_page_glue() {
    let doc = |flush: &str| {
        format!(
            "\\documentclass{{article}}{flush}\\setlength{{\\parskip}}{{0pt plus 4pt}}\
             \\begin{{document}}{}\\end{{document}}",
            PARAS.repeat(40)
        )
    };
    let Some(p) = pages(&doc("\\flushbottom")) else {
        return;
    };
    let tb = text_block(&p[0]);
    assert_eq!(tb.glue_set.sign, GlueSign::Stretching);
    assert_eq!(
        tb.glue_set.order,
        Order::Normal,
        "finite glue fills the page"
    );
    let p = pages(&doc("")).unwrap();
    let tb = text_block(&p[0]);
    assert_eq!(tb.glue_set.order, Order::Fil, "\\raggedbottom");
    let p = pages(&doc("\\flushbottom\\raggedbottom")).unwrap();
    assert_eq!(
        text_block(&p[0]).glue_set.order,
        Order::Fil,
        "the last one wins"
    );
}

/// SPEC §6.3 item 1 (`\@cflb`): a bottom float's depth counts in the column, so the
/// page with text and a deep bottom float is not overfull.
#[test]
fn s6_3_bottom_float_depth_counts() {
    let src = format!(
        "\\documentclass{{article}}\\flushbottom\\begin{{document}}{}\
         \\begin{{figure}}[b]\\centering\\raisebox{{-2cm}}{{\\rule{{2cm}}{{3cm}}}}\
         \\caption{{F.}}\\end{{figure}}{}\\end{{document}}",
        PARAS.repeat(2),
        PARAS.repeat(12)
    );
    let Some(p) = pages(&src) else {
        return;
    };
    let tb = text_block(&p[0]);
    assert_ne!(tb.glue_set.sign, GlueSign::Shrinking, "{:?}", tb.glue_set);
}

/// floats.md §F.11 item 10: `\setlength{\@fpsep}{\textheight}` puts one float per float
/// page.
#[test]
fn s6_3_floats_fpsep_from_the_preamble() {
    let doc = |fpsep: &str| {
        format!(
            "\\documentclass{{article}}\\makeatletter{fpsep}\\makeatother\\begin{{document}}x\
             \\begin{{figure}}[p]\\rule{{1cm}}{{6cm}}\\end{{figure}}\
             \\begin{{figure}}[p]\\rule{{1cm}}{{6cm}}\\end{{figure}}\\end{{document}}"
        )
    };
    let Some(two) = pages(&doc("\\setlength{\\@fpsep}{\\textheight}")) else {
        return;
    };
    let one = pages(&doc("")).unwrap();
    assert_eq!(one.len(), 2, "both floats on one float page");
    assert_eq!(two.len(), 3, "one float per float page");
}

/// floats.md §F.11 item 11: with flafter a `[t]` float does not go to the top of the
/// page where it appears.
#[test]
fn s6_3_floats_flafter_no_top_on_this_page() {
    let doc = |pkg: &str| {
        format!(
            "\\documentclass{{article}}{pkg}\\begin{{document}}Text.\
             \\begin{{table}}[t]\\rule{{1cm}}{{1cm}}\\end{{table}}More.\\end{{document}}"
        )
    };
    let Some(plain) = pages(&doc("")) else {
        return;
    };
    let after = pages(&doc("\\usepackage{flafter}")).unwrap();
    assert_eq!(plain.len(), 1);
    assert_eq!(after.len(), 2, "the table waits for a later page");
}

/// floats.md §F.11 item 6: an `H` float is `\vskip\intextsep \box \vskip\intextsep`
/// without penalties: the next line gets `\baselineskip` glue after the box.
#[test]
fn s6_3_floats_here_float_gets_interline_glue() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{float}\\begin{document}Before.\
         \\begin{figure}[H]\\centering\\rule{1cm}{1cm}\\end{figure}After.\\end{document}",
    ) else {
        return;
    };
    let tb = text_block(&p[0]);
    let pens = tb
        .list
        .iter()
        .filter(|n| matches!(n, L::Penalty(_)))
        .count();
    assert_eq!(pens, 0, "no penalties around the float");
    let ys = baselines(tb);
    let fig = tb
        .list
        .iter()
        .filter_map(|n| match n {
            L::VList(b) | L::HList(b) => Some(b),
            _ => None,
        })
        .nth(1)
        .unwrap();
    // After.'s baseline: \intextsep, then \baselineskip from the float's depth
    let after = ys[2] - (ys[1] + fig.depth);
    assert!(near(after, 12.0 + 12.0), "{after:?}");
}

/// SPEC §5.6: a display that starts in vertical mode starts a paragraph whose line
/// (the indentation box) comes first (amsmath's `\[`, a plain `$$`).
#[test]
fn s5_6_display_in_vertical_mode_keeps_the_empty_line() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{amsmath}\\begin{document}Text gy.\n\n\
         \\[ x = y \\]\nAfter.\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    // the text, the empty line (\parskip 0 plus 1pt, \baselineskip), the display
    assert_eq!(ys.len(), 4, "{ys:?}");
    assert!(near(ys[1] - ys[0], 12.0), "{ys:?}");
}

/// SPEC §5.8: the first item of a list right after a heading is `\@nbitem`
/// (`\addvspace{\@outerparskip − \parsep}`), so it is the heading's after-skip, not the
/// list's top skip, that separates them.
#[test]
fn s5_8_list_after_heading_is_nbitem() {
    let Some(p) = pages(
        "\\documentclass{article}\\begin{document}\\section{One}\
         \\begin{itemize}\\item First.\\end{itemize}\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    // pdflatex: 5.90276 (2.3ex − \parsep) + \parskip 4pt + \baselineskip glue
    // 5.05556 + the item's height 6.94444
    assert!(near(ys[1] - ys[0], 21.90276), "{ys:?}");
}

/// SPEC §5.8: amsthm theorems are separated by `\topsep` alone.
#[test]
fn s5_8_amsthm_theorem_preskip_is_topsep() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{amsthm}\\newtheorem{thm}{Theorem}\
         \\begin{document}Text.\\begin{thm}Claim.\\end{thm}\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    // \topsep 8pt plus 2pt minus 4pt, then \baselineskip glue 12 − 1.94444 − 6.83331
    assert!(near(ys[1] - ys[0], 8.0 + 12.0), "{ys:?}");
}

/// SPEC §5.8: a blank line right after `\begin{thm}` or `\begin{proof}` does not end
/// the run-in head's line: head and body share one line, as in pdflatex.
#[test]
fn s5_8_theorem_blank_line_after_head_runs_in() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{amsthm}\\newtheorem{thm}{Theorem}\
         \\begin{document}\\begin{thm}\n\nClaim.\\end{thm}\
         \\begin{proof}\n\nEasy.\\end{proof}\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    assert_eq!(ys.len(), 2, "one line each: {ys:?}");
}

/// SPEC §4.5: `\vspace` at the end of a paragraph (horizontal mode) still adds to the
/// `\addvspace` of the heading after it (`\vadjust{\vskip #1\vskip\z@skip}`): the
/// gap is 5pt smaller than without it (pdflatex: 20.9pt against 25.9pt).
#[test]
fn s4_5_vspace_in_paragraph_adds_to_heading_skip() {
    let gap = |v: &str| {
        let p = pages(&format!(
            "\\documentclass{{article}}\\begin{{document}}\\paragraph{{A.}} Text.\n{v}\n\\paragraph{{B.}} More.\\end{{document}}"
        ))?;
        let ys = baselines(text_block(&p[0]));
        Some(ys[1] - ys[0])
    };
    let (Some(plain), Some(neg)) = (gap(""), gap("\\vspace{-5pt}")) else {
        return;
    };
    assert!(near(plain - neg, 5.0), "{plain:?} {neg:?}");
}

/// SPEC §5.3, D-100: `\renewcommand\baselinestretch` inside a group ends with the group;
/// the paragraphs after it keep the 12pt leading of 10pt type.
#[test]
fn s5_3_baselinestretch_in_a_group_is_local() {
    let Some(p) = pages(
        "\\documentclass{article}\\begin{document}\\noindent{\\renewcommand\\baselinestretch{.9}\
         \\textsc{Abstract:}} text.\n\nOne two three four five six seven eight nine ten eleven \
         twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty more words \
         to fill a second line of the paragraph.\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    assert!(near(ys[2] - ys[1], 12.0), "{ys:?}");
}

/// SPEC §7.1: natbib's `\bibsep` set by the document separates the bibliography items
/// (0pt: one line pitch, 12pt, from item to item).
#[test]
fn s7_1_bibsep_from_the_preamble() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{natbib}\\setlength{\\bibsep}{0pt}\
         \\begin{document}\\begin{thebibliography}{9}\\bibitem{a} A.\\bibitem{b} B.\
         \\end{thebibliography}\\end{document}",
    ) else {
        return;
    };
    let ys = baselines(text_block(&p[0]));
    let n = ys.len();
    assert!(near(ys[n - 1] - ys[n - 2], 12.0), "{ys:?}");
}

/// SPEC §5.8 (list skips): a preamble `\itemsep` does not reach first-level lists (the
/// class's `\normalsize` resets `\@listi` to `\@listI`: 12 + 4 + 4 = 20pt from item to
/// item), unless a style redefined `\normalsize` without that (12 + 20 + 4 = 36pt).
#[test]
fn s5_8_first_level_list_skips_from_list_i() {
    let pitch = |pre: &str| {
        let p = pages(&format!(
            "\\documentclass{{article}}\\makeatletter{pre}\\setlength{{\\itemsep}}{{20pt}}\
             \\makeatother\\begin{{document}}\\begin{{itemize}}\\item A\\item B\\end{{itemize}}\
             \\end{{document}}"
        ))?;
        let ys = baselines(text_block(&p[0]));
        Some(ys[1] - ys[0])
    };
    let (Some(class), Some(kept)) = (
        pitch(""),
        pitch("\\renewcommand\\normalsize{\\@setfontsize\\normalsize\\@xpt\\@xiipt}"),
    ) else {
        return;
    };
    assert!(near(class, 20.0), "{class:?}");
    assert!(near(kept, 36.0), "{kept:?}");
}

/// SPEC §4.1: keyval's `\setkeys` prints nothing; `\hoffset` moves the text block.
#[test]
fn s4_1_setkeys_is_silent_and_hoffset_moves_the_block() {
    let Some(p) = pages(
        "\\documentclass{article}\\begin{document}A\\setkeys{Gin}{width=1pt}B\\end{document}",
    ) else {
        return;
    };
    let mut s = String::new();
    glyphs(&text_block(&p[0]).list, &mut s);
    assert_eq!(s, "AB");
    let Some(q) = pages(
        "\\documentclass{article}\\setlength{\\hoffset}{-1in}\\begin{document}A\\end{document}",
    ) else {
        return;
    };
    let shift = |pb: &folio_layout::PageBox| {
        pb.content
            .list
            .iter()
            .find_map(|n| match n {
                L::VList(b) => Some(b.shift),
                _ => None,
            })
            .unwrap_or_default()
            + pb.x
    };
    assert!(
        near(shift(&p[0]) - shift(&q[0]), 72.27),
        "{:?}",
        shift(&q[0])
    );
}

/// SPEC §4.1: `\let\oldthebibliography=\thebibliography` and a renewed
/// `thebibliography` around `\begin{oldthebibliography}` keep the bibliography (its
/// citations resolve).
#[test]
fn s4_1_let_environment_alias_keeps_the_bibliography() {
    let (doc, _, _) = build(
        "\\documentclass{article}\\let\\oldthebibliography=\\thebibliography\
         \\let\\endoldthebibliography=\\endthebibliography\
         \\renewenvironment{thebibliography}[1]{\\begin{oldthebibliography}{#1}\\small}\
         {\\end{oldthebibliography}}\\begin{document}\\cite{k}\
         \\begin{thebibliography}{9}\\bibitem{k} K.\\end{thebibliography}\\end{document}",
    );
    assert!(
        format!("{:?}", doc.body).contains("Bibliography("),
        "no bibliography"
    );
}

/// SPEC §5.8 (fancyhdr): loading the package sets its default fields, so
/// `\pagestyle{fancy}` with only `\fancyhead{}` still prints the page number.
#[test]
fn s5_8_fancyhdr_defaults_print_the_page_number() {
    let (doc, _, _) = build(
        "\\documentclass{article}\\usepackage{fancyhdr}\\pagestyle{fancy}\\fancyhead{}\
         \\begin{document}x\\end{document}",
    );
    let f = &doc.settings.fancy;
    assert!(f
        .foot
        .iter()
        .any(|(k, v)| k == "C" && format!("{v:?}").contains("Page")));
    // `\fancyhead{}` replaces every head field
    for pos in ['L', 'C', 'R'] {
        let last = f.head.iter().rev().find(|(k, _)| k.contains(pos));
        assert!(
            last.is_none_or(|(_, v)| v.is_empty()),
            "{pos}: {:?}",
            f.head
        );
    }
}

/// SPEC §5.8 (contents): `\renewcommand{\addcontentsline}[3]{}` stops contents entries
/// until `\addcontentsline` is `\let` to a writing macro again.
#[test]
fn s5_8_addcontentsline_switched_off() {
    let (doc, _, _) = build(
        "\\documentclass{article}\\makeatletter\\let\\myacl\\addcontentsline\\makeatother\
         \\begin{document}\\renewcommand{\\addcontentsline}[3]{}\\section{Hidden}\
         \\let\\addcontentsline\\myacl\\section{Shown}\\end{document}",
    );
    let titles: Vec<String> = doc.toc.iter().map(|e| e.plain.clone()).collect();
    assert_eq!(titles, vec!["Shown".to_string()]);
}

fn listing(doc: &folio_doc::Document) -> &folio_doc::tree::Listing {
    doc.body
        .iter()
        .find_map(|n| match n {
            Node::Listing(l) => Some(l.as_ref()),
            _ => None,
        })
        .unwrap()
}

/// SPEC §5.8 (listings): `\lstset`, `\lstdefinestyle` and `\lstdefinelanguage` keys
/// resolve in order and split lines into keyword, comment and string pieces.
#[test]
fn s5_8_listings_keys_and_pieces() {
    let (doc, _, _) = build(
        "\\documentclass{article}\\usepackage{listings,xcolor}\
         \\lstdefinelanguage{toy}{keywords={def, by}, sensitive=true, morecomment=[l]{--},\
           morestring=[b]\"}\
         \\lstset{basicstyle=\\ttfamily\\small, keywordstyle=\\color{blue}\\bfseries,\
           columns=fullflexible}\
         \\lstdefinestyle{boxed}{language=toy, frame=single, backgroundcolor=\\color{yellow}}\
         \\begin{document}\n\\begin{lstlisting}[style=boxed]\n\
         def x := by \"a b\" -- note\n\\end{lstlisting}\n\\end{document}",
    );
    let l = listing(&doc);
    assert_eq!(l.frame, [true; 4]);
    assert!(l.background.is_some());
    assert_eq!(l.columns, 'u');
    let segs = &l.lines[0];
    let code = |i: usize| match &segs[i].content {
        LstContent::Code(t) => t.clone(),
        LstContent::Tex(_) => String::new(),
    };
    assert_eq!(code(0), "def");
    assert!(segs[0]
        .style
        .iter()
        .any(|n| matches!(n, Node::Color(ColorDecl::Text(_)))));
    let texts: Vec<String> = (0..segs.len()).map(code).collect();
    assert!(texts.contains(&"\"a␣b\"".to_string()), "{texts:?}");
    assert_eq!(texts.last().unwrap(), "-- note");
}

/// SPEC §5.8 (listings): a framed listing with a background draws filled rectangles in
/// each line and touching lines.
#[test]
fn s5_8_listings_frame_and_background_fills() {
    let Some(p) = pages(
        "\\documentclass{article}\\usepackage{listings,xcolor}\\begin{document}Text.\
         \\begin{lstlisting}[frame=single,backgroundcolor=\\color{yellow}]\na\nb\n\
         \\end{lstlisting}\\end{document}",
    ) else {
        return;
    };
    let tb = text_block(&p[0]);
    let lines: Vec<_> = tb
        .list
        .iter()
        .filter_map(|n| match n {
            L::HList(b) => Some(b),
            _ => None,
        })
        .collect();
    // Text., the top frame line, a, b, the bottom frame line
    assert_eq!(lines.len(), 5);
    let fills = |b: &folio_layout::BoxNode| {
        b.list
            .iter()
            .filter(|n| matches!(n, L::Whatsit(w) if matches!(w.as_ref(), Whatsit::Fill(_))))
            .count()
    };
    assert_eq!(fills(lines[2]), 3, "background and two side rules");
    assert_eq!(fills(lines[1]), 4, "and the top rule");
    assert!(near(lines[1].height, 3.4), "framesep + framerule");
}

/// The first baseline of the first page whose text block has boxes, from the block top.
fn first_baseline(src: &str, page: usize) -> Option<Scaled> {
    let p = pages(src)?;
    baselines(text_block(&p[page])).first().copied()
}

/// SPEC §6.3 item 1: `\clearpage` (a chapter's too) leaves `\prevdepth` at 0pt and
/// `\vspace*` keeps it, so the chapter head line gets its `\baselineskip` glue
/// (pdflatex: `\topskip` 10 + 50 + (25 - 14.40276) + 14.40276 = 85pt).
#[test]
fn s6_3_chapter_head_after_clearpage_gets_baselineskip() {
    let src = "\\documentclass{report}\\begin{document}\\chapter{Hello}text\\end{document}";
    let Some(b) = first_baseline(src, 0) else {
        return;
    };
    assert!(near(b, 85.0), "{b}");
}

/// SPEC §5.7: book-family chapter heads (pdflatex `\showoutput`): memoir's default
/// style with its own size table (`\huge` is 17.28/22pt: 10 + 50 + 10 + 12 = 82pt) and
/// KOMA-Script's one-line head (11 + 31.28 + 10.597 + 14.403 = 67.28pt).
#[test]
fn s5_7_book_family_chapter_heads() {
    let memoir = "\\documentclass{memoir}\\begin{document}\\chapter{Hello}text\\end{document}";
    let Some(b) = first_baseline(memoir, 0) else {
        return;
    };
    assert!(near(b, 82.0), "memoir {b}");
    let koma = "\\documentclass{scrbook}\\begin{document}\\chapter{Hello}text\\end{document}";
    let b = first_baseline(koma, 0).unwrap();
    assert!(near(b, 67.28), "scrbook {b}");
}

/// Whether the page box starts with a `\pagecolor` background (a colour push first).
fn has_background(p: &folio_layout::PageBox) -> bool {
    p.content.list.iter().take(3).any(|n| match n {
        L::HList(b) => b
            .list
            .iter()
            .any(|x| matches!(x, L::Whatsit(w) if matches!(**w, Whatsit::Color(_)))),
        _ => false,
    })
}

/// SPEC §5.9: `\pagecolor` colours the page it lands on and the following ones;
/// `\nopagecolor` ends it.
#[test]
fn s5_9_pagecolor_from_its_page_on() {
    let src = "\\documentclass{article}\\usepackage{xcolor}\\begin{document}A\\newpage\
               \\pagecolor{red}B\\newpage C\\newpage\\nopagecolor D\\end{document}";
    let Some(p) = pages(src) else {
        return;
    };
    let bg: Vec<bool> = p.iter().map(has_background).collect();
    assert_eq!(bg, [false, true, true, false]);
}

/// The glyphs of a list, recursively (cmr letters are ASCII).
fn glyphs(list: &[L], s: &mut String) {
    for n in list {
        match n {
            L::Glyph(g) => s.push(char::from(u8::try_from(g.ch).unwrap_or(b'?'))),
            L::HList(b) | L::VList(b) => glyphs(&b.list, s),
            _ => {}
        }
    }
}

/// floats.md §F.4: the `h` test of `\@addtocurcol` measures the page with its
/// footnotes (`\@specialoutput` adds `\ht\footins + \skip\footins` and the page depth
/// to `\@pageht`). Here the figure fits beside the text but not beside the text and the
/// footnote, so it goes to the next page and the text after it stays on page 1
/// (checked against pdflatex).
#[test]
fn s6_3_floats_here_test_counts_footnotes() {
    let src = format!(
        "\\documentclass{{article}}\\begin{{document}}Before\\footnote{{\\rule{{1pt}}{{200pt}}}}.\n\n\
         \\begin{{figure}}[h]\\rule{{1cm}}{{380pt}}\\end{{figure}}\n{PARAS}{PARAS}\\end{{document}}"
    );
    let Some(p) = pages(&src) else {
        return;
    };
    let mut first = String::new();
    glyphs(&p[0].content.list, &mut first);
    assert!(first.contains("Alpha"), "{first}");
    assert_eq!(p.len(), 2);
}
