//! Spec tests of the corpus long tail: algorithm2e, physics/braket, macro arguments in
//! alignment bodies, the amsart front matter, `\thanks` in the standard classes,
//! `\numberwithin[..]`, the acmart formats, revtex's and elsarticle's defaults, `IEEEtran`'s
//! `\IEEEPARstart` and plain-text marks.
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_layout::{FileKind, FileResolver, Node as L, Scaled};

/// The document, its expanded AST and every diagnostic (`CODE message`); the native
/// packages' TeX layers are spliced as the CLI does.
fn build(src: &str) -> (folio_doc::Document, folio_syntax::Ast, Vec<String>) {
    let base = folio_doc::SearchDirs::single(".");
    let k = folio_layout::KpseResolver::new("pdflatex");
    let find = move |f: &str| k.find(f, FileKind::Tex);
    let (src, _) = folio_doc::packages::splice_packages(
        src,
        &base,
        &find,
        folio_doc::packages::SpliceMode::All,
    );
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", &src).unwrap();
    let (ast, parse_diags) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    let codes = parse_diags
        .iter()
        .chain(sink.diagnostics())
        .map(|d| format!("{} {}", d.code.id, d.message))
        .collect();
    (doc, ex.ast, codes)
}

fn pages(src: &str) -> Option<Vec<folio_layout::PageBox>> {
    let k = folio_layout::KpseResolver::new("pdflatex");
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let (doc, ast, _) = build(src);
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    Some(r.laid.pages)
}

/// The text of a page (glyphs only, a space for glue).
fn text(list: &[L], s: &mut String) {
    for n in list {
        match n {
            L::Glyph(g) => s.push(char::from(u8::try_from(g.ch).unwrap_or(b'?'))),
            L::Ligature(l) => s.extend(
                l.orig
                    .iter()
                    .map(|&c| char::from(u8::try_from(c).unwrap_or(b'?'))),
            ),
            L::Glue(_) => s.push(' '),
            L::HList(b) => text(&b.list, s),
            L::VList(b) => {
                for n in &b.list {
                    text(std::slice::from_ref(n), s);
                    s.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn page_text(p: &folio_layout::PageBox) -> String {
    let mut s = String::new();
    text(&p.content.list, &mut s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// SPEC §5.8 (algorithm2e): statements become numbered lines, `\;` ends them with `;`,
/// blocks close with `end` lines, `\KwIn` lines are unnumbered, `ruled` captions.
#[test]
fn s5_8_algorithm2e_lines_blocks_and_numbers() {
    let src = r"\documentclass{article}
\usepackage[ruled,linesnumbered]{algorithm2e}
\begin{document}
\begin{algorithm}
\caption{Search}
\KwIn{data $D$}
Set $c$\;
\For{each $x$}{
  \eIf{$x$ good}{keep $x$\;}{drop $x$\;}
}
\Return{$c$}
\end{algorithm}
\end{document}";
    let (_, _, c) = build(src);
    assert!(
        c.iter()
            .all(|m| !m.starts_with('E') && !m.contains("W0001")),
        "{c:?}"
    );
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    for want in [
        "Algorithm 1: Search",
        "Input: data",
        "1 Set c;",
        "2 for each x do",
        "3 if x good then",
        "4 keep x;",
        "5 else",
        "6 drop x;",
        "7 end",
        "8 end",
        "9 return c",
    ] {
        assert!(t.contains(want), "`{want}` in {t}");
    }
}

/// SPEC §5.8 (algorithm2e): `vlined` drops the end lines, `\DontPrintSemicolon` the
/// semicolons, and `\tcp*` ends its line with the comment.
#[test]
fn s5_8_algorithm2e_vlined_semicolons_and_comments() {
    let src = r"\documentclass{article}
\usepackage[vlined]{algorithm2e}
\begin{document}
\begin{algorithm}
\DontPrintSemicolon
\While{$i<n$}{step\tcp*{advance} \lIf{$i$ odd}{skip}}
done\;
\end{algorithm}
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(
        t.contains("while i < n do step // advance if i odd then skip done"),
        "{t}"
    );
    assert!(!t.contains(';') && !t.contains("end"), "{t}");
}

/// SPEC §5.8 (physics, braket): the notation macros expand without unknown commands or
/// mode errors, starred and parenthesised forms included.
#[test]
fn s5_8_physics_and_braket_macros() {
    let src = r"\documentclass{article}
\usepackage{physics}
\begin{document}
$\qty(\frac{a}{b}) \abs{x} \abs*{y} \norm{v} \vb{F} \grad\phi \dv{f}{x} \pdv[2]{f}{x}
\pdv{f}{x}{y} \bra{\psi}\ket{\phi} \braket{a}{b} \expval{A}{\psi} \mel{n}{H}{m}
\order{x^2} \comm{A}{B} \mqty(a & b \\ c & d) \Tr\rho$
\end{document}";
    let (_, _, c) = build(src);
    assert!(c.is_empty(), "{c:?}");
    let src2 = r"\documentclass{article}
\usepackage{braket}
\begin{document}
$\bra{a}\ket{b}\braket{a|b}\set{x | x>0}\Braket{\phi|\psi}$
\end{document}";
    let (_, _, c) = build(src2);
    assert!(c.is_empty(), "{c:?}");
}

/// SPEC §4.2: an argument whose `#n` stands in an alignment body holds cells; its `&`
/// are no mode errors and split the cells after the substitution.
#[test]
fn s4_2_argument_in_an_alignment_body_holds_cells() {
    let src = r"\documentclass{article}
\usepackage{amsmath}
\newcommand\mat[1]{\begin{pmatrix}#1\end{pmatrix}}
\begin{document}
$\mat{a & b \\ c & d}$
\end{document}";
    let (_, ast, c) = build(src);
    assert!(c.iter().all(|m| !m.contains("E0111")), "{c:?}");
    // two rows of two cells
    let mut rows = Vec::new();
    for i in 1..u32::try_from(ast.len()).unwrap() {
        if let folio_syntax::NodeKind::Row(r) = ast.kind(folio_syntax::NodeId(i)) {
            rows.push(r.cells.len());
        }
    }
    // the substituted rows (the template's own single-cell row stays in the arena)
    assert_eq!(rows.iter().filter(|&&n| n == 2).count(), 2, "{rows:?}");
}

/// SPEC §5.7 (amsart): the title block, the unmarked first-page notes, the abstract
/// before `\maketitle` and the addresses at the end of the document.
#[test]
fn s5_7_amsart_front_matter() {
    let src = r"\documentclass{amsart}
\begin{document}
\title[Short]{On Engines}
\author{Ada Lovelace}
\address{Analytical Engines, London\\ UK}
\email{ada@example.org}
\author{Charles Babbage}
\curraddr{}
\subjclass[2020]{Primary 68Q05}
\keywords{engines}
\begin{abstract}We study engines.\end{abstract}
\maketitle
\section{Introduction}
Text.
\end{document}";
    let (_, _, c) = build(src);
    assert!(c.iter().all(|m| !m.contains("W0001")), "{c:?}");
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    for want in [
        "ON ENGINES",
        "ADA LOVELACE AND CHARLES BABBAGE",
        "Abstract. We study engines.",
        "1. Introduction",
        "Mathematics Subject Classification. Primary 68Q05.",
        "Key words and phrases. engines.",
        "Email address: ada@example.org",
    ] {
        assert!(t.contains(want), "`{want}` in {t}");
    }
    // `Analytical Engines, London, UK` in small capitals: the lower case is the font's
    assert!(t.contains("London, UK"), "{t}");
    assert!(!t.contains("Current address"), "{t}");
}

/// SPEC §5.7 (amsart): numbers on the left (`leqno`) and `\numberwithin` with amsmath's
/// optional format argument absent.
#[test]
fn s5_7_amsart_leqno_and_numberwithin() {
    let src = r"\documentclass{amsart}
\numberwithin{equation}{section}
\begin{document}
\section{A}
\begin{equation} x = 1 \end{equation}
\end{document}";
    let (doc, _, _) = build(src);
    assert!(doc.leqno());
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(t.contains("(1.1)x = 1"), "{t}");
}

/// SPEC §5.7: `\thanks` in the author line of the standard classes is a marked footnote.
#[test]
fn s5_7_thanks_in_the_author_line_are_footnotes() {
    let src = r"\documentclass{article}
\title{T\thanks{First.}}
\author{A\thanks{Second.} \and B}
\begin{document}
\maketitle
Text.
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    // the marks are in the title and author lines, the notes at the foot
    assert!(t.starts_with("T* A"), "{t}");
    assert!(t.contains("*First.") && t.contains("Second."), "{t}");
}

/// SPEC §5.7 (acmart): `acmsmall` is one column on a 6.75in by 10in page.
#[test]
fn s5_7_acmart_acmsmall_geometry() {
    let src = r"\documentclass[acmsmall]{acmart}
\begin{document}
Text.
\end{document}";
    let (doc, _, _) = build(src);
    assert!(!doc.class.twocolumn);
    let Some(p) = pages(src) else { return };
    let w = p[0].width;
    assert!((w - Scaled::parse("6.75in").unwrap()).0.abs() < 2, "{w:?}");
}

/// SPEC §5.7: `IEEEtran`'s `\IEEEPARstart` sets the word in capitals; marks are plain text.
#[test]
fn s5_7_ieeeparstart_and_plain_text_marks() {
    let src = r"\documentclass[journal]{IEEEtran}
\begin{document}
\markboth{Journal}{Shell \MakeLowercase{\textit{et al.}}: Demo}
\IEEEPARstart{T}{his} demo.
\end{document}";
    let (doc, _, _) = build(src);
    let marks: Vec<String> = doc
        .body
        .iter()
        .filter_map(|n| match n {
            folio_doc::tree::Node::Mark { right, .. } => Some(right.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(marks, vec!["Shell et al.: Demo".to_string()]);
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(t.contains("THIS demo."), "{t}");
}

/// SPEC §5.7 (elsarticle): the highlights page comes before the title page.
#[test]
fn s5_7_elsarticle_highlights_page() {
    let src = r"\documentclass[preprint]{elsarticle}
\journal{Some Journal}
\begin{document}
\begin{frontmatter}
\title{T}
\author{A}
\affiliation{organization={Org},city={City}}
\begin{highlights}
\item First point
\end{highlights}
\end{frontmatter}
Body.
\end{document}";
    let Some(p) = pages(src) else { return };
    assert!(p.len() >= 2, "{}", p.len());
    let t0 = page_text(&p[0]);
    assert!(
        t0.contains("Highlights") && t0.contains("First point"),
        "{t0}"
    );
    let t1 = page_text(&p[1]);
    assert!(t1.contains("Org, City"), "{t1}");
    assert!(t1.contains("Preprint submitted to Some Journal"), "{t1}");
}
