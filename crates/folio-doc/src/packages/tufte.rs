//! The tufte-latex classes `tufte-book` and `tufte-handout` (SPEC §5.7, D-110): laid out
//! as `book`/`article` (family `ClassFamily::Tufte`, `packages/bookclass/mod.rs`
//! `lookup`) with the data here, read off `tufte-common.def` v3.5.2 and checked against
//! a pdflatex probe:
//!
//! - the geometry (`geometry`): letter paper, a 26pc text block 1in from the left and
//!   top edges on every page (`asymmetric`: the margin is always on the right, margin
//!   notes do not switch sides), a 12pc margin 2pc away, 44 lines of 14pt;
//! - the size table (`SIZES`: `\normalsize` 10/14, `\small` 9/12, `\footnotesize` 8/10,
//!   ...), unnumbered italic headings (`section_styles`; `\chapter` is typeset by
//!   `typeset/blocks.rs` `chapter_title`), `\parindent` 1pc, `tocdepth` 0 in the book;
//! - the document commands (`MODULE`): footnotes are sidenotes (`\footnote`,
//!   `\sidenote`: the number in the text, the note in the margin beside the line,
//!   `\footnotesize` and ragged right after a superscript number), `\marginnote`,
//!   `\cite` as a sidenote holding the citation, `\newthought`, `\allcaps`, `\smallcaps`,
//!   the title data (`\publisher`, `\thanklesstitle`, `\plainauthor`, ...), the book's
//!   full title page (`\maketitle`), and the `fullwidth`, `marginfigure` and
//!   `margintable` environments.
//!
//! Not modelled: captions beside their float (they stay below), the letter spacing of
//! `\allcaps`/`\smallcaps`, `figure*` spanning the margin, the running heads' own
//! layout (the book's `headings`), the bibliography entry text in citation notes
//! (the citation as natbib sets it instead).

use super::api::prelude::*;
use crate::class::{Geometry, SectionStyle};
use crate::tree::{ClassFamily, ClassInfo, ListOpts, ParDecl, Size};
use folio_layout::Scaled;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["tufte-book", "tufte-handout"],
    commands: &[
        (&["footnote"], footnote_cmd),
        (&["sidenote"], sidenote),
        (&["marginnote"], marginnote),
        (&["cite"], cite_cmd),
        (&["newthought"], newthought),
        (&["allcaps"], allcaps),
        (&["smallcaps"], smallcaps),
        (&["publisher"], publisher),
        (
            &[
                "thanklesstitle",
                "thanklessauthor",
                "thanklesspublisher",
                "plaintitle",
                "plainauthor",
                "plainpublisher",
            ],
            title_data,
        ),
        (&["maketitle", "maketitlepage"], maketitle),
        (
            &[
                "setsidenotefont",
                "setmarginnotefont",
                "setcaptionfont",
                "setcitationfont",
                "setfloatalignment",
                "forceversofloat",
                "forcerectofloat",
                "morefloats",
                "justifying",
            ],
            ignore_tufte,
        ),
    ],
    environments: &[
        (&["fullwidth"], fullwidth),
        (&["marginfigure", "margintable"], margin_float),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/tufte.sig`, generated from here (ADR-0016).
const SIGNATURES: &str = r"# tufte-book and tufte-handout (native class module folio-doc packages/tufte.rs, SPEC §5.7)
\sidenote                      o o m @targ=3
\marginnote                    o m @targ=2
\newthought                    m @targ=all
\allcaps \smallcaps            m @targ=all
\publisher                     m @targ=all
\thanklesstitle \thanklessauthor \thanklesspublisher \plaintitle \plainauthor \plainpublisher
\maketitlepage
\setsidenotefont \setmarginnotefont \setcaptionfont \setcitationfont  m
\setfloatalignment             m
\forceversofloat \forcerectofloat \morefloats \justifying
{fullwidth}                    -
{marginfigure} {margintable}   o
";

/// `\tiny`..`\Huge` (font size, `\baselineskip`) of `tufte-common.def`.
pub(crate) const SIZES: [(&str, &str); 10] = [
    ("5", "6"),
    ("7", "8"),
    ("8", "10"),
    ("9", "12"),
    ("10", "14"),
    ("10.95", "15"),
    ("12", "16"),
    ("14.4", "18"),
    ("20.74", "30"),
    ("24", "36"),
];

/// The width the `fullwidth` environment adds on the right: `\marginparsep` +
/// `\marginparwidth` (letter paper).
const OVERHANG: &str = "168pt";

fn is_tufte(b: &Builder<'_>) -> bool {
    b.class.family == ClassFamily::Tufte
}

/// The page geometry (`tufte-common.def`'s `\geometry` call; `a4paper` its A4 variant).
pub(crate) fn geometry(c: &ClassInfo) -> Geometry {
    let (pw, ph) = crate::class::paper(&c.paper);
    let pt = |s: &str| Scaled::parse(s).unwrap_or_default();
    let bs = Scaled::pt(14);
    let a4 = c.paper == "a4paper";
    let (left, top, tw, lines) = if a4 {
        (pt("24.8mm"), pt("27.4mm"), pt("107mm"), 49)
    } else {
        (pt("1in"), pt("1in"), pt("26pc"), 44)
    };
    Geometry {
        paper_width: pw,
        paper_height: ph,
        text_width: tw,
        text_height: bs.mul_int(lines),
        odd_left: left,
        even_left: left,
        // keep: `top` is the top of the running head: the text starts at `top=` below
        top: top - bs - bs.mul_int(2),
        head_height: bs,
        head_sep: bs.mul_int(2),
        foot_skip: pt("25.29494pt"),
    }
}

/// The titlesec headings: `\section` `\Large\itshape` (3.5ex plus 1ex minus .2ex above,
/// 2.3ex plus .2ex below), `\subsection` `\large\itshape` (3.25ex/1.5ex), `\paragraph`
/// run-in `\itshape`; none numbered (`secnumdepth` -1).
pub(crate) fn section_styles() -> Vec<(i32, SectionStyle)> {
    let mk = |level: i32, size: Size, before: (i32, i32, i32), after: (i32, i32, i32)| {
        let mut s = crate::class::section_style(level);
        s.size = size;
        s.bold = false;
        s.italic = true;
        s.no_number = true;
        if level < 4 {
            s.before = before;
            s.after = after;
        }
        s
    };
    vec![
        (1, mk(1, Size::Large2, (3500, 1000, 200), (2300, 200, 0))),
        (2, mk(2, Size::Large1, (3250, 1000, 200), (1500, 200, 0))),
        (3, mk(3, Size::Normal, (3250, 1000, 200), (1500, 200, 0))),
        (4, mk(4, Size::Normal, (0, 0, 0), (0, 0, 0))),
    ]
}

/// What the class sets beyond its geometry and size table, at `\documentclass`.
pub(crate) fn class_setup(b: &mut Builder<'_>, span: Span) {
    for (k, v) in [
        ("parindent", "1pc"),
        ("parskip", "0pt"),
        ("marginparwidth", "12pc"),
        ("marginparsep", "2pc"),
        ("marginparpush", "10pt"),
        ("leftmargini", "1pc"),
        ("leftmarginii", "1pc"),
        ("leftmarginiii", "1pc"),
        ("labelsep", ".5pc"),
        ("abovedisplayskip", "6pt plus 2pt minus 4pt"),
        ("belowdisplayskip", "6pt plus 2pt minus 4pt"),
    ] {
        b.settings
            .lengths
            .push((k.into(), LengthExpr(v.into()), false));
    }
    b.counters.set("secnumdepth", -1);
    if b.class.name == "book" {
        b.counters.set("tocdepth", 0);
    }
    b.settings.page_style = "headings".into();
    for p in ["mathpazo", "helvet"] {
        b.load_package(p, Vec::new(), span);
    }
    // keep: `\RequirePackage[usenames,dvipsnames,svgnames]{xcolor}`
    b.load_package(
        "xcolor",
        vec!["usenames".into(), "dvipsnames".into(), "svgnames".into()],
        span,
    );
}

/// `\footnote[num]{text}` in a tufte class: a sidenote (outside floats and minipages,
/// where the margin is not reachable, the kernel's footnote).
fn footnote_cmd(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) || b.in_float.is_some() || b.in_minipage > 0 {
        return false;
    }
    let mark = call.text(b, 0).filter(|s| !s.trim().is_empty());
    let body = call.content(b, 1);
    side(b, mark, body, out);
    true
}

/// `\sidenote[num][offset]{text}`.
fn sidenote(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if b.in_float.is_some() || b.in_minipage > 0 {
        let body = call.content(b, 2);
        out.push(footnote(b, body));
        return true;
    }
    let mark = call.text(b, 0).filter(|s| !s.trim().is_empty());
    let body = call.content(b, 2);
    side(b, mark, body, out);
    true
}

/// A numbered sidenote: the mark in the text, the note in the margin.
fn side(b: &mut Builder<'_>, mark: Option<String>, body: Vec<Node>, out: &mut Vec<Node>) {
    let mark = mark.unwrap_or_else(|| {
        b.counters.step("footnote");
        b.counters.the("footnote")
    });
    out.push(Node::FootnoteMark(mark.clone()));
    // keep: \@makefntext: \textsuperscript{\tiny n}\,text in \footnotesize, ragged right
    let mut note = margin_style();
    note.push(Node::Box {
        kind: BoxKind::Sup,
        body: vec![Node::Font(FontDecl::Size(Size::Tiny)), Node::Text(mark)],
    });
    note.push(kern("0.16667em"));
    note.extend(body);
    out.push(Node::MarginNote {
        left: None,
        body: note,
    });
}

/// The font and paragraph shape of margin text: `\footnotesize`, ragged right, no
/// indentation.
fn margin_style() -> Vec<Node> {
    vec![
        Node::Font(FontDecl::Size(Size::Footnote)),
        Node::Par(ParDecl::RaggedRight),
        Node::NoIndent,
    ]
}

/// `\marginnote[offset]{text}` in a tufte class (marginnote's `\marginnote{text}[offset]`
/// is `packages/misc.rs`).
fn marginnote(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) || b.settings.packages.contains_key("marginnote") {
        return false;
    }
    let mut note = margin_style();
    note.extend(call.content(b, 1));
    out.push(Node::MarginNote {
        left: None,
        body: note,
    });
    true
}

/// `\cite[offset]{keys}`: a sidenote with the citation (natbib's, D-110).
fn cite_cmd(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) || b.in_float.is_some() || b.in_minipage > 0 {
        return false;
    }
    let c = cite(b, call);
    side(b, None, vec![c], out);
    true
}

/// `\newthought{text}`: `\tuftebreak` (a `\penalty-100` and 1\baselineskip plus 0.5ex
/// minus 0.2ex unless that much space is already there) and the text in small capitals.
fn newthought(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    out.push(Node::ParBreak);
    out.push(Node::Penalty(-100));
    out.push(Node::VSkip {
        len: LengthExpr("14pt plus 0.5ex minus 0.2ex".into()),
        add: true,
    });
    out.push(Node::NoIndent);
    let body = call.content(b, 0);
    out.push(text_font(FontDecl::Shape(Shape::SmallCaps), body));
    true
}

/// Text nodes in upper (`up`) or lower case.
fn recase(nodes: &mut [Node], up: bool) {
    for n in nodes {
        match n {
            Node::Text(t) => {
                *t = if up {
                    t.to_uppercase()
                } else {
                    t.to_lowercase()
                };
            }
            Node::Group(g) | Node::Inline(g) | Node::Box { body: g, .. } => recase(g, up),
            _ => {}
        }
    }
}

/// `\allcaps{text}`: upper case (without tufte's letter spacing).
fn allcaps(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let mut body = call.content(b, 0);
    recase(&mut body, true);
    out.push(group(body));
    true
}

/// `\smallcaps{text}`: `\scshape` of the text in lower case.
fn smallcaps(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let mut body = call.content(b, 0);
    recase(&mut body, false);
    out.push(text_font(FontDecl::Shape(Shape::SmallCaps), body));
    true
}

/// The class's title data beyond the kernel's.
#[derive(Default)]
struct TitleExtra {
    publisher: Vec<Node>,
}

fn publisher(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let p = call.content(b, 0);
    state::<TitleExtra>(b).publisher = p;
    true
}

/// The title without its `\thanks` (folio's `\title` never holds them).
fn title_nodes(b: &mut Builder<'_>) -> Vec<Node> {
    fn thankless(nodes: &mut Vec<Node>) {
        nodes.retain(|n| !matches!(n, Node::Footnote { .. } | Node::FootnoteMark(_)));
        for n in nodes {
            if let Node::Group(g) | Node::Inline(g) = n {
                thankless(g);
            }
        }
    }
    let mut t = b.title.title.clone().unwrap_or_default();
    thankless(&mut t);
    t
}

fn author_nodes(b: &mut Builder<'_>) -> Vec<Node> {
    let mut out = Vec::new();
    for (i, a) in b.title.authors.iter().enumerate() {
        if i > 0 {
            out.push(Node::Text(" and ".into()));
        }
        out.extend(a.iter().cloned());
    }
    out
}

/// `\thanklesstitle`, `\plaintitle`, ...: the title data as text.
fn title_data(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let body = if call.name.ends_with("title") {
        title_nodes(b)
    } else if call.name.ends_with("author") {
        author_nodes(b)
    } else {
        state::<TitleExtra>(b).publisher.clone()
    };
    out.push(group(body));
    true
}

/// `\maketitle`: the book's (and the handout's with `titlepage`) full title page, the
/// handout's title block.
fn maketitle(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let title = title_nodes(b);
    let author = author_nodes(b);
    let page = call.name == "maketitlepage"
        || b.class.name == "book"
        || b.class.options.iter().any(|o| o == "titlepage");
    if !page {
        // keep: \LARGE\itshape title, \Large\itshape author and date, \parskip 4pt
        out.push(Node::ParBreak);
        for (size, body) in [
            (Size::Large3, title),
            (Size::Large2, author),
            (Size::Large2, b.title.date.clone().unwrap_or_default()),
        ] {
            if body.is_empty() {
                continue;
            }
            out.push(Node::NoIndent);
            out.push(group(
                [
                    vec![
                        Node::Font(FontDecl::Size(size)),
                        Node::Font(FontDecl::Shape(Shape::Italic)),
                    ],
                    body,
                    vec![Node::ParBreak],
                ]
                .concat(),
            ));
            out.push(vspace("4pt", false));
        }
        out.push(Node::PageStyle {
            style: "plain".into(),
            this_page: true,
        });
        out.push(Node::VSkip {
            len: LengthExpr("14pt plus 0.5ex minus 0.2ex".into()),
            add: true,
        });
        return true;
    }
    let publisher = state::<TitleExtra>(b).publisher.clone();
    out.push(Node::ClearPage { double: true });
    let line = |size: i32, skip: i32, mut body: Vec<Node>| {
        recase(&mut body, true);
        let mut v = vec![
            Node::Font(FontDecl::Exact {
                size: Scaled::pt(size).0,
                skip: Scaled::pt(skip).0,
            }),
            Node::NoIndent,
        ];
        v.extend(body);
        v.push(Node::ParBreak);
        v
    };
    let mut page = vec![Node::Font(FontDecl::Family(crate::tree::Family::Sans))];
    page.extend(line(18, 20, author));
    page.push(vspace("11.5pc", false));
    page.extend(line(36, 40, title));
    page.push(Node::VFill);
    page.extend(line(14, 16, publisher));
    out.push(full(b, page));
    out.push(Node::PageStyle {
        style: "empty".into(),
        this_page: true,
    });
    out.push(Node::ClearPage { double: false });
    true
}

/// `body` set across the text block and the margin (`adjustwidth{}{-overhang}`): a
/// list without label or vertical space, its right margin negative.
fn full(b: &mut Builder<'_>, body: Vec<Node>) -> Node {
    let mut l = list(b, ListKind::Itemize, |_| vec![item(Vec::new(), body)]);
    if let Node::List { opts, .. } = &mut l {
        **opts = ListOpts {
            no_item_sep: true,
            no_sep: true,
            left_margin: Some("0pt".into()),
            right_margin: Some(format!("-{OVERHANG}")),
            label_sep: Some("0pt".into()),
            no_top: false,
            ..ListOpts::default()
        };
    }
    l
}

/// `fullwidth`.
fn fullwidth(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let body = e.body(b);
    out.push(Node::ParBreak);
    out.push(full(b, body));
    true
}

/// `marginfigure`/`margintable`: the body, its caption numbered as a figure/table, as a
/// margin note.
fn margin_float(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    if !is_tufte(b) {
        return false;
    }
    let kind = if e.name == "margintable" {
        crate::tree::FloatKind::Table
    } else {
        crate::tree::FloatKind::Figure
    };
    let mut note = margin_style();
    note.extend(b.float_body(kind, e.env));
    out.push(Node::MarginNote {
        left: None,
        body: note,
    });
    true
}

fn ignore_tufte(b: &mut Builder<'_>, _call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    is_tufte(b)
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    // SPEC §5.7: a tufte footnote is a sidenote: a mark in the text and the note in
    // the margin, not at the foot of the page.
    #[test]
    fn s5_7_tufte_footnotes_are_sidenotes() {
        let c = compile(
            "\\documentclass{tufte-handout}\n\\begin{document}\nSome text.\\footnote{In the margin.} More\\sidenote{Also there.} text.\n\\end{document}\n",
        );
        let t = c.tree();
        assert_eq!(t.matches("MarginNote").count(), 2, "{t}");
        assert!(!t.contains("Footnote {"), "{t}");
        assert_eq!(c.doc.class.family, crate::tree::ClassFamily::Tufte);
    }
}
