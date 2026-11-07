//! Spec tests for what reaches the first page (synthetic documents only, found by the
//! visual triage of the arXiv and journals corpora): TeX's integer parameters as
//! registers that print nothing and constants as register values (SPEC §4.5, D-120),
//! package messages and `\@ifclasswith` (§5.8), and the title blocks of the class
//! modules (§5.7): `IEEEtran`'s conference author rows of natural width, transmag's
//! abstract under the authors, `\appendices` heads and `\IEEEauthorrefmark`; revtex's
//! grouped authors with `\collaboration` and front-matter notes; acmart's
//! `teaserfigure`. The lexer side of D-121 is tested in `folio-syntax/src/lexer.rs`.
#![allow(clippy::unwrap_used)]

use folio_doc::testing::{compile, compile_body};
use folio_doc::tree::{Node, TitleData};

/// The document's first title block.
fn title_block(nodes: &[Node]) -> Option<&TitleData> {
    nodes.iter().find_map(|n| match n {
        Node::TitleBlock(t) => Some(&**t),
        _ => None,
    })
}

#[test]
fn s4_5_integer_parameters_and_constants_print_nothing() {
    // SPEC §4.5, D-120: e-TeX/pdfTeX parameters are registers; a constant is a value
    let c = compile_body(
        "",
        r"\makeatletter\savingvdiscards=1 \predisplaydirection=-1 \lastlinefit=500
\savinghyphcodes=\@ne \tracingonline=1 \tolerance\@M Hello.",
    );
    assert_eq!(c.plain().trim(), "Hello.", "{}", c.tree());
    assert!(!c.codes().contains(&"W0001"), "{:?}", c.codes());
    // `\count255=-12` keeps its whole value; the text after an integer is text
    let c = compile_body("", r"\count255=-12 \hyphenpenalty 50x Hi");
    assert_eq!(c.plain().trim(), "x Hi", "{}", c.tree());
}

#[test]
fn s5_8_package_messages_are_never_typeset() {
    let c = compile_body(
        "cleveref",
        r"\makeatletter\PackageWarningNoLine{p}{Wrong options}\ClassError{c}{Bad}{help}
\GenericWarning{a}{Generic}\crefname{table}{Tab.}{Tabs.}
\protected@write\@auxout{}{\string\Newlabel{x}{1}}Ok",
    );
    let p = c.plain();
    assert!(
        !p.contains("Wrong") && !p.contains("Bad") && !p.contains("Generic"),
        "{p}"
    );
    assert!(p.contains("Ok"), "{p}");
}

#[test]
fn s5_8_ifclasswith_tests_the_class_options() {
    let c = compile(
        r"\documentclass[10pt,twocolumn]{article}
\begin{document}\makeatletter
\@ifclasswith{article}{10pt}{Yes}{No} \@ifclasswith{article}{twocolumn,11pt}{Yes2}{No2}
\@ifpackagewith{amsmath}{fleqn}{Yes3}{No3}
\end{document}",
    );
    let p = c.plain();
    assert!(
        p.contains("Yes") && p.contains("No2") && p.contains("No3"),
        "{p}"
    );
    assert!(!p.contains("Yes2") && !p.contains("Yes3"), "{p}");
}

#[test]
fn s5_7_revtex_collaboration_and_notes_are_front_matter() {
    let c = compile(
        r"\documentclass[aps,reprint]{revtex4-2}
\begin{document}
\title{T}\thanks{Title note}\date{May 1}
\author{Ann}\altaffiliation[Also at ]{X University}
\author{Bob}\email{bob@example.org}
\affiliation{Inst}
\collaboration{MUSO Collaboration}
\author{Carl}\affiliation{Other}
\maketitle
Body.
\end{document}",
    );
    // the collaboration closes the first group; it is no body text
    assert!(!c.plain().contains("MUSO"), "{}", c.plain());
    let t = title_block(&c.doc.body).expect("a title block");
    assert_eq!(t.collaborations.len(), 1);
    assert_eq!(t.collaborations[0].0, 2);
    // the notes are footnotes of the title and the authors, marked *, †, ‡
    let marks = |v: &[Node]| -> Vec<String> {
        v.iter()
            .filter_map(|n| match n {
                Node::Footnote { mark, .. } => Some(mark.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(marks(t.title.as_deref().unwrap()), ["*"]);
    assert_eq!(marks(&t.authors[0]), ["†"]);
    assert_eq!(marks(&t.authors[1]), ["‡"]);
    if let Some(text) = c.text() {
        // the group's names joined by `and`, the collaboration in parentheses
        // (the marks are cmsy glyphs here: their text is the slot's letter)
        assert!(text.contains("Ann") && text.contains(" and Bob"), "{text}");
        assert!(text.contains("(MUSO Collaboration)"), "{text}");
        assert!(text.contains("(Dated: May 1)"), "{text}");
        let title = text.find('T').unwrap();
        assert!(text.find("(MUSO").unwrap() > title, "{text}");
    }
}

/// The deepest boxes holding `n` or more author blocks side by side (vlists).
fn rows_with_blocks(list: &[folio_layout::Node], n: usize, out: &mut usize) {
    for x in list {
        match x {
            folio_layout::Node::HList(b) => {
                let blocks = b
                    .list
                    .iter()
                    .filter(|y| matches!(y, folio_layout::Node::VList(_)))
                    .count();
                if blocks >= n {
                    *out += 1;
                }
                rows_with_blocks(&b.list, n, out);
            }
            folio_layout::Node::VList(b) => rows_with_blocks(&b.list, n, out),
            _ => {}
        }
    }
}

#[test]
fn s5_7_ieee_conference_authors_take_their_natural_width() {
    // five short author blocks fit one line (`\hfill` between natural-width blocks);
    // equal shares of four per row put the fifth on a second line
    let c = compile(
        r"\documentclass[conference]{IEEEtran}
\title{T}
\author{A One \and B Two \and C Three \and D Four \and E Five}
\begin{document}\maketitle Body.\end{document}",
    );
    let Some(r) = c.resolved() else { return };
    let mut rows = 0;
    rows_with_blocks(&r.laid.pages[0].content.list, 5, &mut rows);
    assert_eq!(rows, 1, "one row of five author blocks");
}

#[test]
fn s5_7_ieee_transmag_abstract_is_under_the_authors() {
    let src = |opts: &str| {
        format!(
            r"\documentclass[{opts}]{{IEEEtran}}
\begin{{document}}
\title{{T}}\author{{\IEEEauthorblockN{{A\IEEEauthorrefmark{{1}}}}
\IEEEauthorblockA{{\IEEEauthorrefmark{{1}}Inst}}}}
\IEEEtitleabstractindextext{{\begin{{abstract}}Abs text.\end{{abstract}}}}
\maketitle
\IEEEdisplaynontitleabstractindextext
\section{{One}}Body.
\end{{document}}"
        )
    };
    let c = compile(&src("journal,transmag"));
    let t = title_block(&c.doc.body).expect("a title block");
    assert!(t.under_authors.is_some());
    // `\IEEEauthorrefmark` is a superscript number in transmag
    assert!(t.authors[0]
        .iter()
        .any(|n| matches!(n, Node::FootnoteMark(m) if m == "1")));
    // without transmag the text stands at \IEEEdisplaynontitleabstractindextext
    let c = compile(&src("journal"));
    let t = title_block(&c.doc.body).expect("a title block");
    assert!(t.under_authors.is_none());
    assert!(c.tree().contains("Abstract:"), "{}", c.tree());
    if let Some(text) = compile(&src("journal,transmag")).text() {
        let abs = text.find("Abs text.").unwrap();
        assert!(abs < text.find("One").unwrap(), "{text}");
        assert!(!text.contains("Abstract"), "{text}");
    }
}

#[test]
fn s5_7_ieee_appendices_heads() {
    let c = compile(
        r"\documentclass[journal]{IEEEtran}
\begin{document}
\section{Intro}x
\appendices
\section{Proof of It}\label{a}y
\section{}z \ref{a}
\end{document}",
    );
    let Some(text) = c.text() else { return };
    assert!(text.contains("Appendix A"), "{text}");
    assert!(text.contains("Appendix B"), "{text}");
    assert!(text.contains("z A"), "{text}");
}

#[test]
fn s5_7_acmart_teaser_is_under_the_authors() {
    let c = compile(
        r"\documentclass[sigplan,nonacm]{acmart}
\begin{document}
\title{T}\author{A}\affiliation{\institution{I}}
\begin{teaserfigure}\rule{1cm}{1cm}\caption{Teaser.}\end{teaserfigure}
\maketitle
Body.
\end{document}",
    );
    let t = title_block(&c.doc.body).expect("a title block");
    let teaser = t.under_authors.as_ref().expect("the teaser");
    assert!(teaser.iter().any(|n| matches!(n, Node::Caption(_))));
    // the figure is no body float
    assert!(!c.doc.body.iter().any(|n| matches!(n, Node::Float { .. })));
    if let Some(text) = c.text() {
        assert!(text.contains("Figure 1. Teaser."), "{text}");
        assert!(text.find("Teaser").unwrap() < text.find("Body").unwrap());
    }
}

#[test]
fn s5_7_revtex_superscript_addresses_are_numbered() {
    let c = compile(
        r"\documentclass[aps,superscriptaddress]{revtex4-2}
\begin{document}
\title{T}
\author{Ann}\affiliation{Inst One}
\author{Bob}\affiliation{Inst Two}\affiliation{Inst One}
\maketitle
Body.
\end{document}",
    );
    let Some(text) = c.text() else { return };
    // one names paragraph with the affiliation numbers, each affiliation once
    assert!(text.contains("Ann1 and Bob2,1"), "{text}");
    assert_eq!(text.matches("Inst One").count(), 1, "{text}");
    assert!(!text.contains("Dated"), "{text}");
}
