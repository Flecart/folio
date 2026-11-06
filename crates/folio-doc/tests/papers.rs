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
