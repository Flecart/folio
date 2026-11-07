//! Spec tests of the constructs found by the G3 page-drift round (books and the exam
//! manual): `\rlap`/`\llap` and `\makebox`'s `\hss`, `trivlist`, a list that starts an
//! item, verbatim spaces, declarations as environments, `\medbreak` and friends, amsthm's
//! `\newtheoremstyle`, the exam class's `\answerline` and question numbering.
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
