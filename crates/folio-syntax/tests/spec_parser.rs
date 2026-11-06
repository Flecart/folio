//! Spec tests for SPEC §2 (lexing, as seen through the parser) and §3 (syntax), plus
//! AST and diagnostic snapshots of representative inputs.

mod common;

use common::{codes, dump, parse, render};
use folio_diag::SourceMap;
use folio_syntax::ast::{ArgValue, NodeKind};

fn first(src: &str) -> (common::Parsed, folio_syntax::NodeId) {
    let p = parse(src);
    let id = p.ast.root_children()[0];
    (p, id)
}

// ---- §2 ---------------------------------------------------------------------------------

#[test]
fn s2_3_sty_files_have_at_letters() {
    let mut sm = SourceMap::new();
    let f = sm
        .add_file("pkg.sty", r"\def\my@cmd{x}\my@cmd")
        .expect("small");
    let (ast, diags) = folio_syntax::parse(&sm, f);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(ast.command_name(ast.root_children()[1]), Some("my@cmd"));
    // in a .tex file, `@` is not a letter
    let p = parse(r"\def\my@cmd{x}");
    assert!(
        codes(&p.diags).contains(&"W0106"),
        "delimited def: {:?}",
        codes(&p.diags)
    );
}

#[test]
fn s2_3_makeatletter_is_lexical() {
    let p = parse(r"\makeatletter\newcommand\a@b{x}\makeatother\a@b");
    // after \makeatother, `\a@b` is `\a` followed by text `@b`
    let names: Vec<_> = p
        .ast
        .root_children()
        .iter()
        .filter_map(|&n| p.ast.command_name(n))
        .collect();
    assert_eq!(names, vec!["makeatletter", "makeatother", "a"]);
}

#[test]
fn s2_4_paragraph_and_space_nodes() {
    let d = dump("a  b\n\n\n c");
    assert_eq!(
        d,
        "Root\n  Text \"a\"\n  Space\n  Text \"b\"\n  ParBreak\n  Text \"c\"\n"
    );
}

#[test]
fn s2_5_verbatim_is_raw() {
    let (p, id) = first("\\begin{verbatim}\n  \\end{x} $ { % #\n\\end{verbatim}after");
    let NodeKind::Environment(e) = p.ast.kind(id) else {
        panic!("env")
    };
    let NodeKind::VerbatimText(t) = p.ast.kind(e.body[0]) else {
        panic!("verbatim body")
    };
    assert_eq!(p.ast.str(*t), "\n  \\end{x} $ { % #\n");
    assert!(p.diags.is_empty());
    assert_eq!(p.ast.root_children().len(), 2);
}

#[test]
fn s2_5_verb_and_v_arguments() {
    let p = parse(r"\verb|a%b{| \verb*+x+ \usepackage{url}\url{a%b#c}");
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    let ids = p.ast.root_children();
    let NodeKind::Command(c) = p.ast.kind(ids[0]) else {
        panic!()
    };
    assert_eq!(
        c.args[1].value,
        ArgValue::Verbatim(p.ast.interner.find("a%b{").expect("interned"))
    );
    let NodeKind::Command(c) = p.ast.kind(ids[2]) else {
        panic!()
    };
    assert_eq!(c.args[0].value, ArgValue::Bool(true));
}

#[test]
fn s2_5_registered_verbatim_environment() {
    let mut table = folio_syntax::SignatureTable::kernel();
    table.register_verbatim_env(
        "myverb",
        folio_syntax::Signature::parse("o").expect("valid"),
    );
    let mut sm = SourceMap::new();
    let f = sm
        .add_file("a.tex", r"\begin{myverb}[x]}{\end{myverb}")
        .expect("small");
    let opts = folio_syntax::ParseOptions {
        table: Some(table),
        at_letter: None,
    };
    let mut sink = folio_diag::DiagSink::new();
    let ast = folio_syntax::parse_with(&sm, f, &opts, &mut sink);
    assert!(sink.is_empty());
    let NodeKind::Environment(e) = ast.kind(ast.root_children()[0]) else {
        panic!()
    };
    assert!(matches!(ast.kind(e.body[0]), NodeKind::VerbatimText(t) if ast.str(*t) == "}{"));
}

#[test]
fn s2_5_unterminated_verbatim_reports() {
    let p = parse("\\verb|abc\nx \\begin{verbatim} y");
    assert_eq!(codes(&p.diags), vec!["E0004", "E0005"]);
}

#[test]
fn s2_6_spans_cover_source() {
    let src = r"\section{A} $x^2$ \begin{center}c\end{center}";
    let p = parse(src);
    let ids = p.ast.root_children();
    let texts: Vec<&str> = ids.iter().map(|&i| &src[p.ast.span(i).range()]).collect();
    assert_eq!(
        texts,
        vec![
            r"\section{A}",
            " ",
            "$x^2$",
            " ",
            r"\begin{center}c\end{center}"
        ]
    );
}

// ---- §3.1 -------------------------------------------------------------------------------

#[test]
fn s3_1_end_must_match_and_cites_both_spans() {
    let p = parse(r"\begin{itemize}\item ok\end{enumerate}");
    assert_eq!(codes(&p.diags), vec!["E0103"]);
    let d = &p.diags[0];
    assert_eq!(d.labels.len(), 2);
    assert!(d.labels[0].primary && !d.labels[1].primary);
    assert_eq!(
        &p.sm.file(p.ast.file).text()[d.labels[1].span.range()],
        r"\begin{itemize}"
    );
    assert_eq!(d.suggestions[0].replacement, r"\end{itemize}");
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s3_1_unclosed_inner_environment_recovers_at_outer_end() {
    let p = parse(r"\begin{center}\begin{itemize}\item x\end{center} after");
    assert_eq!(codes(&p.diags), vec!["E0105"]);
    // `after` is outside both environments
    assert_eq!(p.ast.root_children().len(), 3);
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s3_1_unmatched_end_and_braces() {
    let p = parse("a } b \\end{x} {c");
    assert_eq!(codes(&p.diags), vec!["E0101", "E0104", "E0102"]);
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s3_1_brace_closes_unclosed_environment() {
    let p = parse(r"\textbf{\begin{center}x} y");
    assert_eq!(codes(&p.diags), vec!["E0105"]);
    assert_eq!(p.ast.root_children().len(), 3);
}

#[test]
fn s3_1_math_forms() {
    let d = dump(r"$a$ \(b\) \[c\] $$d$$");
    insta::assert_snapshot!(d);
    let p = parse("$$x$$");
    assert_eq!(codes(&p.diags), vec!["W0004"]);
}

#[test]
fn s3_1_inline_math_ends_at_paragraph() {
    let p = parse("$x\n\ny$");
    assert_eq!(codes(&p.diags), vec!["E0109", "E0109"]);
}

// ---- §3.2 -------------------------------------------------------------------------------

#[test]
fn s3_2_signatures_drive_arguments() {
    let d = dump(r"\section*[short]{Long} \includegraphics[width=2cm]{a.png}");
    insta::assert_snapshot!(d);
}

#[test]
fn s3_2_package_signatures_load_with_usepackage() {
    let p = parse(r"\eqref{x}");
    assert_eq!(codes(&p.diags), vec!["W0001"]);
    let p = parse(r"\usepackage{amsmath}\eqref{x}");
    assert!(p.diags.is_empty());
    let p = parse(r"\usepackage{nosuchpkg}");
    assert_eq!(codes(&p.diags), vec!["W0003"]);
}

#[test]
fn s3_2_xparse_signature_types() {
    let src =
        r"\NewDocumentCommand\x{s o m t+ r() d<> e{^_} O{dflt}}{}\x*[o]{m}+(r)<d>^{up}_{down}[O]";
    let p = parse(src);
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    let NodeKind::Command(c) = p.ast.kind(p.ast.root_children()[1]) else {
        panic!()
    };
    assert_eq!(c.args.len(), 9);
    assert!(c.args.iter().all(|a| a.value != ArgValue::Absent));
    insta::assert_snapshot!(p.ast.dump_node(p.ast.root_children()[1], false));
}

#[test]
fn s3_2_definitions_are_visible_from_their_position() {
    // §4.3: before the definition, \foo is unknown (greedy); after it, it has 2 args
    let p = parse(r"\foo{a}\newcommand\foo[2]{#1#2}\foo{a}{b}");
    assert_eq!(codes(&p.diags), vec!["W0001", "W0006"]);
    let ids = p.ast.root_children();
    let NodeKind::Command(c) = p.ast.kind(ids[0]) else {
        panic!()
    };
    assert!(!c.known);
    let NodeKind::Command(c) = p.ast.kind(ids[2]) else {
        panic!()
    };
    assert!(c.known && c.args.len() == 2);
}

// ---- §3.3 -------------------------------------------------------------------------------

#[test]
fn s3_3_unknown_command_is_greedy_with_one_warning() {
    let p = parse(r"\foo[a]{b}{c} d \foo x");
    assert_eq!(codes(&p.diags), vec!["W0001"]);
    let NodeKind::Command(c) = p.ast.kind(p.ast.root_children()[0]) else {
        panic!()
    };
    assert_eq!(c.args.len(), 3);
    assert_eq!(p.ast.stats.unknown_commands[0].count, 2);
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s3_3_unknown_command_suggests_similar_name() {
    let p = parse(r"\sectoin{x}");
    assert_eq!(p.diags[0].suggestions[0].replacement, r"\section");
}

#[test]
fn s3_3_unknown_environment_warns_and_keeps_body() {
    let p = parse(r"\begin{foo}[x]{y} a^b & c \end{foo}");
    // body of an unknown environment is lenient (no mode errors)
    assert_eq!(codes(&p.diags), vec!["W0002"]);
}

// ---- §3.4 -------------------------------------------------------------------------------

#[test]
fn s3_4_single_token_arguments() {
    assert_eq!(dump(r"$\frac12$"), dump(r"$\frac{1}{2}$"));
    assert_eq!(dump(r"$\frac\alpha\beta$"), dump(r"$\frac{\alpha}{\beta}$"));
    assert_eq!(dump(r"\textbf x"), dump(r"\textbf{x}"));
    // a control sequence argument takes its own arguments
    assert_eq!(dump(r"$\sqrt\frac{1}{2}$"), dump(r"$\sqrt{\frac{1}{2}}$"));
}

#[test]
fn s3_4_whitespace_skipped_before_mandatory_not_optional_d003() {
    assert_eq!(dump("\\section {A}"), dump("\\section{A}"));
    // D-003: `\\ [1pt]` is a line break followed by the text "[1pt]"
    let d = dump(r"a\\ [1pt]");
    assert!(d.contains("Text \"[1pt]\""), "{d}");
    let d = dump(r"a\\[1pt]");
    assert!(!d.contains("Text \"[1pt]\""), "{d}");
}

#[test]
fn s3_4_bracket_inside_optional_needs_braces() {
    let p = parse(r"\item[{a]b}] x");
    assert!(p.diags.is_empty());
    let NodeKind::Command(c) = p.ast.kind(p.ast.root_children()[0]) else {
        panic!()
    };
    let Some(nodes) = c.args[0].nodes() else {
        panic!()
    };
    assert_eq!(nodes.len(), 1);
    let p = parse(r"\item[a b");
    assert_eq!(codes(&p.diags), vec!["E0108"]);
}

#[test]
fn s3_4_unclosed_optional_ends_at_the_first_bracket_d033() {
    // ICML's `\twocolumn[ .. % ]`: TeX ends the argument at the first `]` outside
    // braces, here the one of `[1]`; the `\newcommand` cut there is broken, as in LaTeX
    let p = parse("\\twocolumn[{a}\\newcommand{\\x}[1]{y}\n% ]\nrest");
    let w: Vec<_> = p.diags.iter().filter(|d| d.code.id == "E0108").collect();
    assert_eq!(w.len(), 1);
    assert!(!w[0].is_error(), "the recovery is a warning");
    assert_eq!(
        p.ast.command_name(p.ast.root_children()[0]),
        Some("twocolumn")
    );
    let NodeKind::Command(c) = p.ast.kind(p.ast.root_children()[0]) else {
        panic!()
    };
    let Some(nodes) = c.args[0].nodes() else {
        panic!()
    };
    // `{a}` and the `\newcommand` up to its `[1`; `rest` is outside
    assert!(nodes.len() >= 2 && nodes.len() < 5, "{nodes:?}");
    assert!(p.ast.root_children().len() > 1);
}

#[test]
fn s3_4_missing_argument() {
    let p = parse(r"\textbf}");
    assert_eq!(codes(&p.diags), vec!["E0107", "E0101"]);
}

// ---- math sub-AST (§3.1, §5.6) ------------------------------------------------------------

#[test]
fn s3_1_math_scripts_and_primes() {
    insta::assert_snapshot!(dump(
        r"$x_1^2 + f'(x) + f''^3 + {}^{14}C + \sum\limits_{i=1}^n a_i$"
    ));
    let p = parse("$x^1^2$");
    assert_eq!(codes(&p.diags), vec!["E0113"]);
}

#[test]
fn s3_1_math_left_right_middle() {
    insta::assert_snapshot!(dump(
        r"$\left( a \middle| b \right.$ $\left\{x\right\rangle$"
    ));
    let p = parse(r"$\left( x$");
    assert_eq!(codes(&p.diags), vec!["E0114"]);
    let p = parse(r"$x \right)$");
    assert_eq!(codes(&p.diags), vec!["E0114"]);
}

#[test]
fn s3_1_math_alignment_rows() {
    let src = "\\usepackage{amsmath}\\begin{align} a &= b \\label{x}\\\\ c &= d \\notag \\\\[2pt] e \\end{align}";
    let p = parse(src);
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    insta::assert_snapshot!(p.ast.dump_node(p.ast.root_children()[1], false));
}

#[test]
fn s3_1_text_in_math_and_math_in_text() {
    let d = dump(r"\usepackage{amsmath}$a \text{if $b$} c$");
    insta::assert_snapshot!(d);
}

#[test]
fn s2_2_mode_errors() {
    let p = parse("x^2 a_b & #");
    assert_eq!(codes(&p.diags), vec!["E0110", "E0110", "E0111", "E0112"]);
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s3_1_tabular_rows_and_cells() {
    insta::assert_snapshot!(dump(
        "\\begin{tabular}{l|r}\\hline a & b\\\\\\hline c & \\multicolumn{1}{c}{d}\\end{tabular}"
    ));
}

#[test]
fn s3_1_representative_document() {
    let src = r"\documentclass[11pt]{article}
\usepackage{amsmath,graphicx}
\title{T}\author{A}
\begin{document}
\maketitle
\section{Intro}\label{sec:i}
See~\ref{sec:i} and \cite[p.~2]{k}.\footnote{Note.}
\begin{figure}[ht]\centering\includegraphics[width=.5\linewidth]{f}\caption{C}\end{figure}
\begin{equation}E=mc^2\end{equation}
% a comment
\end{document}
";
    let p = parse(src);
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    insta::assert_snapshot!(p.ast.dump(true));
}

#[test]
fn s4_4_conditionals_parse_structurally() {
    insta::assert_snapshot!(dump(
        r"\newif\iffoo \iffoo a\else b\fi \iftrue c\fi \ifcase 2 x\or y\else z\fi"
    ));
    let p = parse(r"\fi");
    assert_eq!(codes(&p.diags), vec!["E0119"]);
    let p = parse(r"\iffalse x");
    assert_eq!(codes(&p.diags), vec!["E0120"]);
}

#[test]
fn s4_4_unknown_if_is_conditional() {
    // parsed as a conditional; reported by the expander when undecidable (§4.4)
    let p = parse(r"\ifpdfx a\else b\fi c");
    assert!(codes(&p.diags).is_empty());
    assert!(matches!(
        p.ast.kind(p.ast.root_children()[0]),
        NodeKind::Conditional(_)
    ));
}

#[test]
fn nesting_limit_does_not_overflow() {
    let deep = "{".repeat(5000) + &"}".repeat(5000);
    let p = parse(&deep);
    assert_eq!(codes(&p.diags), vec!["E0117"]);
    let deep = r"\begin{center}".repeat(400);
    let p = parse(&deep);
    assert!(codes(&p.diags).contains(&"E0117"));
    let deep = "$\\left(".repeat(300);
    let _ = parse(&deep);
}

#[test]
fn s3_2_amsmath_fraction_and_sideset_arities() {
    // \genfrac{ldelim}{rdelim}{thickness}{style}{num}{den}; \sideset{pre}{post}\op
    let p = parse(r"\usepackage{amsmath}$\genfrac{(}{)}{0pt}{1}{a}{b}\sideset{_a}{'}\sum_{n}$");
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    let NodeKind::Math(m) = p.ast.kind(p.ast.root_children()[1]) else {
        panic!()
    };
    let NodeKind::Command(g) = p.ast.kind(m.body[0]) else {
        panic!()
    };
    assert_eq!(p.ast.str(g.name), "genfrac");
    assert_eq!(g.args.len(), 6);
    // the scripts after \sideset{..}{..}\sum attach to the whole \sideset
    let NodeKind::Scripts(s) = p.ast.kind(m.body[1]) else {
        panic!("{}", p.ast.dump(false))
    };
    let NodeKind::Command(sd) = p.ast.kind(s.base.expect("base")) else {
        panic!()
    };
    assert_eq!(p.ast.str(sd.name), "sideset");
    assert_eq!(sd.args.len(), 3);
}

#[test]
fn s3_2_substack_argument_is_an_alignment() {
    // `@alignarg`: `\\` inside \substack separates rows
    let p = parse(r"\usepackage{amsmath}$\sum_{\substack{i<n\\j<m}}$");
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    let mut rows = None;
    p.ast.walk(p.ast.root_children()[1], |id| {
        if let NodeKind::Rows(r) = p.ast.kind(id) {
            rows = Some(r.len());
        }
    });
    assert_eq!(rows, Some(2));
}

// ---- §10 error containment ---------------------------------------------------------------

/// The names of the root-level environments of a parse.
fn root_envs(p: &common::Parsed) -> Vec<String> {
    p.ast
        .root_children()
        .iter()
        .filter_map(|&n| match p.ast.kind(n) {
            NodeKind::Environment(e) => Some(p.ast.str(e.name).to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn s10_begin_document_ends_open_preamble_constructs() {
    // an unclosed definition body, group and conditional end at \begin{document}
    for pre in [
        "\\newcommand{\\x}{oops",
        "{\\bfseries",
        "\\ifdefined\\x",
        "\\iffalse",
        "\\def\\y#1",
        "\\newcommand",
        "\\begin{verbatim}",
        "\\verb|",
    ] {
        let src = format!(
            "\\documentclass{{article}}\n{pre}\n\\begin{{document}}\nBody.\n\\end{{document}}\n"
        );
        let p = parse(&src);
        // (an unclosed verbatim environment ends before it)
        assert_eq!(
            root_envs(&p).last().map(String::as_str),
            Some("document"),
            "{pre}: {}",
            p.ast.dump(false)
        );
    }
    // a commented-out document inside a closed \iffalse is not a synchronisation point
    let p = parse(
        "\\iffalse\n\\begin{document}old\\end{document}\n\\fi\n\\begin{document}new\\end{document}",
    );
    assert_eq!(root_envs(&p), vec!["document"]);
    assert!(p.diags.is_empty(), "{:?}", codes(&p.diags));
}

#[test]
fn s10_package_region_with_unclosed_construct_is_dropped() {
    let src = "\\FolioPackage{bad}{}%\n\\newcommand\\good{x}\n\\newcommand\\worse{\n\\FolioEndPackage{bad}\n\\begin{document}\\good\\end{document}";
    let p = parse(src);
    assert_eq!(root_envs(&p), vec!["document"]);
    assert_eq!(codes(&p.diags), vec!["W0113", "W0001"]);
    assert!(p.diags[0].message.contains("package `bad` cannot be read"));
    // the package's definitions were undone: `\good` is unknown in the document
    assert!(p.diags[1].message.contains("\\good"));
    // a balanced package keeps its definitions and is not reported
    let p = parse("\\FolioPackage{ok}{}%\n\\newcommand\\good{x}\n\\FolioEndPackage{ok}\n\\good");
    assert!(p.diags.is_empty(), "{:?}", codes(&p.diags));
}

#[test]
fn s10_package_region_terminators_close_nothing_outside() {
    // a stray `}` / `\end` / `\fi` in a package does not close the group around it
    let src = "{\\FolioPackage{p}{}%\n} \\end{x} \\fi\n\\FolioEndPackage{p}\nafter}";
    let p = parse(src);
    let groups = p
        .ast
        .root_children()
        .iter()
        .filter(|&&n| matches!(p.ast.kind(n), NodeKind::Group(_)))
        .count();
    assert_eq!(groups, 1, "{}", p.ast.dump(false));
}

#[test]
fn s3_3_unknown_if_without_fi_is_a_command() {
    let p = parse("A \\iftoggle{x}{yes}{no} B \\iftoggle{y}{1}{2}.");
    assert_eq!(codes(&p.diags), vec!["W0001"]);
    assert!(!p.ast.dump(false).contains("If "), "{}", p.ast.dump(false));
    // an unknown \if.. that a \fi closes stays a conditional
    let p = parse("\\ifmine a\\else b\\fi");
    assert!(p.ast.dump(false).contains("If \\ifmine"));
}

#[test]
fn s3_1_stray_end_does_not_close_the_enclosing_environment() {
    let p =
        parse("\\begin{document}\\begin{figure}x\\end{tikzpicture}y\\end{figure}z\\end{document}");
    assert_eq!(codes(&p.diags), vec!["E0104"]);
    assert_eq!(root_envs(&p), vec!["document"]);
}

#[test]
fn s2_5_opaque_environments_nest() {
    let p = parse("\\usepackage{tikz}\\begin{tikzpicture}\\node{\\begin{tikzpicture}\\end{tikzpicture}};\\end{tikzpicture} after");
    assert!(p.diags.is_empty(), "{:?}", codes(&p.diags));
    assert!(p.ast.dump(false).contains("after"));
}

#[test]
fn s2_5_foreign_bodies_are_their_own_language() {
    // no mode errors or unknown-command warnings inside a picture; `\path` is TikZ's
    // there and url's outside; `\c` is a loop variable there, an accent outside
    let p = parse(
        "\\usepackage{url}\\usepackage{tikz}\\begin{tikzpicture}\\path (a_1) -- (b);\
         \\foreach \\c in {1,2} \\draw (\\c,0) -- (\\q,#1);\\end{tikzpicture}\\path{a/b} \\c{c}",
    );
    assert!(p.diags.is_empty(), "{:?}", codes(&p.diags));
    let d = p.ast.dump(false);
    assert!(d.contains("verbatim \"a/b\""), "url's \\path outside: {d}");
    let p = parse("\\usepackage{tikz}\\foo");
    assert_eq!(codes(&p.diags), vec!["W0001"]);
}

#[test]
fn s2_5_closing_brace_is_a_missing_verbatim_argument() {
    // `{\href }` keeps its `}`; at the end of a macro body it is not even an error
    let p = parse("\\usepackage{hyperref}{\\href } after");
    assert_eq!(codes(&p.diags), vec!["E0107", "E0107"]);
    let p = parse("\\usepackage{hyperref}\\providecommand\\Eprint[0]{\\href } after");
    assert!(p.diags.is_empty(), "{:?}", codes(&p.diags));
}

#[test]
fn s4_1_structural_builtins_cannot_be_redefined() {
    let p = parse("\\let\\begin\\relax \\def\\fi{} \\begin{center}x\\end{center}");
    assert!(
        p.ast.dump(false).contains("Env center"),
        "{}",
        p.ast.dump(false)
    );
}

#[test]
fn s4_1_let_at_the_end_of_a_body_takes_its_target_later() {
    // enumerate.sty: `\def\@enSpace{\afterassignment\@enSp@ce\let\@tempa= }`
    let p = parse("\\makeatletter\\def\\@enSpace{\\afterassignment\\x\\let\\@tempa= }\\def\\y{z}\\makeatother after");
    assert!(
        p.diags.iter().all(|d| d.code.id != "E0102"),
        "{:?}",
        codes(&p.diags)
    );
    assert!(p.ast.dump(false).contains("after"));
}
