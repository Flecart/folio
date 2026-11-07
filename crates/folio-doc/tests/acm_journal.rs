//! Spec tests of acmart's journal formats' top matter (SPEC §5.7: `manuscript`,
//! `acmsmall`, `acmlarge`, `acmtog`) and of the generic fixes of the same round:
//! titlesec's `display` chapter heads, enumitem's `\setitemize`, NFSS
//! `\fontseries`/`\fontshape` (SPEC §5.2, §5.4, §5.8).
#![allow(clippy::unwrap_used)]

use folio_doc::testing::{compile, compile_body};

const FRONT: &str = r"\begin{document}
\title{A Probe Title}
\author{Ann Author}
\authornote{Both authors contributed equally.}
\email{ann@x.org}
\author{Bob Writer}
\affiliation{\institution{First University}\city{Town}\country{Country}}
\author{Carl Third}
\affiliation{\institution{Third Lab}\country{Nowhere}}
\begin{abstract}
This is the abstract.
\end{abstract}
\ccsdesc[500]{Computing methodologies~Machine learning}
\ccsdesc[300]{Computing methodologies~Neural networks}
\keywords{probe, journal}
\maketitle
\section{Introduction}
Body text.
\end{document}";

fn journal(opts: &str, preamble: &str) -> Option<Vec<String>> {
    let c = compile(&format!(
        "\\documentclass[{opts}]{{acmart}}\n\\acmJournal{{JACM}}\\acmVolume{{37}}\\acmNumber{{4}}\
         \\acmArticle{{111}}\\acmMonth{{8}}\\acmYear{{2018}}\\copyrightyear{{2018}}\
         \\acmDOI{{10.1/2}}\n{preamble}\n{FRONT}"
    ));
    c.lines()
}

/// SPEC §5.7: a journal format's author lines hold the authors given before an
/// `\affiliation`, in capitals joined by `and`, then the institution and country; the
/// abstract, concepts, keywords and the ACM reference follow, and the first page's
/// notes are the author note, the authors' addresses and the copyright block.
#[test]
fn s5_7_acm_journal_title_block() {
    let Some(l) = journal("acmsmall", "") else {
        return;
    };
    let has = |p: &str| l.iter().any(|x| x.contains(p));
    assert!(
        has("ANN AUTHOR")
            && l.iter()
                .any(|x| x.contains("BOB WRITER, First University, Country")),
        "{l:?}"
    );
    assert!(has("CARL THIRD, Third Lab, Nowhere"), "{l:?}");
    assert!(has("CCS Concepts:"), "{l:?}");
    assert!(
        has("Additional Key Words and Phrases: probe, journal"),
        "{l:?}"
    );
    assert!(has("ACM Reference Format:"), "{l:?}");
    assert!(has("J. ACM 37, 4, Article 111 (August 2018)"), "{l:?}");
    assert!(has("addresses: Ann Author, ann@x.org; Bob Writer"), "{l:?}");
    assert!(has("Permission to make digital"), "{l:?}");
    assert!(has("ACM 0004-5411/2018/8-ART111"), "{l:?}");
    // the title block is not sigconf's: no ABSTRACT heading
    assert!(!has("ABSTRACT"), "{l:?}");
}

/// SPEC §5.7: `\settopmatter{printacmref=false}` drops the reference block, and a
/// document that redefines `\footnotetextcopyrightpermission` to nothing drops the
/// copyright block; `\authorsaddresses{..}` replaces the addresses.
#[test]
fn s5_7_acm_journal_topmatter_switches() {
    let Some(l) = journal(
        "manuscript",
        r"\settopmatter{printacmref=false}
\renewcommand\footnotetextcopyrightpermission[1]{}
\authorsaddresses{Contact: somewhere}",
    ) else {
        return;
    };
    let has = |p: &str| l.iter().any(|x| x.contains(p));
    assert!(!has("ACM Reference Format"), "{l:?}");
    assert!(!has("Permission to make digital"), "{l:?}");
    assert!(has("Contact: somewhere."), "{l:?}");
    assert!(!has("addresses:"), "{l:?}");
}

/// SPEC §5.7: `acmtog` sets the same top matter above its two columns.
#[test]
fn s5_7_acm_journal_acmtog() {
    let Some(l) = journal("acmtog", "") else {
        return;
    };
    assert!(
        l.iter()
            .any(|x| x.contains("CARL THIRD, Third Lab, Nowhere")),
        "{l:?}"
    );
}

/// SPEC §5.8: titlesec's `\titleformat{\chapter}[display]` sets the label and the title
/// as paragraphs of their own in the given fonts.
#[test]
fn s5_8_titlesec_display_chapter() {
    let c = compile(
        r"\documentclass{book}
\usepackage{titlesec}
\titleformat{\chapter}[display]{\fontsize{23}{23}\fontshape{it}\selectfont}{\chaptertitlename\ \thechapter}{20pt}{\fontsize{35}{35}\fontseries{b}\fontshape{n}\selectfont}
\begin{document}
\chapter{Introduction}
Text.
\end{document}",
    );
    let Some(l) = c.lines() else { return };
    let i = l.iter().position(|x| x == "Chapter 1").unwrap();
    assert_eq!(
        l.get(i + 1).map(String::as_str),
        Some("Introduction"),
        "{l:?}"
    );
}

/// SPEC §5.4: enumitem's `\setitemize[1]{itemsep=..}` is `\setlist[itemize,1]{..}`.
#[test]
fn s5_4_setitemize_sets_the_itemize_defaults() {
    let items = "\\item An item\n".repeat(60);
    let body = format!("\\begin{{itemize}}\n{items}\\end{{itemize}}");
    let plain = compile_body("enumitem", &body);
    let wide = compile_body(
        "enumitem",
        &format!("\\setitemize[1]{{itemsep=20pt}}\n{body}"),
    );
    let (Some(a), Some(b)) = (plain.pages(), wide.pages()) else {
        return;
    };
    assert!(b > a, "{a} {b}");
}

/// SPEC §4.4, §5.8: an xkeyval choice key set by `\setkeys` gives its macro the value's
/// index, and an `\ifcase` on that macro expands the matching branch in package code
/// (cleanthesis's colour themes).
#[test]
fn s4_4_ifcase_on_a_choice_key() {
    let c = compile(concat!(
        "\\documentclass{article}\n\\FolioPackage{tp}{}\n\\RequirePackage{xkeyval}\n",
        "\\define@choicekey*[tp]{tpf}{theme}[\\val\\themenr]{one,two}[one]{\\def\\tp@theme{\\themenr}}\n",
        "\\setkeys[tp]{tpf}{theme=two}\n",
        "\\ifcase\\tp@theme \\def\\tpword{ZERO}\\or \\def\\tpword{ONE}\\else \\def\\tpword{OTHER}\\fi\n",
        "\\FolioEndPackage{tp}\n",
        "\\begin{document}\n\\tpword\n\\end{document}\n"
    ));
    assert!(c.plain().contains("ONE"), "{}", c.plain());
}
