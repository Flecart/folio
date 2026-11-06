//! Spec tests for the constructs that conference papers' style files use, found by
//! comparing real papers with pdflatex (synthetic documents only): natbib's
//! `\setcitestyle`/`\bibpunct` and the first `\bibliographystyle` (SPEC §7.1), TeX's box
//! specifications (§3.2), `\fontsize`, `\@setsize` and `\DeclareCaptionFont` (§5.3), the
//! kernel `list` environment and the name strings (§5.7), `\caption` outside a float,
//! wrapfig's environments without the package, caption's `labelsep` (§5.8) and aamas's
//! bibstrip (§5.7). Float placement with footnotes is in `tests/fidelity.rs`.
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
