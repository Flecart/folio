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
    let (p, e, _) = expand(r"\def\x#1.{[#1]}\x a.");
    assert_eq!(codes(&p.diags), vec!["W0106", "W0001"]);
    assert!(e.needs_fallback);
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
    let (p, e, _) = expand(r"\newcommand\be{\begin{equation}}\newcommand\ee{\end{equation}}");
    assert_eq!(codes(&p.diags), vec!["W0111", "W0111"]);
    assert!(e.needs_fallback);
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
fn s4_4_primitive_conditionals_are_unsupported() {
    let (p, e, _) = expand(r"\ifcat a b x\fi \ifnum 1<2 y\fi");
    assert_eq!(codes(&p.diags).iter().filter(|c| **c == "W0107").count(), 2);
    assert!(e.needs_fallback);
    // an `\if..` nobody declares is reported when it is expanded
    let (_, e, d) = expand(r"\ifmystery a\fi");
    assert!(codes(&d).contains(&"W0107") && e.needs_fallback);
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
        (r"\def\x#1;{}", "W0106"),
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
fn s9_3_plain_documents_do_not_need_fallback() {
    let (_, e, _) = expand(r"\documentclass{article}\begin{document}Hi\end{document}");
    assert!(!e.needs_fallback);
}
