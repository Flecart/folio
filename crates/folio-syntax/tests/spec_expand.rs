//! Spec tests for SPEC §4 (macros) and §9.3 (unsupported constructs).

#![allow(clippy::many_single_char_names)]

mod common;

use common::{codes, expand, expanded_source, render};
use folio_syntax::ast::{AssignOp, AssignValue, NodeKind, Unit};

/// Expanded source of the document after the preamble-like prefix, trimmed.
fn ex(src: &str) -> String {
    let (p, e, d) = expand(src);
    assert!(
        p.diags.iter().chain(&d).all(|d| !d.is_error()),
        "unexpected errors:\n{}{}",
        render(&p.sm, &p.diags),
        render(&p.sm, &d)
    );
    // drop the inert definition nodes for readability
    let ids: Vec<_> = e
        .ast
        .root_children()
        .iter()
        .copied()
        .filter(|&n| !matches!(e.ast.kind(n), NodeKind::Definition(_) | NodeKind::Let(_)))
        .collect();
    folio_syntax::print_nodes(&e.ast, &ids).trim().to_owned()
}

// ---- §4.1 definition forms --------------------------------------------------------------

#[test]
fn s4_1_newcommand_with_args_and_default() {
    assert_eq!(
        ex(r"\newcommand{\hi}[2][World]{Hello #1 and #2}\hi{x} \hi[y]{z}"),
        "Hello World and x Hello y and z"
    );
    assert_eq!(ex(r"\newcommand*\x{X}\x\x"), "XX");
}

#[test]
fn s4_1_newcommand_existing_is_an_error() {
    let (p, _, _) = expand(r"\newcommand\x{a}\newcommand\x{b}\x");
    assert_eq!(codes(&p.diags), vec!["E0201"]);
    insta::assert_snapshot!(render(&p.sm, &p.diags));
    assert!(expanded_source(r"\newcommand\x{a}\newcommand\x{b}\x").ends_with('a'));
    let (p, _, _) = expand(r"\newcommand\section{x}");
    assert_eq!(codes(&p.diags), vec!["E0201"]);
}

#[test]
fn s4_1_renewcommand_and_providecommand() {
    let (p, _, _) = expand(r"\renewcommand\nope{a}");
    assert_eq!(codes(&p.diags), vec!["E0202"]);
    assert_eq!(ex(r"\newcommand\x{a}\renewcommand\x{b}\x"), "b");
    assert_eq!(ex(r"\providecommand\x{a}\providecommand\x{b}\x"), "a");
    assert_eq!(
        ex(r"\DeclareRobustCommand\x{a}\DeclareRobustCommand\x{b}\x"),
        "b"
    );
}

#[test]
fn s4_1_renewcommand_of_builtin_takes_effect() {
    assert_eq!(ex(r"\renewcommand\today{1970}\today"), "1970");
}

#[test]
fn s4_1_xparse_commands() {
    let src =
        r"\NewDocumentCommand\f{s O{dflt} m}{\IfBooleanTF{#1}{star}{nostar}-#2-#3}\f{a} \f*[o]{b}";
    assert_eq!(ex(src), "nostar-dflt-a star-o-b");
    let src = r"\NewDocumentCommand\g{o m}{\IfValueTF{#1}{[#1]}{none} #2}\g{a} \g[x]{b}";
    assert_eq!(ex(src), "none a [x] b");
    let src = r"\NewDocumentCommand\h{m}{a}\RenewDocumentCommand\h{m}{b#1}\ProvideDocumentCommand\h{}{c}\h{!}";
    assert_eq!(ex(src), "b!");
}

#[test]
fn s4_1_xparse_invalid_signature() {
    let (p, _, _) = expand(r"\NewDocumentCommand\f{m q}{x}");
    assert_eq!(codes(&p.diags), vec!["E0118"]);
}

#[test]
fn s4_1_def_undelimited() {
    assert_eq!(ex(r"\def\x#1#2{(#2,#1)}\x ab \x{c}{d}"), "(b,a) (d,c)");
}

#[test]
fn s4_1_delimited_def_is_unsupported() {
    // a literal with no parameter, `#{`: still §9.3
    let (p, e, _) = expand(r"\def\x.{[]}\x.");
    assert_eq!(codes(&p.diags), vec!["W0106", "W0001"]);
    assert!(e.needs_fallback);
    let (p, _, _) = expand(r"\def\x#1#{[#1]}\x a{b}");
    assert!(codes(&p.diags).contains(&"W0106"));
    // a delimiter that comes from an argument at the use: §9.3 only when expanded
    let (p, e, _) = expand(r"\def\m#1/#2{}\def\d#1{\m#1}");
    assert!(p.diags.iter().all(|d| !d.is_error()) && !e.needs_fallback);
    // inside a `\bgroup` a defined name keeps its meaning (folio does not scope by it)
    let (p, _, _) = expand(r"\newcommand\r{R}\bgroup\def\r(#1){#1}\egroup\r");
    assert!(codes(&p.diags).contains(&"W0106"));
    // an end of line delimits only under `\obeylines` (a catcode trick)
    let (p, _, _) = expand("\\def\\x#1\n{[#1]}");
    assert!(codes(&p.diags).contains(&"W0106"));
}

#[test]
fn s4_1_delimited_def_reads_to_its_delimiter() {
    assert_eq!(ex(r"\def\x#1.{[#1]}\x a b. c"), "[a b] c");
    assert_eq!(
        ex(r"\def\x#1\stop{[#1]}\x a {b\stop} c\stop d"),
        r"[a {b\stop} c]d"
    );
    assert_eq!(ex(r"\def\x#1,#2;{(#2/#1)}\x a,b;"), "(b/a)");
    assert_eq!(ex(r"\def\x[#1]#2{(#1|#2)}\x[a]{b}"), "(a|b)");
    assert_eq!(ex(r"\def\x(#1){<#1>}\x(a)"), "<a>");
    // a comment and an escaped brace before the delimiter do not end the argument
    assert_eq!(
        ex("\\def\\x#1\\eal{[#1]}\\x a% \\eal\n\\{ \\eal"),
        "[a% \\eal\n\\{ ]"
    );
}

#[test]
fn s4_1_delimited_def_parses_its_argument_in_the_body_mode() {
    // `\bal..\eal` around an align: `&` and `\\` belong to the alignment (§4.2)
    let src = r"\def\bal#1\eal{\begin{align}#1\end{align}}\bal x&=1\\ y&=2 \eal";
    let (p, _, d) = expand(src);
    assert!(
        p.diags
            .iter()
            .chain(&d)
            .all(|d| !d.is_error() && d.code.id != "W0106"),
        "{}",
        render(&p.sm, &p.diags)
    );
    assert!(expanded_source(src).contains(r"\begin{align}"));
}

#[test]
fn s4_1_nested_def_parameters_are_not_delimiters() {
    // `##1` is the parameter of a `\def` inside a macro body (TeX's doubled `#`)
    let (p, _, _) = expand(r"\newcommand\x{\def\y##1{[##1]}\y{a}}\x");
    assert!(!codes(&p.diags).contains(&"W0106"));
    assert_eq!(ex(r"\newcommand\x{\def\y##1{[##1]}\y{a}}\x"), "[a]");
}

#[test]
fn s4_1_let_is_a_snapshot() {
    // \b keeps the old meaning of \a even after \a is redefined
    assert_eq!(
        ex(r"\newcommand\a{old}\let\b\a\renewcommand\a{new}\a\b"),
        "newold"
    );
    // alias of a built-in
    assert_eq!(ex(r"\let\bold\textbf\bold{x}"), r"\textbf{x}");
    assert_eq!(ex(r"\let\b=\relax\b"), r"\relax");
}

#[test]
fn s4_1_declare_math_operator() {
    assert_eq!(
        ex(
            r"\usepackage{amsmath}\DeclareMathOperator{\tr}{tr}\DeclareMathOperator*{\amax}{arg\,max}$\tr A \amax$"
        ),
        r"\usepackage{amsmath}$\operatorname{tr}A\operatorname*{arg\,max}$"
    );
}

#[test]
fn s4_1_newenvironment_with_args_in_end_d002() {
    let src = r"\newenvironment{boxed}[1][!]{[#1}{#1]}\begin{boxed}x\end{boxed} \begin{boxed}[?]y\end{boxed}";
    assert_eq!(ex(src), "{[!x!]} {[?y?]}");
}

#[test]
fn s4_1_newenvironment_wrapping_environments() {
    let src = r"\newenvironment{myquote}{\begin{quote}\itshape}{\end{quote}}\begin{myquote}hi\end{myquote}";
    assert_eq!(ex(src), r"{\begin{quote}\itshape hi\end{quote}}");
    let src = r"\newenvironment{mytab}{\begin{tabular}{ll}\hline}{\\\hline\end{tabular}}\begin{mytab}a&b\\c&d\end{mytab}";
    assert_eq!(
        ex(src),
        r"{\begin{tabular}{ll}\hline a&b\\c&d\\\hline\end{tabular}}"
    );
    let src = r"\newenvironment{eq}{\begin{equation}}{\end{equation}}\begin{eq}x^2\end{eq}";
    let (p, e, _) = expand(src);
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
    insta::assert_snapshot!(e.ast.dump(false));
    let src = r"\newenvironment{dm}{\[}{\]}\begin{dm}a_1\end{dm}";
    assert_eq!(ex(src), r"{\[a_{1}\]}");
}

#[test]
fn s4_1_xparse_environment_with_body_argument() {
    let src = r"\NewDocumentEnvironment{twice}{+b}{#1#1}{}\begin{twice}ab\end{twice}";
    assert_eq!(ex(src), "{abab}");
}

#[test]
fn s4_1_unbalanced_environment_definition() {
    let (p, _, _) = expand(r"\newenvironment{x}{\begin{center}}{}");
    assert_eq!(codes(&p.diags), vec!["E0205"]);
}

#[test]
fn s4_1_unbalanced_command_body_is_unsupported() {
    // a body that closes one environment and opens another is token-level behaviour
    let (p, e, _) = expand(r"\newcommand\xmid{\end{itemize}\begin{enumerate}}");
    assert_eq!(codes(&p.diags), vec!["W0111"]);
    assert!(e.needs_fallback);
}

#[test]
fn s4_1_command_bodies_open_and_close_environments() {
    // `\be .. \ee`: the region between is parsed in the environment's mode and moved
    // into it, its macros expanded in their math version
    let src = r"\newcommand\be{\begin{eqnarray}}\newcommand\ee{\end{eqnarray}}\newcommand\Se{S_{x}}\be a_1 &=& \Se \\ b^2 &=& c\ee after";
    let (p, e, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}{}",
        render(&p.sm, &p.diags),
        render(&p.sm, &d)
    );
    assert!(!e.needs_fallback);
    let dump = e.ast.dump(false);
    assert!(dump.contains("Env eqnarray math\n"), "{dump}");
    let tail = expanded_source(src);
    assert!(
        tail.ends_with(r"\begin{eqnarray}a_{1}&=&S_{x}\\b^{2}&=&c\end{eqnarray}after"),
        "{tail}"
    );
    // `\[`..`\]` and an equation with a label argument
    assert_eq!(ex(r"\def\bdm{\[}\def\edm{\]}\bdm x_1\edm y"), r"\[x_{1}\]y");
    let src = r"\newcommand\beq[1]{\begin{equation}\label{#1}}\newcommand\eeq{\end{equation}}\beq{e_1}x^2\eeq";
    let (p, _, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
}

#[test]
fn s4_1_newenviron_body() {
    let src = r"\usepackage{environ}\NewEnviron{twice}{[\BODY|\BODY]}\begin{twice}ab\end{twice}";
    assert_eq!(ex(src), r"\usepackage{environ}{[ab|ab]}");
}

#[test]
fn s4_1_urldef() {
    // url's `\urldef{\cmd}\url{..}` (ACM-Reference-Format's `.bbl`)
    let src = "\\usepackage{url}\\urldef\\tempurl%\n\\url{https://x.org/a_b%20c}\nsee \\tempurl.";
    let (p, _, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
    assert!(
        expanded_source(src).ends_with(r"see \url{https://x.org/a_b%20c}."),
        "{}",
        expanded_source(src)
    );
}

#[test]
fn s4_1_renewcommand_of_counter_representations_d043() {
    let (p, _, _) =
        expand(r"\makeatletter\renewcommand\thetheorem{A}\renewcommand\@makefntext[1]{#1}");
    assert!(p.diags.is_empty(), "{}", render(&p.sm, &p.diags));
}

// ---- §4.2 expansion ---------------------------------------------------------------------

#[test]
fn s4_2_body_parsed_at_definition_with_math_variant() {
    // the same macro used in text and in math
    let src = r"\newcommand\inv{^{-1}}\newcommand\R{\mathbb{R}}\usepackage{amssymb}$A\inv \R$";
    assert_eq!(ex(src), r"\usepackage{amssymb}$A^{-1}\mathbb{R}$");
    let (_, e, _) = expand(src);
    let d = e.ast.dump(false);
    assert!(d.contains("Scripts\n") && d.contains("Char 'A' ord"), "{d}");
}

#[test]
fn s4_2_argument_mode_follows_parameter_use() {
    // #1 is only used inside math, so the argument is parsed as math (no E0110)
    let src = r"\newcommand\m[1]{$#1$}\m{x^2}";
    let (p, e, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
    assert!(e.ast.dump(false).contains("Scripts"));
}

#[test]
fn s4_2_label_arguments_are_lenient() {
    // #1 only reaches label arguments: `_` in it is no mode error
    let src =
        r"\def\sec#1{Section~\ref{#1}}\newcommand\figref[1]{Figure~\ref{#1}}\sec{a_b} \figref{c_d}";
    let (p, _, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
    // a parameter also used in text stays an ordinary argument
    let (p, _, _) = expand(r"\newcommand\both[1]{\ref{#1} #1}\both{a_b}");
    assert_eq!(codes(&p.diags), vec!["E0110"]);
}

#[test]
fn s4_2_command_aliases_take_the_signature() {
    // `\renewcommand\cite{\citep}`-style aliases read their arguments as the command does
    let src = r"\newcommand\mycite{\cite}\def\m{\mathbf}\mycite{a_b} $\m D_O$";
    let (p, _, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
    assert!(
        expanded_source(src).ends_with(r"\cite{a_b} $\mathbf{D}_{O}$"),
        "{}",
        expanded_source(src)
    );
}

#[test]
fn s4_2_nested_definitions_and_double_hash() {
    let src = r"\newcommand\mk[1]{\newcommand\inner[1]{#1:##1}}\mk{a}\inner{b}";
    assert_eq!(ex(src), "a:b");
}

#[test]
fn s4_2_arguments_are_expanded_after_substitution() {
    let src = r"\newcommand\twice[1]{#1#1}\newcommand\x{X}\twice{\x}";
    assert_eq!(ex(src), "XX");
}

#[test]
fn s4_2_recursion_limit() {
    let (_, e, d) = expand(r"\newcommand\recA{\recB}\newcommand\recB{\recA}\recA");
    assert_eq!(codes(&d), vec!["E0203"]);
    assert!(
        d[0].notes[0].contains("call chain: \\recA → \\recB → \\recA"),
        "{:?}",
        d[0].notes
    );
    assert!(!e.needs_fallback);
    // growing recursion through groups stops without overflowing the stack
    let (_, _, d) = expand(r"\def\a{{\a}}\a");
    assert!(
        codes(&d).contains(&"E0117") || codes(&d).contains(&"E0203"),
        "{:?}",
        codes(&d)
    );
    let (_, _, d) = expand(r"\newenvironment{r}{\begin{r}x\end{r}}{}\begin{r}\end{r}");
    assert!(!d.is_empty());
}

#[test]
fn s4_2_expansion_budget() {
    let src = r"\def\a{xxxxxxxxxx}\def\b{\a\a\a\a\a\a\a\a\a\a}\def\c{\b\b\b\b\b\b\b\b\b\b}\def\d{\c\c\c\c\c\c\c\c\c\c}\def\e{\d\d\d\d\d\d\d\d\d\d}\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e\e";
    let p = common::parse(src);
    let mut sink = folio_diag::DiagSink::new();
    let opts = folio_syntax::ExpandOptions {
        node_budget: 10_000,
        ..Default::default()
    };
    let _ = folio_syntax::expand_with(&p.ast, opts, &mut sink);
    assert_eq!(codes(sink.diagnostics()), vec!["E0204"]);
}

// SPEC §5.8: an expansion that stops at its first limit error says how much of the text
// decided it: the end of the top-level node after the first one it did not take
#[test]
fn s5_8_stopped_expansion_reports_the_text_read() {
    let src = r"\newcommand\recA{\recA}\recA x\relax y\relax z";
    let p = common::parse(src);
    let mut sink = folio_diag::DiagSink::new();
    let opts = folio_syntax::ExpandOptions {
        stop_at_limit: true,
        ..Default::default()
    };
    let e = folio_syntax::expand_with(&p.ast, opts, &mut sink);
    assert_eq!(codes(sink.diagnostics()), vec!["E0203"]);
    let at = e.stopped_at.expect("stopped") as usize;
    assert!(at > src.find("\\recA x").unwrap_or(0), "{at}");
    assert!(at < src.len(), "{at}");
    // without the option nothing stops
    let mut sink = folio_diag::DiagSink::new();
    let e = folio_syntax::expand_with(&p.ast, folio_syntax::ExpandOptions::default(), &mut sink);
    assert_eq!(e.stopped_at, None);
}

#[test]
fn s4_2_greedy_args_remapped_for_later_definition() {
    // \b is unknown when \a's body is parsed (greedy), but defined before \a is used
    let src = r"\newcommand\aaa{\bbb{x}{y}}\newcommand\bbb[1]{<#1>}\aaa";
    assert_eq!(ex(src), "<x>{y}");
}

#[test]
fn s4_2_unknown_commands_in_bodies_warn_at_use() {
    let (p, e, d) = expand(r"\newcommand\a{\nosuch{x}}\a\a");
    assert!(p.diags.is_empty());
    assert_eq!(codes(&d), vec!["W0001"]);
    assert_eq!(e.unknown_commands.len(), 1);
}

// ---- §4.3 scope -------------------------------------------------------------------------

#[test]
fn s4_3_group_and_environment_scope() {
    assert_eq!(
        ex(r"\newcommand\x{out}{\renewcommand\x{in}\x}\x"),
        r"{\renewcommand{\x}{in}in}out"
    );
    assert_eq!(
        ex(r"\newcommand\x{out}\begin{center}\renewcommand\x{in}\x\end{center}\x"),
        r"\begin{center}\renewcommand{\x}{in}in\end{center}out"
    );
    // a definition local to a group is unknown afterwards
    let (p, _, _) = expand(r"{\newcommand\y{a}}\y");
    assert_eq!(codes(&p.diags), vec!["W0001"]);
}

#[test]
fn s4_3_global_definitions() {
    assert_eq!(ex(r"{\gdef\x{g}}\x"), r"{\gdef\x{g}}g");
    assert_eq!(ex(r"{\global\def\x{g}}\x"), r"{\global\def\x{g}}g");
    assert_eq!(
        ex(r"\def\x{a}{{\global\let\x\relax}}\x"),
        r"{{\global\let\x\relax}}\relax"
    );
}

#[test]
fn s4_3_later_definition_is_not_visible_earlier() {
    let (p, e, _) = expand(r"\x \def\x{a}\x");
    assert_eq!(codes(&p.diags), vec!["W0001", "W0006"]);
    let out = folio_syntax::print(&e.ast, false);
    assert!(out.starts_with(r"\x\def"), "{out}");
}

// ---- §4.4 conditionals ------------------------------------------------------------------

#[test]
fn s4_4_newif_booleans() {
    assert_eq!(
        ex(r"\newif\ifdraft \ifdraft A\else B\fi \drafttrue \ifdraft C\else D\fi"),
        "BC"
    );
    // local to groups
    assert_eq!(ex(r"\newif\ifq {\qtrue}\ifq y\else n\fi"), r"{}n");
}

#[test]
fn s4_4_class_layout_switches() {
    let doc = |cls: &str| {
        let src = format!(
            "\\documentclass{cls}\\makeatletter\
             \\if@twocolumn 2\\else 1\\fi\\if@twoside T\\else O\\fi\
             \\if@openright R\\else A\\fi\\if@mainmatter M\\fi"
        );
        let out = ex(&src);
        let tail = out.rsplit('}').next().unwrap_or_default();
        tail.trim().trim_start_matches("\\makeatletter").to_owned()
    };
    assert_eq!(doc("{article}"), "1OAM");
    assert_eq!(doc("[twocolumn,twoside]{article}"), "2TAM");
    assert_eq!(doc("{book}"), "1TRM");
    assert_eq!(doc("[oneside,openany]{book}"), "1OAM");
    // a later `\@twocolumntrue` switches it as any `\newif` boolean
    assert_eq!(
        ex("\\documentclass{article}\\makeatletter\\@twocolumntrue\\if@twocolumn y\\fi")
            .rsplit('}')
            .next()
            .map(|t| t.trim().trim_start_matches("\\makeatletter").trim()),
        Some("y")
    );
}

#[test]
fn s4_4_engine_tests() {
    // folio answers ifpdf/iftex's tests as pdfTeX producing PDF
    assert_eq!(
        ex(r"\usepackage{ifpdf,ifxetex}\ifpdf P\else D\fi\ifxetex X\else N\fi"),
        r"\usepackage{ifpdf,ifxetex}PN"
    );
    assert_eq!(
        ex(r"\usepackage{iftex}\ifPDFTeX P\fi\ifLuaTeX L\fi\ifxetex X\fi"),
        r"\usepackage{iftex}P"
    );
}

#[test]
fn s4_4_iftrue_iffalse() {
    assert_eq!(ex(r"\iffalse hidden\fi\iftrue shown\fi"), "shown");
}

#[test]
fn s4_4_ifthenelse() {
    let pre = r"\usepackage{ifthen}\newboolean{b}\setboolean{b}{true}";
    assert_eq!(
        ex(&format!(r"{pre}\ifthenelse{{\boolean{{b}}}}{{T}}{{F}}")),
        r"\usepackage{ifthen}T"
    );
    assert_eq!(
        ex(&format!(r"{pre}\ifthenelse{{\equal{{a}}{{b}}}}{{T}}{{F}}")),
        r"\usepackage{ifthen}F"
    );
    assert_eq!(
        ex(&format!(
            r"{pre}\ifthenelse{{\isodd{{3}} \and \not\equal{{a}}{{b}}}}{{T}}{{F}}"
        )),
        r"\usepackage{ifthen}T"
    );
    assert_eq!(
        ex(&format!(
            r"{pre}\ifthenelse{{1 < 2 \or \boolean{{b}}}}{{T}}{{F}}"
        )),
        r"\usepackage{ifthen}T"
    );
    // counters are evaluated later (P3): the conditional stays
    assert_eq!(
        ex(&format!(
            r"{pre}\ifthenelse{{\value{{page}} > 1}}{{T}}{{F}}"
        )),
        r"\usepackage{ifthen}\ifthenelse{\value{page} > 1}{T}{F}"
    );
}

#[test]
fn s4_4_equal_of_material_and_plain_text() {
    // a formula never equals plain text: algpseudocode's `\ifthenelse{\equal{#2}{}}`
    let src = r"\usepackage{ifthen}\newcommand\call[2]{#1\ifthenelse{\equal{#2}{}}{}{(#2)}}\call{f}{$x$} \call{g}{}";
    assert_eq!(ex(src), r"\usepackage{ifthen}f($x$) g");
}

#[test]
fn s4_4_environment_hooks() {
    let src = r"\usepackage{etoolbox}\AtBeginEnvironment{quote}{\small}\AtEndEnvironment{quote}{!}\begin{quote}a\end{quote}";
    assert_eq!(
        ex(src),
        r"\usepackage{etoolbox}\begin{quote}\small a!\end{quote}"
    );
}

#[test]
fn s4_4_primitive_conditionals_are_unsupported() {
    let (p, e, _) = expand(r"\ifcat a b x\fi \ifnum 1<2 y\fi");
    assert_eq!(codes(&p.diags).iter().filter(|c| **c == "W0107").count(), 2);
    assert!(e.needs_fallback);
    // an `\if..` nobody declares is reported when it is expanded
    let (_, e, d) = expand(r"\ifmystery a\fi");
    assert!(codes(&d).contains(&"W0107") && e.needs_fallback);
}

#[test]
fn s4_4_mode_conditionals_follow_the_expansion_mode_d090() {
    let src = r"\newcommand\vv{\ifmmode M\else T\fi}\vv $\vv$ \ifhmode H\fi\ifvmode V\fi";
    let (p, e, d) = expand(src);
    assert!(!e.needs_fallback, "{:?}", codes(&p.diags));
    assert!(!codes(&d).contains(&"W0107"));
    let out = expanded_source(src);
    assert!(out.ends_with("T$M$ H"), "{out}");
}

#[test]
fn s4_4_ifx_with_an_empty_argument() {
    // `\ifx\relax#1\relax`: an empty #1 compares `\relax` with the next token (TeX)
    let src = r"\newcommand\e[1]{\ifx\relax#1\relax E\else N\fi}\e{}\e{x}";
    assert_eq!(ex(src), "EN");
    assert_eq!(
        ex(r"\newcommand\f[1]{\ifx#1\empty E\else N\fi}\f\empty\f{ab}"),
        "EN"
    );
}

#[test]
fn s4_4_ifdefined_and_ifcsname() {
    assert_eq!(ex(r"\ifdefined\nope A\else B\fi"), "B");
    assert_eq!(ex(r"\ifdefined\section A\else B\fi"), "A");
    assert_eq!(ex(r"\newcommand\x{}\ifdefined\x A\else B\fi"), "A");
    assert_eq!(
        ex(r"\ifcsname x\endcsname A\else B\fi\def\x{}\ifcsname x\endcsname C\fi"),
        "BC"
    );
    assert_eq!(ex(r"\newif\ifq\ifdefined\qtrue Y\fi"), "Y");
    let (_, e, _) = expand(r"\ifdefined\icmltitle a\else b\fi");
    assert!(!e.needs_fallback);
}

#[test]
fn s4_4_ifundefined_and_counters() {
    assert_eq!(
        ex(r"\makeatletter\@ifundefined{c@chapter}{U}{D}"),
        r"\makeatletter U"
    );
    assert_eq!(
        ex(r"\makeatletter\newcounter{chapter}\@ifundefined{c@chapter}{U}{D}"),
        r"\makeatletter\newcounter{chapter}D"
    );
    assert_eq!(
        ex(r"\makeatletter\let\x\relax\@ifundefined{x}{U}{D}"),
        r"\makeatletter U"
    );
}

#[test]
fn s4_4_ifx_on_meanings() {
    assert_eq!(ex(r"\ifx\aaa\bbb T\else F\fi"), "T");
    assert_eq!(ex(r"\def\a{x}\def\b{x}\ifx\a\b T\else F\fi"), "T");
    assert_eq!(ex(r"\def\a{x}\def\b{y}\ifx\a\b T\else F\fi"), "F");
    assert_eq!(
        ex(r"\makeatletter\def\a{}\ifx\a\@empty T\else F\fi"),
        r"\makeatletter T"
    );
    assert_eq!(ex(r"\let\a\relax\ifx\a\relax T\else F\fi"), "T");
    assert_eq!(
        ex(r"\newcommand\tst[1]{\ifx#1\relax R\else N\fi}\tst\relax\tst x"),
        "RN"
    );
}

#[test]
fn s4_4_ifpackageloaded_ifnextchar_ifstar() {
    assert_eq!(
        ex(
            r"\usepackage{amsmath}\makeatletter\@ifpackageloaded{amsmath}{Y}{N}\@ifpackageloaded{tikz}{Y}{N}"
        ),
        r"\usepackage{amsmath}\makeatletter YN"
    );
    assert_eq!(
        ex(r"\makeatletter\def\f{\@ifnextchar[{O}{M}}\f[x] \f y"),
        r"\makeatletter O[x] My"
    );
    assert_eq!(
        ex(r"\makeatletter\def\f{\@ifstar{S}{N}}\f*x \f y"),
        r"\makeatletter Sx Ny"
    );
}

#[test]
fn s4_4_iffileexists_uses_the_oracle() {
    let p = common::parse(r"\IfFileExists{here.sty}{Y}{N}\IfFileExists{gone.sty}{Y}{N}");
    let mut sink = folio_diag::DiagSink::new();
    let opts = folio_syntax::ExpandOptions {
        file_exists: folio_syntax::FileOracle(Some(std::sync::Arc::new(|f: &str| f == "here.sty"))),
        ..Default::default()
    };
    let e = folio_syntax::expand_with(&p.ast, opts, &mut sink);
    assert_eq!(folio_syntax::print(&e.ast, false).trim(), "YN");
}

#[test]
fn s4_4_namedef_nameuse_and_addto() {
    assert_eq!(
        ex(r"\makeatletter\@namedef{foo}{F}\@nameuse{foo}\foo"),
        r"\makeatletter FF"
    );
    assert_eq!(
        ex(r"\makeatletter\def\h{A}\g@addto@macro\h{B}\h"),
        r"\makeatletter AB"
    );
}

// ---- §4.5 lengths and counters (parsed, not evaluated) ------------------------------------

#[test]
fn s4_5_assignments() {
    let src = r"\newlength{\gap}\setlength{\gap}{1.5pt plus 1fil minus 2pt}\addtolength\gap{0.5\textwidth}\newcounter{c}[section]\setcounter{c}{3}\stepcounter{c}\settowidth{\gap}{abc}";
    let (p, e, d) = expand(src);
    assert!(
        p.diags.is_empty() && d.is_empty(),
        "{}",
        render(&p.sm, &p.diags)
    );
    let a: Vec<_> = e
        .ast
        .root_children()
        .iter()
        .filter_map(|&n| match e.ast.kind(n) {
            NodeKind::Assignment(a) => Some(a.clone()),
            _ => None,
        })
        .collect();
    let ops: Vec<AssignOp> = a.iter().map(|a| a.op).collect();
    assert_eq!(
        ops,
        vec![
            AssignOp::NewLength,
            AssignOp::SetLength,
            AssignOp::AddToLength,
            AssignOp::NewCounter,
            AssignOp::SetCounter,
            AssignOp::StepCounter,
            AssignOp::SetToWidth
        ]
    );
    let Some(AssignValue::Glue(g)) = a[1].parsed else {
        panic!("glue")
    };
    assert_eq!(g.natural.factor, 98304);
    assert_eq!(g.stretch.map(|s| s.unit), Some(Unit::Fil(1)));
    let Some(AssignValue::Glue(g)) = a[2].parsed else {
        panic!("glue")
    };
    assert!(matches!(g.natural.unit, Unit::Register(_)) && g.natural.factor == 32768);
    assert_eq!(a[4].parsed, Some(AssignValue::Int(3)));
    insta::assert_snapshot!(e.ast.dump(false));
}

// ---- §9.3 unsupported ------------------------------------------------------------------

#[test]
fn s9_3_unsupported_constructs_have_specific_codes() {
    let cases = [
        (r"\catcode`\@=11", "W0101"),
        (r"\expandafter\x\y", "W0102"),
        (r"\csname foo\endcsname", "W0103"),
        (r"\edef\x{y}", "W0104"),
        (r"\noexpand\x", "W0105"),
        (r"\def\x;{}", "W0106"),
        (r"\ifcat a b\fi", "W0107"),
        (r"\output={}", "W0108"),
        (r"\vsplit", "W0109"),
        (r"\loop x\repeat", "W0110"),
        (r"\ExplSyntaxOn \ExplSyntaxOff", "W0101"),
        (r"\futurelet\a\b", "W0112"),
    ];
    for (src, code) in cases {
        let (p, e, _) = expand(src);
        assert!(
            codes(&p.diags).contains(&code),
            "{src}: {:?}",
            codes(&p.diags)
        );
        assert!(e.needs_fallback, "{src}");
    }
    let (p, _, _) = expand(r"\expandafter\x");
    insta::assert_snapshot!(render(&p.sm, &p.diags));
}

#[test]
fn s9_3_constructs_in_macro_bodies_count_when_expanded() {
    // an unused definition never needs the fallback
    let (p, e, d) =
        expand(r"\newcommand\x{\expandafter\y\csname z\endcsname}\def\w{\ifnum1>0 a\fi}");
    let all: Vec<_> = codes(&p.diags).into_iter().chain(codes(&d)).collect();
    assert!(all.iter().all(|c| !c.starts_with("W01")), "{all:?}");
    assert!(!e.needs_fallback);
    // used: reported by the expander, once per construct however often it is used
    let (_, e, d) = expand(r"\newcommand\x{\expandafter\y\z}\x\x");
    assert_eq!(codes(&d).iter().filter(|c| **c == "W0102").count(), 1);
    assert!(e.needs_fallback);
}

#[test]
fn s9_3_plain_documents_do_not_need_fallback() {
    let (_, e, _) = expand(r"\documentclass{article}\begin{document}Hi\end{document}");
    assert!(!e.needs_fallback);
}

// ---- §5.8 class-author subset ---------------------------------------------------------

/// A package region as the loader splices it (§5.8).
fn pkg(name: &str, opts: &str, body: &str) -> String {
    format!("\\FolioPackage{{{name}}}{{{opts}}}%\n{body}\n\\FolioEndPackage{{{name}}}")
}

#[test]
fn s5_8_package_macros_have_a_small_budget() {
    // a package macro that explodes in the document stops at the package budget (§5.8),
    // far below the document's 4 million nodes
    let p = pkg(
        "sty",
        "",
        r"\def\pa{xxxxxxxxxx}\def\pb{\pa\pa\pa\pa\pa\pa\pa\pa\pa\pa}\def\pc{\pb\pb\pb\pb\pb\pb\pb\pb\pb\pb}\def\pd{\pc\pc\pc\pc\pc\pc\pc\pc\pc\pc}\def\pe{\pd\pd\pd\pd\pd\pd\pd\pd\pd\pd}\def\pf{\pe\pe\pe\pe\pe\pe\pe\pe\pe\pe}",
    );
    let t = std::time::Instant::now();
    let (_, e, d) = expand(&format!("{p}\\pf"));
    assert!(codes(&d).contains(&"E0204"), "{:?}", codes(&d));
    assert!(e.ast.len() < 400_000, "{}", e.ast.len());
    assert!(t.elapsed().as_secs_f64() < 5.0);
    // the same macros written in the document have the document's budget
    let doc = r"\def\pa{xxxxxxxxxx}\def\pb{\pa\pa\pa\pa\pa\pa\pa\pa\pa\pa}\def\pc{\pb\pb\pb\pb\pb\pb\pb\pb\pb\pb}\def\pd{\pc\pc\pc\pc\pc\pc\pc\pc\pc\pc}\pd";
    let (_, _, d) = expand(doc);
    assert!(!codes(&d).contains(&"E0204"));
}

#[test]
fn s5_8_package_macro_recursion_is_caught_early() {
    let p = pkg("sty", "", r"\def\loopy{a\loopy}");
    let (_, _, d) = expand(&format!("{p}\\loopy"));
    assert!(codes(&d).contains(&"E0203"), "{:?}", codes(&d));
}

#[test]
fn s5_8_package_definitions_with_conditionals_copy_their_tests() {
    // regression (makecell): a definition copied into the output kept the source
    // tree's ids for a conditional's test, which aliased output nodes into a cycle and
    // overflowed the stack when the body was printed (SPEC §5.8: never abort)
    let mut body = String::new();
    for i in 0..60 {
        use std::fmt::Write as _;
        let _ = writeln!(
            body,
            "\\def\\mc@{i}#1{{\\ifx#1\\relax a{i}\\else\\ifx#1\\empty b\\fi\\fi}}"
        );
    }
    let p = pkg("mc", "", &body);
    let out = expanded_source(&format!("{p}x"));
    // every definition's tests print as written: `\ifx#1\relax`, `\ifx#1\empty`
    assert_eq!(out.matches(r"\relax").count(), 60, "{out}");
    assert_eq!(out.matches(r"\empty").count(), 60, "{out}");
    assert!(out.contains("a59"));
}

#[test]
fn s5_8_options_are_processed() {
    let p = pkg(
        "sty",
        "final,extra",
        r"\newif\if@final\@finalfalse\DeclareOption{final}{\@finaltrue}\DeclareOption*{\def\other{\CurrentOption}}\ProcessOptions\relax\if@final F\else S\fi",
    );
    let out = ex(&format!("{p}\\other"));
    assert!(out.contains('F') && out.ends_with("extra"), "{out}");
}

#[test]
fn s5_8_keyval_options_are_switches() {
    // kvoptions: boolean options are `\if<prefix><key>`, set by `\ProcessKeyvalOptions`
    let p = pkg(
        "eccv",
        "review,ID=42",
        r"\RequirePackage{kvoptions}\SetupKeyvalOptions{family=eccv,prefix=eccv@}\DeclareBoolOption{review}\DeclareComplementaryOption{final}{review}\DeclareBoolOption[true]{mobile}\DeclareStringOption[none]{ID}\ProcessKeyvalOptions*\ifeccv@review R\fi\ifeccv@mobile M\fi",
    );
    let out = ex(&p);
    assert!(out.contains('R') && out.contains('M'), "{out}");
    let p = pkg(
        "eccv",
        "final",
        r"\RequirePackage{kvoptions}\SetupKeyvalOptions{family=eccv,prefix=eccv@}\DeclareBoolOption{review}\DeclareComplementaryOption{final}{review}\ProcessKeyvalOptions*\ifeccv@review R\else F\fi",
    );
    let (_, e, d) = expand(&p);
    assert!(
        !e.needs_fallback && !codes(&d).contains(&"W0107"),
        "{:?}",
        codes(&d)
    );
    assert!(ex(&p).contains('F'));
    // xkeyval: `\define@boolkey{fam}[mp]{key}[default]{code}`
    let p = pkg(
        "ccicons",
        "copyright",
        r"\RequirePackage{xkeyval}\define@boolkey{ccicons.sty}[ccicons@]{copyright}[true]{}\ProcessOptionsX\ifccicons@copyright C\fi",
    );
    assert!(ex(&p).contains('C'));
}

#[test]
fn s4_4_expandafter_idioms_are_structural() {
    // a negated `\ifcsname`
    let src = r"\expandafter\ifx\csname foo\endcsname\relax U\else D\fi\def\foo{}\expandafter\ifx\csname foo\endcsname\relax U\else D\fi";
    let (_, e, d) = expand(src);
    assert!(!e.needs_fallback, "{:?}", codes(&d));
    assert_eq!(ex(src), "UD");
    // a definition by a literal `\csname` name
    let src = r"\makeatletter\expandafter\def\csname my@x1\endcsname{X}\expandafter\let\csname my@y\endcsname=\section\@nameuse{my@x1}";
    let (_, e, d) = expand(src);
    assert!(!e.needs_fallback, "{:?}", codes(&d));
    assert_eq!(ex(src), r"\makeatletter X");
    // appending to a macro
    let src = r"\def\u{a}\expandafter\def\expandafter\u\expandafter{\u b}\u";
    let (_, e, _) = expand(src);
    assert!(!e.needs_fallback);
    assert_eq!(ex(src), "ab");
}

#[test]
fn s9_3_undecidable_conditionals_of_package_code_are_skipped() {
    let p = pkg("sty", "", r"\def\pm#1{\ifcsname#1\endcsname Y\else N\fi}");
    let (_, e, d) = expand(&format!("{p}\\pm{{\\relax x}}"));
    assert!(
        !codes(&d).contains(&"W0107") && !e.needs_fallback,
        "{:?}",
        codes(&d)
    );
}

#[test]
fn s4_4_detokenize_is_text() {
    let src = r"\newcommand\m{\detokenize{a_b c}}\m";
    let (p, e, d) = expand(src);
    assert!(!e.needs_fallback, "{:?} {:?}", codes(&p.diags), codes(&d));
    assert!(p.diags.iter().chain(&d).all(|d| !d.is_error()));
    assert_eq!(ex(src), "a_b c");
}

#[test]
fn s4_4_kernel_switches_have_their_initial_values() {
    let src = r"\makeatletter\if@tempswa T\else F\fi\if@filesw W\fi\if@twoside 2\else 1\fi";
    let (_, e, d) = expand(src);
    assert!(!e.needs_fallback && !codes(&d).contains(&"W0107"));
    assert_eq!(ex(src), r"\makeatletter FW1");
}

#[test]
fn s5_8_execute_options_and_pass_options() {
    let p = pkg(
        "sty",
        "",
        r"\DeclareOption{a}{A}\DeclareOption{b}{B}\ExecuteOptions{b}\ProcessOptions",
    );
    assert!(ex(&p).contains('B'));
    let out = ex(r"\PassOptionsToPackage{numbers}{natbib}\usepackage{natbib}");
    assert!(out.contains(r"\usepackage[numbers]{natbib}"), "{out}");
}

#[test]
fn s5_8_package_constructs_are_skipped_without_fallback() {
    let p = pkg("sty", "", r"\def\x#1.{y}\catcode`\@=11 \newcommand\ok{ok}");
    let (pr, e, _) = expand(&format!("{p}\\ok"));
    assert!(!e.needs_fallback);
    assert!(codes(&pr.diags).contains(&"W0113"));
    assert!(!codes(&pr.diags).contains(&"W0106"));
    // `@` is a letter inside the region only
    let (pr, _, _) = expand(&format!("{}\\a@b", pkg("s", "", r"\def\a@b{z}")));
    assert!(codes(&pr.diags).contains(&"W0001"));
}

#[test]
fn s5_8_ifpackageloaded_sees_executed_packages() {
    let p = pkg("mysty", "", "");
    let out = ex(&format!(
        r"{p}\makeatletter\@ifpackageloaded{{mysty}}{{Y}}{{N}}"
    ));
    assert!(out.ends_with(r"\makeatletter Y"), "{out}");
}

#[test]
fn s5_8_at_begin_document_runs_at_begin() {
    let out = ex(r"\AtBeginDocument{B}\begin{document}x\end{document}");
    assert!(out.contains(r"\begin{document}Bx"), "{out}");
}

#[test]
fn s5_8_startsection_and_size_definitions_stay_native() {
    let src = r"\makeatletter\renewcommand\section{\@startsection{section}{1}{\z@}{-2ex}{1ex}{\large\bf}}\renewcommand\small{\@setfontsize\small\@ixpt\@xpt}\section{T}\small";
    let out = ex(src);
    assert!(
        out.contains(r"\section{T}") && out.ends_with(r"\small"),
        "{out}"
    );
}

#[test]
fn s4_5_register_syntax_and_vskip() {
    let (_, e, _) =
        expand(r"\makeatletter\topsep 4\p@ \@plus 1\p@ \textheight 9.0 true in\vskip 0.1in X");
    let a: Vec<String> = e
        .ast
        .root_children()
        .iter()
        .filter_map(|&n| match e.ast.kind(n) {
            NodeKind::Assignment(a) => Some(format!(
                "{}={}",
                e.ast.str(a.target),
                folio_syntax::print_nodes(&e.ast, &a.value)
            )),
            _ => None,
        })
        .collect();
    assert_eq!(a, vec!["topsep=4pt plus 1pt", "textheight=9.0in"]);
    let out = folio_syntax::print(&e.ast, false);
    assert!(
        // `\vskip` ends the paragraph and keeps its name (no `\vskip\z@skip` after it)
        out.contains(r"\par\vskip{0.1in}") && out.trim_end().ends_with('X'),
        "{out}"
    );
}

#[test]
fn s3_1_row_end_from_argument_splits_rows() {
    let (_, e, _) = expand(r"\newcommand\au{A\\B}\begin{tabular}{c}\au\end{tabular}");
    let rows = e
        .ast
        .root_children()
        .iter()
        .filter_map(|&n| match e.ast.kind(n) {
            NodeKind::Environment(env) => env.body.first().copied(),
            _ => None,
        })
        .find_map(|b| match e.ast.kind(b) {
            NodeKind::Rows(r) => Some(r.len()),
            _ => None,
        });
    assert_eq!(rows, Some(2));
}

// ---- §4.4 etoolbox --------------------------------------------------------------------

#[test]
fn s4_4_etoolbox_tests_are_macros() {
    let src = "\\usepackage{etoolbox}\\newtoggle{d}\\toggletrue{d}\\newbool{flag}\\newcommand\\foo{x}\
               \\iftoggle{d}{A}{a}\\ifbool{flag}{b}{B}\\ifdef{\\foo}{C}{c}\\ifundef{\\nope}{D}{d}\
               \\ifstrequal{p}{p}{E}{e}\\ifnumcomp{2}{<}{3}{F}{f}\\notbool{flag}{G}{g}\\ifflag H\\else h\\fi\
               \\ifbool{flag}{\\newcommand\\z{1}}{\\newcommand\\z{I}}\\z";
    let (_, _, d) = common::expand(src);
    assert!(d.iter().all(|d| !d.is_error()), "{d:?}");
    let out = common::expanded_source(src);
    assert!(out.contains("ABCDEFGh") && out.ends_with("{I}I"), "{out}");
}

#[test]
fn s4_4_class_option_booleans() {
    // a native class's `\newif`s from its options (`@if=` in its signature file)
    let src = |opts: &str| {
        format!(
            "\\documentclass[{opts}]{{IEEEtran}}\
             \\ifCLASSOPTIONcompsoc C\\fi\\ifCLASSOPTIONconference F\\fi\
             \\ifCLASSOPTIONjournal J\\fi\\ifCLASSINFOpdf P\\fi"
        )
    };
    let tail = |s: String| {
        ex(&s)
            .rsplit('}')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    assert_eq!(tail(src("conference,compsoc")), "CFP");
    assert_eq!(tail(src("journal")), "JP");
}

#[test]
fn s4_4_ifnextchar_bgroup() {
    // `\@ifnextchar\bgroup` takes its false branch (D-042): a macro ending the true
    // branch cannot take the group as its argument yet, and loops (hott-book's `\sm`)
    let src = r"\makeatletter\def\tst{\@ifnextchar\bgroup{G}{N}}\tst{x} \tst y";
    let out = ex(src);
    assert!(out.ends_with("N{x} Ny"), "{out}");
}

#[test]
fn s4_4_ifnextchar_control_sequence_is_not_expanded() {
    // hott-book's `\sm` tests `\@ifnextchar\sm` inside `\sm`: comparing, never expanding
    let src = r"\makeatletter\def\sm#1{\@ifnextchar\sm{P}{Q}}\sm{a}\sm{b} z";
    let out = ex(src);
    assert!(out.ends_with("PQz"), "{out}");
}

#[test]
fn s4_4_string_prints_a_command_name() {
    let out = ex(r"\newcommand{\cmd}[1]{[\string#1]}\cmd{\relax}\string\foo");
    assert!(out.contains(r"[\relax]") && out.ends_with(r"\foo"), "{out}");
}
