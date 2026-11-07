//! Spec tests for the constructs that conference papers' style files use, found by
//! comparing real papers with pdflatex (synthetic documents only): natbib's
//! `\setcitestyle`/`\bibpunct` and the first `\bibliographystyle` (SPEC §7.1), TeX's box
//! specifications (§3.2), `\fontsize`, `\@setsize` and `\DeclareCaptionFont` (§5.3), the
//! kernel `list` environment and the name strings (§5.7), `\caption` outside a float,
//! wrapfig's environments without the package, caption's `labelsep` (§5.8) and aamas's
//! bibstrip (§5.7), `\frenchspacing` (§6.1), `IEEEtran`'s interword glue (§5.7),
//! acmart's sigconf data and addresses (§5.7),
//! parskip, caption's package options and outside-float recovery, titlesec's
//! `\titleclass` (§5.8). Float placement with footnotes is in `tests/fidelity.rs`.
#![allow(clippy::unwrap_used)]

use folio_doc::testing::{compile, compile_body};

#[test]
fn s7_1_setcitestyle_and_bibpunct_are_recorded() {
    let c = compile_body(
        "natbib",
        r"\setcitestyle{authoryear,round,citesep={;},aysep={,}}x",
    );
    let cs = &c.doc.settings.bib.cite_style;
    assert!(cs.contains(&("round".into(), String::new())), "{cs:?}");
    assert!(cs.contains(&("citesep".into(), ";".into())), "{cs:?}");
    assert!(cs.contains(&("aysep".into(), ",".into())), "{cs:?}");
    let c = compile_body("natbib", r"\bibpunct{[}{]}{,}{n}{}{,}x");
    let cs = &c.doc.settings.bib.cite_style;
    assert!(cs.contains(&("mode".into(), "n".into())), "{cs:?}");
    assert!(cs.contains(&("open".into(), "[".into())), "{cs:?}");
}

#[test]
fn s7_1_bibtex_reads_the_first_bibliographystyle() {
    let c = compile_body(
        "natbib",
        r"x\bibliographystyle{plainnat}\bibliographystyle{abbrvnat}",
    );
    let b = &c.doc.settings.bib;
    assert_eq!(b.style.as_deref(), Some("plainnat"));
    assert_eq!(b.punct_style.as_deref(), Some("abbrvnat"));
}

#[test]
fn s3_2_box_specifications() {
    let c = compile_body(
        "",
        r"\hbox to 2cm{\hss a\hss} \hbox to 3cm\bgroup\hss b\hss\egroup \vbox to 1cm{c\vss}",
    );
    let t = c.tree();
    assert!(
        t.contains(r#"Make { width: Some(LengthExpr("2cm")), pos: 's' }"#),
        "{t}"
    );
    assert!(
        t.contains(r#"Make { width: Some(LengthExpr("3cm")), pos: 's' }"#),
        "{t}"
    );
    assert!(
        t.contains(r#"VBox { top: false, to: Some(LengthExpr("1cm")) }"#),
        "{t}"
    );
    // no stray `to`: the specification is not text
    assert!(!c.plain().contains("to"), "{}", c.plain());
}

#[test]
fn s5_3_fontsize_and_setsize_select_an_exact_size() {
    let c = compile_body(
        "",
        r"{\fontsize{8}{9.5pt}\selectfont small} {\makeatletter\@setsize\normalsize{12pt}\xpt\@xpt x}",
    );
    let t = c.tree();
    // 8pt on 9.5pt; 10pt on 12pt
    assert!(t.contains("Exact { size: 524288, skip: 622592 }"), "{t}");
    assert!(t.contains("Exact { size: 655360, skip: 786432 }"), "{t}");
    assert!(!c.plain().contains("10"), "{}", c.plain());
}

#[test]
fn s5_7_name_strings_print_in_text() {
    let c = compile_body("", r"\textbf{\abstractname} and \refname");
    assert!(
        c.plain().contains("Abstract and References"),
        "{}",
        c.plain()
    );
}

#[test]
fn s5_7_kernel_list_narrows_both_sides() {
    let para = "Words of filler text that wrap over several lines of the page, and then \
                some more words to make the paragraph longer still, and more words.";
    let plain = compile_body("", para);
    let list = compile_body(
        "",
        &format!(
            r"\begin{{list}}{{}}{{\setlength{{\leftmargin}}{{3cm}}\setlength\rightmargin{{3cm}}}}\item[] {para}\end{{list}}"
        ),
    );
    let (Some(a), Some(b)) = (plain.lines(), list.lines()) else {
        return;
    };
    assert!(b.len() > a.len(), "{a:?} {b:?}");
}

#[test]
fn s5_8_declare_caption_font() {
    let c = compile_body(
        "caption",
        r"\DeclareCaptionFont{ten}{\fontsize{10pt}{12pt}\selectfont}\captionsetup{font=ten}
          \begin{figure}\caption{A caption.}\end{figure}",
    );
    assert!(!c.codes().contains(&"W0001"), "{:?}", c.codes());
    assert!(c
        .doc
        .settings
        .caption
        .iter()
        .any(|(k, _, v)| k == "#font:ten" && v.contains("fontsize")));
}

#[test]
fn s5_7_caption_outside_a_float_is_text() {
    let c = compile_body(
        "",
        r"\caption{Loose words.} \begin{figure}\caption{Kept}\end{figure}",
    );
    assert!(c.codes().contains(&"W0312"), "{:?}", c.codes());
    assert!(c.plain().contains("Loose words."), "{}", c.plain());
    // the float's caption is still number 1
    assert!(c.tree().contains("Figure 1"), "{}", c.tree());
}

#[test]
fn s5_8_wrapfigure_without_wrapfig_is_undefined() {
    let body = r"\begin{wrapfigure}{r}{3cm}inside\end{wrapfigure}";
    let without = compile_body("", body);
    assert!(!without.tree().contains("Wrap"), "{}", without.tree());
    assert!(without.plain().contains("inside"));
    let with = compile_body("wrapfig", body);
    assert!(with.tree().contains("Wrap"), "{}", with.tree());
}

#[test]
fn s5_8_icml_caption_label_ends_with_a_period() {
    let c = compile_body(
        "icml2026",
        r"\begin{figure}\centering x\caption{Words.}\end{figure}",
    );
    let Some(t) = c.text() else {
        return;
    };
    assert!(t.contains("Figure 1."), "{t}");
}

#[test]
fn s5_7_aamas_bibstrip_and_copyright_block() {
    let c = compile(
        r"\documentclass[sigconf,anonymous]{aamas}
\acmConference[C '26]{Proc.\ of the Conference}{May 1, 2026}{A City}{A. Editor (eds.)}
\copyrightyear{2026}\acmYear{2026}
\title{A Title}
\begin{document}
\begin{abstract}Abstract words.\end{abstract}
\keywords{one, two}
\maketitle
Body.
\end{document}",
    );
    let Some(t) = c.text() else {
        return;
    };
    assert!(t.contains("ACM Reference Format:"), "{t}");
    assert!(t.contains("IFAAMAS"), "{t}");
    assert!(t.contains("A. Editor (eds.)"), "{t}");
}

#[test]
fn s6_1_frenchspacing_drops_the_extra_space_after_sentences() {
    let body = "Aa. Bb. Cc. Dd. Ee. Ff. Gg. Hh. Ii. Jj. Kk. Ll. Mm. Nn. Oo. Pp. Qq. Rr. \
                Ss. Tt. Uu. Vv. Ww. Xx. Yy. Zz. Aa. Bb. Cc. Dd. Ee. Ff. Gg. Hh. Ii. Jj.";
    let wide = compile_body("", body);
    let french = compile_body("", &format!(r"\frenchspacing {body}"));
    assert!(french.doc.settings.french_spacing);
    assert!(french.codes().is_empty(), "{:?}", french.codes());
    if let (Some(a), Some(b)) = (wide.lines(), french.lines()) {
        // the narrower spaces fit more sentences on the first line
        let words = |l: &str| l.split_whitespace().count();
        assert!(words(&b[0]) > words(&a[0]), "{a:?} {b:?}");
    }
}

#[test]
fn s5_7_ieeetran_tunes_interword_glue_and_penalties() {
    let doc = |o: &str| {
        format!(
            "\\documentclass[{o}]{{IEEEtran}}\n\\begin{{document}}\n{}\n\\end{{document}}\n",
            "Some words of a sentence that goes on for a while to fill lines. ".repeat(12)
        )
    };
    let tuned = compile(&doc("conference"));
    let s = &tuned.doc.settings;
    assert_eq!(s.interword, Some([350, 500, 230, 375, 550, 230]));
    let has = |k: &str, v: &str| s.lengths.iter().any(|(n, e, _)| n == k && e.0 == v);
    assert!(has("#hyphenpenalty", "750sp") && has("#clubpenalty", "1000sp"));
    let plain = compile(&doc("conference,nofonttune"));
    assert_eq!(plain.doc.settings.interword, None);
    let soc = compile(&doc("journal,compsoc"));
    assert_eq!(
        soc.doc.settings.interword,
        Some([280, 470, 210, 305, 520, 210])
    );
    if let (Some(a), Some(b)) = (tuned.lines(), plain.lines()) {
        // 0.35em instead of Times' 0.25em: fewer words on the first line
        let words = |l: &str| l.split_whitespace().count();
        assert!(words(&a[0]) < words(&b[0]), "{a:?} {b:?}");
    }
}

#[test]
fn s5_7_acmart_sigconf_data() {
    let c = compile(
        "\\documentclass[sigconf,nonacm]{acmart}\n\\begin{document}\nText.\n\\end{document}\n",
    );
    let s = &c.doc.settings;
    assert!(s.french_spacing);
    let has = |k: &str, v: &str| s.lengths.iter().any(|(n, e, _)| n == k && e.0 == v);
    assert!(has("@sloppy", "0"), "{:?}", s.lengths);
    assert!(has("#clubpenalty", "10000sp") && has("#brokenpenalty", "10000sp"));
    assert!(has("@fptop", "0pt") && has("@fpsep", "8pt"));
    assert_eq!(s.names.get("@urlstyle").map(String::as_str), Some("rm"));
    assert_eq!(
        s.names.get("headrulewidth").map(String::as_str),
        Some("0pt")
    );
}

#[test]
fn s5_7_acmart_address_and_email() {
    let c = compile(
        "\\documentclass[sigconf,nonacm]{acmart}\n\\title{T}\\author{A}\\affiliation{\\institution{I}\\streetaddress{S}\\city{C}\\country{D}}\\email{a@b.c}\n\\begin{document}\\maketitle\nText.\n\\end{document}\n",
    );
    let t = c.tree();
    assert!(
        t.contains(r#"Text("C"), Text(","), Space, Text("D")"#),
        "{t}"
    );
    assert!(t.contains(r#"Url("a@b.c")"#), "{t}");
    assert!(!t.contains(r#"Text("S")"#), "{t}");
}

#[test]
fn s5_8_parskip_overrides_earlier_list_and_indent_values() {
    let c = compile(
        "\\documentclass{article}\n\\parindent 1em \\topsep 4pt\n\\usepackage{parskip}\n\\begin{document}\nText.\n\\end{document}\n",
    );
    let l = &c.doc.settings.lengths;
    let last = |k: &str| {
        l.iter()
            .rev()
            .find(|(n, _, _)| n == k)
            .map(|(_, e, _)| e.0.clone())
    };
    assert_eq!(last("parindent").as_deref(), Some("0pt"));
    assert_eq!(last("topsep").as_deref(), Some("0pt"));
    assert!(last("parsep").is_some_and(|v| v.ends_with("plus 2pt")));
}

#[test]
fn s5_8_caption_package_drops_a_caption_outside_a_float() {
    let c = compile_body("caption", r"\caption{Gone words.} after");
    assert!(c.codes().contains(&"W0312"), "{:?}", c.codes());
    assert!(!c.plain().contains("Gone"), "{}", c.plain());
}

#[test]
fn s5_8_caption_package_options_are_a_captionsetup() {
    let c = compile(
        "\\documentclass{article}\n\\usepackage[font=small,skip=3pt]{caption}\n\\begin{document}\nx\n\\end{document}\n",
    );
    let cap = &c.doc.settings.caption;
    assert!(
        cap.contains(&(String::new(), "font".into(), "small".into())),
        "{cap:?}"
    );
    assert!(
        cap.contains(&(String::new(), "skip".into(), "3pt".into())),
        "{cap:?}"
    );
}

#[test]
fn s5_8_titleclass_names_its_upper_level() {
    let c = compile_body(
        "titlesec",
        r"\titleclass{\subsubsubsection}{straight}[\subsection] Text.",
    );
    assert!(!c.codes().contains(&"E0107"), "{:?}", c.codes());
    assert!(c.plain().contains("Text."), "{}", c.plain());
}

// ---- G1 round: constructs found in the maintainer's papers, as synthetic documents ----

/// The glyphs of every text line of the laid-out pages (an hlist holding glyphs), each
/// with its x in pt from the left edge of the text block (shifts, and the widths before
/// it with glue as set; spaces are `' '` at the glue's position).
fn glyph_lines(c: &folio_doc::testing::Compiled) -> Option<Vec<Vec<(f64, char)>>> {
    use folio_layout::Node as L;
    fn has_glyph(list: &[L]) -> bool {
        list.iter().any(|n| match n {
            L::Glyph(_) | L::Ligature(_) => true,
            L::HList(b) => has_glyph(&b.list),
            _ => false,
        })
    }
    #[allow(clippy::cast_precision_loss)]
    fn pt(x: i64) -> f64 {
        x as f64 / 65536.0
    }
    fn line(b: &folio_layout::BoxNode, x0: i64, out: &mut Vec<(f64, char)>) {
        let mut x = x0;
        for n in &b.list {
            match n {
                L::Glyph(g) => {
                    out.push((pt(x), char::from_u32(u32::from(g.ch)).unwrap_or('?')));
                    x += i64::from(g.width.0);
                }
                L::Ligature(l) => {
                    for &c in &l.orig {
                        out.push((pt(x), char::from_u32(u32::from(c)).unwrap_or('?')));
                    }
                    x += i64::from(l.glyph.width.0);
                }
                L::HList(h) => {
                    line(h, x, out);
                    x += i64::from(h.width.0);
                }
                L::VList(h) => x += i64::from(h.width.0),
                L::Glue(g) => {
                    out.push((pt(x), ' '));
                    x += i64::from(b.glue_set.set_width(&g.spec).0);
                }
                L::Kern(k) => x += i64::from(k.width.0),
                L::Rule(r) => x += i64::from(r.width.map_or(0, |w| w.0)),
                _ => {}
            }
        }
    }
    fn walk(list: &[L], shift: i64, out: &mut Vec<Vec<(f64, char)>>) {
        for n in list {
            match n {
                L::HList(b) if has_glyph(&b.list) => {
                    let mut l = Vec::new();
                    line(b, shift + i64::from(b.shift.0), &mut l);
                    out.push(l);
                }
                L::HList(b) | L::VList(b) => walk(&b.list, shift + i64::from(b.shift.0), out),
                L::Insert(i) => walk(&i.list, shift, out),
                _ => {}
            }
        }
    }
    let Some(r) = c.resolved() else {
        folio_testkit::skip("cmr10.tfm");
        return None;
    };
    let mut out = Vec::new();
    for p in &r.laid.pages {
        walk(&p.content.list, 0, &mut out);
    }
    Some(out)
}

/// The x of the first glyph of the first occurrence of `word` in a line.
fn x_of(lines: &[Vec<(f64, char)>], word: &str) -> f64 {
    for l in lines {
        let text: String = l.iter().map(|g| g.1).collect();
        if let Some(i) = text.find(word) {
            return l[text[..i].chars().count()].0;
        }
    }
    let all: Vec<String> = lines
        .iter()
        .map(|l| l.iter().map(|g| g.1).collect())
        .collect();
    panic!("no `{word}` in {all:?}")
}

/// SPEC §6.2: `\hyphenation` words are exceptions of the main language, from the
/// document and from amsart's list (`ap-pen-dix`; Knuth's patterns give `Ap-pendix`).
#[test]
fn s6_2_hyphenation_exceptions_of_the_document_and_amsart() {
    let pieces = |class: &str, pre: &str| {
        let c = compile(&format!(
            "\\documentclass{{{class}}}{pre}\\begin{{document}}\\parbox{{1pt}}{{xx Appendix}}\\end{{document}}"
        ));
        c.lines()
    };
    let Some(plain) = pieces("article", "") else {
        return;
    };
    assert!(!plain.iter().any(|l| l == "pen-"), "{plain:?}");
    let doc = pieces("article", "\\hyphenation{ap-pen-dix}").unwrap();
    assert!(doc.iter().any(|l| l == "pen-"), "{doc:?}");
    let ams = pieces("amsart", "").unwrap();
    assert!(ams.iter().any(|l| l == "pen-"), "{ams:?}");
}

/// SPEC §6.2 (microtype's `item` and `footnote` patches): the first character of an
/// item's text, and of a footnote's, gets a kern of minus its left protrusion (`Y`:
/// 50/1000 of its width in cmr, so the word moves left); a `\bibitem`'s text does not,
/// and the labels and marks stay.
#[test]
fn s6_2_microtype_protrudes_after_item_labels_and_footnote_marks() {
    let body =
        "Text\\footnote{Your note.} more.\n\\begin{itemize}\\item Your item.\\end{itemize}\n\
                \\begin{thebibliography}{9}\\bibitem{a} Your entry.\\end{thebibliography}";
    let Some(mt) = glyph_lines(&compile_body("microtype", body)) else {
        return;
    };
    let plain = glyph_lines(&compile_body("", body)).unwrap();
    let d = |w: &str| x_of(&mt, w) - x_of(&plain, w);
    assert!(d("Your item") < -0.1, "{}", d("Your item"));
    assert!(d("Your note") < -0.1, "{}", d("Your note"));
    assert!(d("Your entry").abs() < 0.01, "{}", d("Your entry"));
    assert!(d("[1]").abs() < 0.01, "{}", d("[1]"));
}

/// SPEC §7.1: the kernel's bibliography labels are right-aligned in a box as wide as
/// `\@biblabel` of `thebibliography`'s argument (not of the widest label), so `{99}`
/// moves the text by the width of a digit (5pt in cmr10) and `[1]` with it.
#[test]
fn s7_1_bibliography_label_width_is_the_arguments() {
    let starts = |arg: &str| {
        let c = compile_body(
            "",
            &format!(
                "\\begin{{thebibliography}}{{{arg}}}\\bibitem{{a}} Entry.\\end{{thebibliography}}"
            ),
        );
        glyph_lines(&c).map(|l| (x_of(&l, "[1]"), x_of(&l, "Entry")))
    };
    let Some((l9, t9)) = starts("9") else {
        return;
    };
    let (l99, t99) = starts("99").unwrap();
    assert!((t99 - t9 - 5.0).abs() < 0.01, "{t9} {t99}");
    assert!((l99 - l9 - 5.0).abs() < 0.01, "{l9} {l99}");
}

/// SPEC §7.1: a style's `\thebibliography` that sets `\leftmargin` to `\parindent`
/// (acl.sty) hangs natbib's entries by the document's `\parindent`: none under
/// `\parindent` 0pt (parskip.sty), 1em otherwise.
#[test]
fn s7_1_style_thebibliography_leftmargin_is_the_parindent() {
    let hang = |pi: &str| {
        let src = format!(
            "\\documentclass{{article}}\\usepackage{{natbib}}\\makeatletter\
             \\def\\thebibliography#1{{\\section*{{References}}\\list{{}}{{\\setlength{{\\labelwidth}}{{0pt}}\
             \\setlength{{\\leftmargin}}{{\\parindent}}\\setlength{{\\itemindent}}{{-\\parindent}}}}}}\
             \\let\\endthebibliography=\\endlist\\makeatother\\setlength{{\\parindent}}{{{pi}}}\
             \\begin{{document}}\\begin{{thebibliography}}{{1}}\\bibitem[{{Alpha(2020)}}]{{a}} \
             Alpha one two three four five six seven eight nine ten eleven twelve thirteen \
             fourteen fifteen sixteen seventeen eighteen nineteen twenty.\
             \\end{{thebibliography}}\\end{{document}}"
        );
        let c = compile(&src);
        glyph_lines(&c).map(|l| {
            // the entry's second line starts at the hang
            let i = l
                .iter()
                .position(|g| {
                    g.iter()
                        .map(|c| c.1)
                        .collect::<String>()
                        .contains("Alpha one")
                })
                .unwrap();
            l[i + 1][0].0 - x_of(&l, "Alpha one")
        })
    };
    let Some(none) = hang("0pt") else {
        return;
    };
    let one = hang("10pt").unwrap();
    assert!(none.abs() < 0.01, "{none} {one}");
    assert!((one - none - 10.0).abs() < 0.01, "{none} {one}");
}

/// SPEC §5.7, §5.8: acmart's `\maketitle` ends with `\@afterindentfalse\@afterheading`
/// (the next paragraph is not indented), its document `\labelsep` is 4pt with
/// `\leftmargini` 24.5pt, and its enumerate labels are amsart's `(1)`.
#[test]
fn s5_8_acmart_lists_and_the_paragraph_after_maketitle() {
    let c = compile(
        "\\documentclass[sigconf]{acmart}\\begin{document}\\title{T}\\maketitle\n\
         Firstpar text.\n\nSecondpar text.\n\
         \\begin{itemize}\\item Itemtext.\\end{itemize}\
         \\begin{enumerate}\\item Enumtext.\\end{enumerate}\\end{document}",
    );
    let Some(l) = glyph_lines(&c) else {
        return;
    };
    let first = x_of(&l, "Firstpar");
    assert!(
        (x_of(&l, "Secondpar") - first - 10.0).abs() < 0.01,
        "indent"
    );
    assert!(
        (x_of(&l, "Itemtext") - first - 24.5).abs() < 0.01,
        "{}",
        x_of(&l, "Itemtext") - first
    );
    let lab = x_of(&l, "(1)");
    assert!(x_of(&l, "Enumtext") - lab > 4.0, "{lab}");
}

/// SPEC §5.4: `\penalty<n>` is a penalty (its number is not text); `\alph{c}` and
/// friends print the counter in running text.
#[test]
fn s5_4_penalty_number_and_counter_styles() {
    let c = compile_body("", r"A 51\penalty0 (3):\penalty0 479, B \penalty-\@M C");
    let p = c.plain();
    assert!(p.contains("51(3):479"), "{p}");
    assert!(!p.contains('0'), "{p}");
    let c = compile_body(
        "",
        r"\newcounter{SUBPROB}\stepcounter{SUBPROB}\stepcounter{SUBPROB}(\alph{SUBPROB}) \Roman{SUBPROB} \arabic{SUBPROB}",
    );
    let p = c.plain();
    assert!(p.contains("(b) II 2"), "{p}");
}

/// SPEC §5.4 "Box registers": `\setbox\r=\vbox{\unvbox\r ..}` collects material that
/// `\unvbox\r` sets later, built with the counters of the moment.
#[test]
fn s5_4_box_register_collects_answers() {
    let c = compile_body(
        "",
        r"\newbox\ans\newcounter{ex}
\def\sol#1{\setbox\ans=\vbox{\unvbox\ans\par\noindent\theex: #1\par}}
\stepcounter{ex}Ex one.\sol{alpha}\stepcounter{ex}Ex two.\sol{beta}

Solutions: \unvbox\ans",
    );
    let p = c.plain();
    let i = p.find("Solutions").unwrap();
    assert!(
        p[i..].contains("1: alpha") && p[i..].contains("2: beta"),
        "{p}"
    );
    assert!(!p[..i].contains("alpha"), "{p}");
}

/// SPEC §3.1: `\And`/`\AND` of the NeurIPS/ICLR title styles, expanded from
/// `\@author` in a cell, end the tabular and open the next one.
#[test]
fn s3_1_author_separators_reopen_the_tabular() {
    let c = compile(
        r"\documentclass{article}
\makeatletter
\def\mt{\def\And{\end{tabular}\hfil\linebreak[0]\hfil\begin{tabular}[t]{c}\bf\rule{\z@}{24\p@}\ignorespaces}%
\def\AND{\end{tabular}\hfil\linebreak[4]\hfil\begin{tabular}[t]{c}\bf\rule{\z@}{24\p@}\ignorespaces}%
{\centering\begin{tabular}[t]{c}\bf\rule{\z@}{24\p@}\@author\end{tabular}\par}}
\makeatother
\author{AA \\ aa \\ \And BB \\ bb \\ \AND CC \\ cc}
\begin{document}
\mt
\end{document}",
    );
    let t = c.tree();
    assert_eq!(t.matches("Tabular Tabular").count(), 3, "{t}");
    assert!(
        t.contains("Penalty(0)") && t.contains("Penalty(-10000)"),
        "{t}"
    );
}
