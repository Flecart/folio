//! Spec tests of the book and template features: glossaries and acronym, margin notes,
//! `picture`, breakable tcolorboxes, `\char`, two-column indexes, the contents depth at
//! the call, `\linespread`, the exam class and class-dependent kernel environments,
//! `\begingroup` groups, short enumerate labels, `\pagebreak[n]` and the index style.
#![allow(clippy::unwrap_used)]

use folio_diag::{DiagSink, SourceMap};
use folio_layout::{BoxNode, FileKind, FileResolver, Node as L, Scaled, Whatsit};
use std::fmt::Write as _;

fn build(src: &str) -> (folio_doc::Document, folio_syntax::Ast, DiagSink) {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    (doc, ex.ast, sink)
}

fn pages(src: &str) -> Option<Vec<folio_layout::PageBox>> {
    let k = folio_doc::testing::resolver();
    folio_testkit::require(k.find("cmr10.tfm", FileKind::Tfm), "cmr10.tfm")?;
    let (doc, ast, _) = build(src);
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    Some(r.laid.pages)
}

/// The text of a page (glyphs only, a space for glue), lines in order.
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
            L::HList(b) | L::VList(b) => text(&b.list, s),
            _ => {}
        }
    }
}

fn page_text(p: &folio_layout::PageBox) -> String {
    let mut s = String::new();
    text(&p.content.list, &mut s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn any_box(list: &[L], f: &dyn Fn(&BoxNode) -> bool) -> bool {
    list.iter().any(|n| match n {
        L::HList(b) | L::VList(b) => f(b) || any_box(&b.list, f),
        _ => false,
    })
}

fn fills(list: &[L]) -> usize {
    list.iter()
        .map(|n| match n {
            L::HList(b) | L::VList(b) => fills(&b.list),
            L::Whatsit(w) if matches!(**w, Whatsit::Fill(_)) => 1,
            _ => 0,
        })
        .sum()
}

#[test]
fn s5_8_glossaries_first_use_and_list() {
    let src = r"\documentclass{article}\usepackage{glossaries}
\newacronym{api}{API}{application programming interface}
\newglossaryentry{set}{name={set},description={a collection},plural={sets}}
\begin{document}
\gls{api} and \gls{api}; \Gls{set}, \glspl{set}, \acrlong{api}.
\printglossary
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(
        t.contains("application programming interface (API) and API; Set, sets, application programming interface."),
        "{t}"
    );
    assert!(t.contains("Glossary"), "{t}");
    assert!(
        t.contains("API application programming interface. 1"),
        "{t}"
    );
    assert!(t.contains("set a collection. 1"), "{t}");
}

#[test]
fn s5_8_acronym_list_and_uses() {
    let src = r"\documentclass{article}\usepackage[printonlyused]{acronym}
\begin{document}
\begin{acronym}\acro{UML}{Unified Modeling Language}\acro{NV}{Never Used}\end{acronym}
\ac{UML}, \ac{UML}, \acf{UML}, \acp{UML}.
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(t.contains("UML Unified Modeling Language"), "{t}");
    assert!(!t.contains("Never"), "printonlyused: {t}");
    assert!(
        t.contains("Unified Modeling Language (UML), UML, Unified Modeling Language (UML), UMLs."),
        "{t}"
    );
}

#[test]
fn s5_4_marginpar_takes_no_room_and_is_set() {
    let body = "Some text in a paragraph that runs over more than one line, so that the note \
                sits beside a line of a paragraph and not on its own.";
    let a = format!("\\documentclass{{article}}\\begin{{document}}{body}\\end{{document}}");
    let b = format!(
        "\\documentclass{{article}}\\begin{{document}}{body}\\marginpar{{Note}}\\end{{document}}"
    );
    let (Some(pa), Some(pb)) = (pages(&a), pages(&b)) else {
        return;
    };
    assert_eq!(pa.len(), pb.len());
    let ta = page_text(&pa[0]);
    let tb = page_text(&pb[0]);
    assert!(tb.contains("Note") && !ta.contains("Note"), "{tb}");
}

#[test]
fn s5_4_picture_is_a_box_of_its_size() {
    let src = r"\documentclass{article}\begin{document}
\setlength{\unitlength}{2pt}\begin{picture}(50,25)(0,0)
\put(0,0){\line(1,0){50}}\put(10,10){\circle{8}}\put(5,5){Text}
\put(0,0){\vector(1,1){20}}\multiput(0,20)(10,0){3}{\circle*{2}}
\end{picture}
\end{document}";
    let Some(p) = pages(src) else { return };
    let list = &p[0].content.list;
    assert!(any_box(list, &|b| b.width == Scaled::pt(100)
        && b.height == Scaled::pt(50)
        && b.depth == Scaled::ZERO));
    assert!(fills(list) >= 6, "lines and circles are filled paths");
    assert!(page_text(&p[0]).contains("Text"));
}

#[test]
fn s5_8_breakable_tcolorbox_splits_with_a_frame_per_part() {
    let para = "Words that fill the box line after line until the page is full. ".repeat(12);
    let body = format!("{para}\n\n").repeat(10);
    let src = format!(
        "\\documentclass{{article}}\\usepackage{{tcolorbox}}\\begin{{document}}\
         \\begin{{tcolorbox}}[breakable]\n{body}\\end{{tcolorbox}}\\end{{document}}"
    );
    let Some(p) = pages(&src) else { return };
    assert!(p.len() >= 2, "the box breaks across pages");
    for pg in &p {
        assert!(
            fills(&pg.content.list) >= 2,
            "every part has its frame and interior"
        );
    }
    let unbreakable = src.replace("[breakable]", "");
    let Some(q) = pages(&unbreakable) else { return };
    assert_eq!(q.len(), 1, "an unbreakable box stays in one piece");
}

#[test]
fn s5_3_char_is_a_slot_of_the_current_font() {
    let (doc, _, _) = build(
        r"\documentclass{article}\begin{document}\texttt{\char`\\x \char'134 \symbol{92}}\end{document}",
    );
    let d = doc.dump();
    assert_eq!(d.matches("\\u{f25c}").count(), 3, "{d}");
}

#[test]
fn s7_index_is_set_in_two_columns() {
    let mut src =
        String::from("\\documentclass{article}\\usepackage{makeidx}\\makeindex\\begin{document}x");
    for i in 0..80 {
        let _ = write!(src, "\\index{{a{i:03}}}");
    }
    src.push_str("\\printindex\\end{document}");
    let Some(p) = pages(&src) else { return };
    assert_eq!(p.len(), 2, "80 entries fit in the two columns of one page");
}

#[test]
fn s5_4_contents_depth_is_the_one_at_the_call() {
    let src = r"\documentclass{article}\begin{document}
\setcounter{tocdepth}{0}\tableofcontents\setcounter{tocdepth}{3}
\section{Alpha}\subsection{Beta}
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    let toc = t.split("Alpha").next().unwrap();
    assert!(!toc.contains("Beta"), "{t}");
    assert!(
        t.matches("Alpha").count() == 1,
        "tocdepth 0 lists no section: {t}"
    );
}

/// The codes of the parser's diagnostics.
fn parse_codes(src: &str) -> Vec<&'static str> {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (_, d) = folio_syntax::parse(&sm, f);
    d.iter().map(|d| d.code.id).collect()
}

#[test]
fn s4_1_book_has_no_abstract_environment() {
    let def =
        r"\newenvironment{abstract}{\begin{center}}{\end{center}}\begin{document}\end{document}";
    assert!(!parse_codes(&format!("\\documentclass{{book}}{def}")).contains(&"E0201"));
    assert!(parse_codes(&format!("\\documentclass{{article}}{def}")).contains(&"E0201"));
    assert!(!parse_codes(
        r"\documentclass{memoir}\renewenvironment{abstract}{}{}\begin{document}\end{document}"
    )
    .contains(&"E0202"));
}

#[test]
fn s5_3_linespread_scales_the_baselineskip() {
    let doc = |f: &str| {
        format!(
            "\\documentclass{{article}}\\linespread{{{f}}}\\begin{{document}}{}\\end{{document}}",
            "word ".repeat(400)
        )
    };
    let (Some(a), Some(b)) = (pages(&doc("1")), pages(&doc("2"))) else {
        return;
    };
    assert!(b.len() > a.len() || page_text(&b[0]).len() < page_text(&a[0]).len());
}

#[test]
fn s5_7_exam_question_lists() {
    let src = r"\documentclass{exam}\begin{document}
\begin{questions}
\question[10] First.
\begin{parts}\part[2] One. \part Two.\end{parts}
\question Second.
\begin{choices}\choice Yes \CorrectChoice No\end{choices}
\end{questions}
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(t.contains("1. (10 points) First."), "{t}");
    assert!(t.contains("(a) (2 points) One. (b) Two."), "{t}");
    assert!(t.contains("2. Second. A. Yes B. No"), "{t}");
}

#[test]
fn s5_7_let_clearpage_relax_keeps_heads_on_the_page() {
    let src = r"\documentclass{report}\begin{document}
\begingroup\let\clearpage\relax\let\cleardoublepage\relax
\chapter*{A}x\chapter*{B}y\endgroup
\chapter*{C}z
\end{document}";
    let Some(p) = pages(src) else { return };
    assert_eq!(p.len(), 2, "A and B share a page, C starts the next");
}

fn codes(src: &str) -> Vec<&'static str> {
    let (_, _, sink) = build(src);
    sink.diagnostics().iter().map(|d| d.code.id).collect()
}

// SPEC §2.5: an environment that writes its verbatim body to a file and reads it back
// (lshort's `example`, D-082) sets the body twice: verbatim and typeset
#[test]
fn s2_5_echo_environment_reads_its_body_back() {
    let src = r"\documentclass{article}\usepackage{verbatim}
\makeatletter\newwrite\ex@out
\newenvironment{example}{\begingroup\immediate\openout\ex@out\jobname.exa
\def\verbatim@processline{\immediate\write\ex@out{\the\verbatim@line}}\verbatim@start}
{\immediate\closeout\ex@out\endgroup\par\verbatiminput{\jobname.exa}\par
\fbox{\input{\jobname.exa}}\par}
\makeatother
\begin{document}
\begin{example}
It is \textbf{bold}.
\end{example}
\end{document}";
    let Some(p) = pages(src) else { return };
    let t = page_text(&p[0]);
    assert!(t.contains("\\textbf{bold}"), "{t}");
    assert!(t.contains("It is bold."), "{t}");
    assert!(!t.contains(".exa"), "{t}");
}

// SPEC §4.5: a register after a factor is a term of the expression, not an assignment
#[test]
fn s4_5_register_after_factor_is_no_assignment() {
    let src = r"\documentclass{article}\newlength{\outdent}\setlength{\outdent}{1cm}
\begin{document}\begin{minipage}{0.5\outdent+0.46\linewidth-3mm}x\end{minipage}
\end{document}";
    let Some(p) = pages(src) else { return };
    assert!(!page_text(&p[0]).contains("setlength"));
    assert!(!codes(src).contains(&"W0301"), "{:?}", codes(src));
}

// SPEC §4.1: a \renewcommand inside a macro body runs at the use (Inkscape's pdf_tex)
#[test]
fn s4_1_renewcommand_in_a_body_is_no_error() {
    let src = r"\documentclass{article}\begin{document}
\providecommand\transparent[1]{\renewcommand\transparent[1]{}}x\end{document}";
    assert!(!codes(src).contains(&"E0202"), "{:?}", codes(src));
}

// SPEC §2.5/§5.7: a command alone in a lenient group, and the rest of a named command
#[test]
fn s5_7_memoir_style_and_cmd_arguments_are_lenient() {
    let src = r"\documentclass{memoir}\setsecheadstyle{\scshape\MakeUppercase}
\begin{document}\cmd{\label} and \cmd{\chapter*}.\end{document}";
    assert!(!codes(src).contains(&"E0107"), "{:?}", codes(src));
}

// SPEC §3.4: a command alone in a user macro's argument may take its argument from the
// macro's body
#[test]
fn s3_4_command_alone_in_a_user_argument() {
    let src = r"\documentclass{article}\newcommand{\B}[2]{#1{#2}}
\begin{document}\B{\c}{c} and \B{\textbf}{x}\end{document}";
    assert!(!codes(src).contains(&"E0107"), "{:?}", codes(src));
}

// SPEC §5.8: \nicefrac in math takes math arguments
#[test]
fn s5_8_nicefrac_in_math() {
    let src = r"\documentclass{article}\usepackage{nicefrac}\begin{document}
$\nicefrac{1}{y_n}$ and \nicefrac{1}{2}\end{document}";
    assert!(!codes(src).contains(&"E0110"), "{:?}", codes(src));
}

// SPEC §5.8: mathpartir rules (D-083)
#[test]
fn s5_8_mathpartir_rules() {
    let src = r"\documentclass{article}\usepackage{mathpartir}\begin{document}
\begin{mathpar}\inferrule*[right=$\Pi$]{a \\ b}{c}\and\inferrule{d}{e}\end{mathpar}
\end{document}";
    let c = codes(src);
    assert!(!c.iter().any(|c| c.starts_with('E')), "{c:?}");
}

// SPEC §5.8: the preamble's lengths apply after fullpage's block
#[test]
fn s5_8_fullpage_then_preamble_lengths() {
    let body = "x\\par ".repeat(120);
    let doc = |extra: &str| {
        format!(
            "\\documentclass{{article}}\\usepackage{{fullpage}}{extra}\\begin{{document}}{body}\\end{{document}}"
        )
    };
    let (Some(a), Some(b)) = (
        pages(&doc("")),
        pages(&doc("\\addtolength{\\textheight}{2in}")),
    ) else {
        return;
    };
    assert!(b.len() < a.len(), "{} vs {}", a.len(), b.len());
}

// SPEC §5.3: libertine and newpxtext set the text families
#[test]
fn s5_3_text_font_packages() {
    for (pkg, fam) in [
        ("libertine", "LinuxLibertineT-TLF"),
        ("newpxtext", "zpltlf"),
    ] {
        let (doc, _, _) = build(&format!(
            "\\documentclass{{article}}\\usepackage{{{pkg}}}\\begin{{document}}x\\end{{document}}"
        ));
        assert_eq!(
            doc.settings.names.get("rmdefault").map(String::as_str),
            Some(fam)
        );
    }
}

// SPEC §5.3: `\begingroup..\endgroup` in one list scopes sizes and lengths like braces
#[test]
fn s5_3_begingroup_is_a_group() {
    let dump = |body: &str| {
        let (doc, _, _) = build(&format!(
            "\\documentclass{{book}}\\begin{{document}}{body}\\end{{document}}"
        ));
        doc.dump()
    };
    let grouped = dump("\\begingroup\\footnotesize\\setlength{\\parskip}{9pt}a\\par\\endgroup b");
    let braced = dump("{\\footnotesize\\setlength{\\parskip}{9pt}a\\par}b");
    assert_eq!(grouped, braced);
}

// SPEC §5.4: the enumerate package's short labels (`[(i)]`), enumitem's with shortlabels
#[test]
fn s5_4_enumerate_short_labels() {
    for pre in [
        "\\usepackage{enumerate}",
        "\\usepackage[shortlabels]{enumitem}",
    ] {
        let (doc, _, _) = build(&format!(
            "\\documentclass{{article}}{pre}\\begin{{document}}\\begin{{enumerate}}[(i)]\\item a\\item b\\end{{enumerate}}\\end{{document}}"
        ));
        let d = doc.dump();
        assert!(d.contains("(ii)"), "{pre}: {d}");
    }
    let (doc, _, _) = build(
        "\\documentclass{article}\\usepackage{enumitem}\\begin{document}\\begin{enumerate}[nosep]\\item a\\end{enumerate}\\end{document}",
    );
    assert!(doc.dump().contains("1."), "a key alone stays a key");
}

// SPEC §6.3: `\pagebreak[n]` for n < 4 is a penalty, not a forced break
#[test]
fn s6_3_pagebreak_with_priority_is_a_penalty() {
    let doc = |req: &str| {
        format!("\\documentclass{{article}}\\begin{{document}}a\\par{req} b\\end{{document}}")
    };
    let (Some(a), Some(b)) = (pages(&doc("\\pagebreak[2]")), pages(&doc("\\pagebreak"))) else {
        return;
    };
    assert_eq!((a.len(), b.len()), (1, 2));
}

// SPEC §7: the document's `.ist` sets the index's special characters (D-084)
#[test]
fn s7_index_style_actual_character() {
    let st =
        folio_doc::IndexStyle::parse("% memman.ist\nactual '?' % ? instead of @\nquote '\\\\'\n");
    assert_eq!((st.actual, st.quote, st.level), ('?', '\\', '!'));
    let mut sm = SourceMap::new();
    let f = sm
        .add_file(
            "t.tex",
            "\\documentclass{article}\\usepackage{makeidx}\\makeindex\\begin{document}x\\index{key?Shown}\\index{a@b}\\end{document}",
        )
        .unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let opts = folio_doc::BuildOptions {
        index_style: st,
        ..Default::default()
    };
    let doc = folio_doc::build(&ex.ast, opts, &mut sink);
    let sorts: Vec<&str> = doc.index.iter().map(|e| e.levels[0].0.as_str()).collect();
    assert_eq!(sorts, ["key", "a@b"]);
}

// SPEC §4.5: a character-code parameter assignment prints nothing
#[test]
fn s4_5_endlinechar_assignment_prints_nothing() {
    let (doc, _, _) = build(
        "\\documentclass{book}\\begin{document}\\begingroup\\endlinechar=-1 x\\endgroup\\end{document}",
    );
    let d = doc.dump();
    assert!(!d.contains("=-1") && d.contains('x'), "{d}");
}

// SPEC §7: index display texts are parsed and expanded ahead (on worker threads) and a
// text's nodes are reused only while building it reads no counter
#[test]
fn s7_index_entries_built_ahead_keep_counter_values() {
    let mut src =
        String::from("\\documentclass{article}\\usepackage{makeidx}\\makeindex\\begin{document}");
    for i in 0..40 {
        write!(
            src,
            "\\index{{k{i}@\\texttt{{w{i}}}}}\\index{{k{i}@\\texttt{{w{i}}}}}"
        )
        .unwrap();
    }
    src.push_str(
        "\\section{A}\\index{s@\\thesection}\\section{B}\\index{s@\\thesection}\\end{document}",
    );
    let (doc, _, _) = build(&src);
    assert_eq!(doc.index.len(), 82);
    let shown = |e: &folio_doc::tree::IndexEntry| format!("{:?}", e.levels[0].1);
    assert_eq!(shown(&doc.index[0]), shown(&doc.index[1]));
    assert!(
        shown(&doc.index[0]).contains("w0"),
        "{}",
        shown(&doc.index[0])
    );
    let (a, b) = (shown(&doc.index[80]), shown(&doc.index[81]));
    assert!(a.contains("\"1\"") && b.contains("\"2\""), "{a} {b}");
}
