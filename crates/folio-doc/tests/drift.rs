//! Spec tests of the constructs found by the G3 page-drift round (books and the exam
//! manual): `\rlap`/`\llap` and `\makebox`'s `\hss`, `trivlist`, a list that starts an
//! item, verbatim spaces, declarations as environments, `\medbreak` and friends, amsthm's
//! `\newtheoremstyle`, the exam class's `\answerline` and question numbering; round 4:
//! opener macros and command-form environments in definitions, exam's `solutionbox`,
//! amsbook's contents.
#![allow(clippy::unwrap_used)]

use folio_doc::testing::{compile, compile_body};

fn lines(c: &folio_doc::testing::Compiled) -> Option<Vec<String>> {
    c.lines().map(|v| {
        v.into_iter()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect()
    })
}

/// SPEC §6.1: `\rlap`/`\llap` take no width, so the three parts share one line.
#[test]
fn s6_1_rlap_llap_take_no_width() {
    let c = compile_body(
        "",
        r"\noindent\hbox to\textwidth{\rlap{AAA}\hfil BBB\hfil\llap{CCC}}

\noindent\hbox to\textwidth{\hfil\llap{\parbox[b]{\textwidth}{\raggedleft RRR}}}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(
        l.iter()
            .any(|x| x.contains("AAA") && x.contains("BBB") && x.contains("CCC")),
        "{l:?}"
    );
    assert!(l.iter().any(|x| x.contains("RRR")), "{l:?}");
}

/// SPEC §6.1: an enumerate that starts an item puts the item's label on its first
/// line (`\@donoparitem`).
#[test]
fn s6_1_list_in_label_shares_the_line() {
    let c = compile_body(
        "",
        r"\begin{enumerate}\item\begin{enumerate}\item First\item Second\end{enumerate}
\item Plain\end{enumerate}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(
        l.iter()
            .any(|x| x.starts_with("1.") && x.contains("(a)") && x.contains("First")),
        "{l:?}"
    );
}

/// SPEC §6.1: `trivlist` items have no label room; verbatim spaces never break.
#[test]
fn s6_1_trivlist_and_verbatim_spaces() {
    let c = compile_body(
        "",
        "Before\n\\begin{trivlist}\\item[] Hello\n\\end{trivlist}\nafter.\n\n\
         \\begin{minipage}{2cm}\\begin{verbatim}\nab cd ef gh ij kl mn op\n\\end{verbatim}\\end{minipage}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(l.iter().any(|x| x == "Hello"), "{l:?}");
    assert!(
        l.iter().any(|x| x.contains("ab cd ef gh ij kl mn op")),
        "{l:?}"
    );
}

/// SPEC §5.3: `\begin{small}` applies `\small` to its body.
#[test]
fn s5_3_declaration_environment() {
    let c = compile_body("", r"\begin{small}tiny words\end{small}");
    assert!(!c.codes().contains(&"W0002"), "{:?}", c.codes());
    assert!(c.tree().contains("Small"), "{}", c.tree());
}

/// SPEC §6.3: `\medbreak` is a penalty and a skip, not text; a second break after a
/// first adds its own skip.
#[test]
fn s6_3_medbreak_is_a_skip_break() {
    let c = compile_body("", "One.\n\n\\medbreak\\bigbreak\\goodbreak\\filbreak Two.");
    assert!(c.codes().is_empty(), "{:?}", c.codes());
    assert_eq!(c.tree().matches("SkipBreak").count(), 2, "{}", c.tree());
}

/// SPEC §5.8: `\newtheoremstyle` sets the head punctuation and the head font.
#[test]
fn s5_8_newtheoremstyle_head() {
    let c = compile(
        r"\documentclass{book}\usepackage{amsthm}
\newtheoremstyle{exercise}{}{}{\itshape\small}{}{\bfseries\itshape\small}{:}{.5em}{}
\theoremstyle{exercise}\newtheorem{exercise}{Exercise}
\begin{document}\begin{exercise}Prove it.\end{exercise}\end{document}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(l.iter().any(|x| x.starts_with("Exercise 1:")), "{l:?}");
}

/// SPEC §5.7: exam's `questions` restarts its numbers; `\answerline` prints the label
/// and a rule on a line of its own.
#[test]
fn s5_7_exam_answerline_and_numbers() {
    let c = compile(
        r"\documentclass{exam}\begin{document}
\begin{questions}\question One?\answerline\question Two?\end{questions}
\begin{questions}\question Three?\end{questions}\end{document}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(
        l.iter().any(|x| x.starts_with("1.") && x.contains("Three")),
        "{l:?}"
    );
    assert!(l.iter().any(|x| x.trim() == "1."), "{l:?}");
}

/// SPEC §4.1: a macro that only opens an environment, used in a user environment's
/// begin code before more of that code (`\mybeginframe\centering`), holds the rest:
/// the figure's caption is inside the frame, not after an empty one.
#[test]
fn s4_1_opener_macro_in_begin_code() {
    let c = compile(
        r"\documentclass{article}\usepackage{tcolorbox}
\newcommand{\mybeginframe}{\begin{tcolorbox}[colframe=lightgray]}
\newcommand{\myendframe}{\end{tcolorbox}}
\newenvironment{myfig}{\begin{figure}[ht]\mybeginframe\centering}{\myendframe\end{figure}}
\begin{document}
Text.
\begin{myfig}
Inside.
\caption{Convergence.}
\end{myfig}
\end{document}",
    );
    assert!(!c.codes().contains(&"W0312"), "{:?}", c.codes());
    let Some(l) = lines(&c) else { return };
    let inside = l.iter().position(|x| x.contains("Inside")).unwrap();
    let cap = l
        .iter()
        .position(|x| x.contains("Figure 1: Convergence"))
        .unwrap();
    assert!(inside < cap, "{l:?}");
}

/// SPEC §4.1: the command form of an environment in a definition
/// (`\wrapfigure[#1]{r}{#2}` .. `\endwrapfigure`) is its `\begin`/`\end`.
#[test]
fn s4_1_command_form_environment_in_definition() {
    let c = compile(
        r"\documentclass{article}\usepackage{wrapfig}
\newenvironment{mywrap}[2][]{\wrapfigure[#1]{r}{#2}\centering}{\endwrapfigure}
\begin{document}
Before.
\begin{mywrap}{2in}
\rule{1in}{1in}
\end{mywrap}
After the figure text.
\end{document}",
    );
    assert!(!c.codes().contains(&"W0001"), "{:?}", c.codes());
    assert!(!c.plain().contains("2in"), "{}", c.plain());
}

/// SPEC §5.7: exam's `solutionbox{h}` is always an empty frame (its solution only
/// with answers), `TheSolution` always prints.
#[test]
fn s5_7_exam_solutionbox_and_thesolution() {
    let c = compile(
        r"\documentclass{exam}
\begin{document}
\begin{solutionbox}{1in}Hidden answer.\end{solutionbox}
\begin{TheSolution}Shown answer.\end{TheSolution}
\end{document}",
    );
    let Some(t) = c.text() else { return };
    assert!(!t.contains("Hidden"), "{t}");
    assert!(t.contains("Shown answer"), "{t}");
}

/// SPEC §5.4: amsbook's contents lines are `\@tocline`s: `Chapter 1.` hung by the
/// widest chapter label, no dot leaders; its sections are `\arabic{section}`.
#[test]
fn s5_4_ams_contents_lines() {
    let c = compile(
        r"\documentclass{amsbook}
\begin{document}
\tableofcontents
\chapter{Limits}
\section{Informal}
\end{document}",
    );
    let Some(l) = lines(&c) else { return };
    assert!(
        l.iter().any(|x| x.starts_with("Chapter 1. Limits")),
        "{l:?}"
    );
    assert!(l.iter().any(|x| x.starts_with("1. Informal")), "{l:?}");
    assert!(!l.iter().any(|x| x.contains(". . .")), "{l:?}");
}
