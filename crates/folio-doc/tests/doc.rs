//! Spec tests for the document stage (SPEC §5, §7) and the whole pipeline.
#![allow(clippy::unwrap_used, clippy::default_trait_access)]

use folio_diag::{DiagSink, SourceMap};
use proptest::prelude::*;

fn build(src: &str) -> (folio_doc::Document, folio_syntax::Ast, DiagSink) {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    (doc, ex.ast, sink)
}

fn kpse() -> folio_layout::KpseResolver {
    folio_layout::KpseResolver::new("pdflatex")
}

#[test]
fn s5_4_section_and_equation_numbers() {
    let (doc, _, _) = build(
        r"\documentclass{article}\begin{document}
\section{A}\label{a}\subsection{B}\label{b}
\begin{equation}x\label{e}\end{equation}
\section{C}\subsection{D}\label{d}
\end{document}",
    );
    assert_eq!(doc.labels["a"].value, "1");
    assert_eq!(doc.labels["b"].value, "1.1");
    assert_eq!(doc.labels["e"].value, "1");
    assert_eq!(doc.labels["d"].value, "2.1");
}

#[test]
fn s5_4_report_chapters_reset_figures() {
    let (doc, _, _) = build(
        r"\documentclass{report}\begin{document}
\chapter{One}\begin{figure}\caption{x}\label{f1}\end{figure}
\chapter{Two}\begin{figure}\caption{y}\label{f2}\end{figure}
\appendix\chapter{Ex}\label{ax}
\end{document}",
    );
    assert_eq!(doc.labels["f1"].value, "1.1");
    assert_eq!(doc.labels["f2"].value, "2.1");
    assert_eq!(doc.labels["ax"].value, "A");
}

#[test]
fn s5_5_label_binds_to_last_refstepped_and_d004_before_caption() {
    let (doc, _, sink) = build(
        r"\documentclass{article}\begin{document}
\section{S}
\begin{figure}\label{early}\caption{C}\end{figure}
\begin{enumerate}\item a \item b\label{it}\end{enumerate}
\end{document}",
    );
    // D-004: a label before \caption binds to the float, with a warning
    assert_eq!(doc.labels["early"].value, "1");
    assert_eq!(doc.labels["early"].counter, "figure");
    assert!(sink
        .diagnostics()
        .iter()
        .any(|d| d.code == folio_diag::codes::DOC_LABEL_BEFORE_CAPTION));
    assert_eq!(doc.labels["it"].value, "2");
}

#[test]
fn s5_5_theorems_share_counters() {
    let (doc, _, _) = build(
        r"\documentclass{article}\usepackage{amsthm}
\newtheorem{theorem}{Theorem}[section]\newtheorem{lemma}[theorem]{Lemma}
\begin{document}\section{X}
\begin{theorem}\label{t}a\end{theorem}\begin{lemma}\label{l}b\end{lemma}
\end{document}",
    );
    assert_eq!(doc.labels["t"].value, "1.1");
    assert_eq!(doc.labels["l"].value, "1.2");
}

#[test]
fn s5_1_tree_snapshot_small_article() {
    let (doc, _, _) = build(
        r"\documentclass[11pt]{article}\usepackage{booktabs}
\begin{document}
\section{Intro}\label{s}
Text with \emph{emphasis} and a ref~\ref{s}.
\begin{itemize}\item one\item[x] two\end{itemize}
\begin{tabular}{lr}\toprule a & 1\\\bottomrule\end{tabular}
\end{document}",
    );
    insta::assert_snapshot!(doc.dump());
}

#[test]
fn s7_pageref_converges_through_the_toc() {
    let (doc, ast, _) = build(
        r"\documentclass{article}\begin{document}
\tableofcontents\newpage
\section{A}\label{a} See page~\pageref{b}.
\newpage\section{B}\label{b}
\end{document}",
    );
    let k = kpse();
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    assert!(r.converged);
    assert_eq!(r.laid.refs.get("L:a").map(String::as_str), Some("2"));
    assert_eq!(r.laid.refs.get("L:b").map(String::as_str), Some("3"));
    assert_eq!(r.laid.pages.len(), 3);
}

#[test]
fn s5_3_nfss_selects_ec_and_lm_fonts() {
    let k = kpse();
    let mut n = folio_doc::nfss::Nfss::new();
    let ten = folio_layout::Scaled::pt(10).0;
    let r = n
        .resolve(&k, "T1", "cmtt", "m", "n", folio_layout::Scaled::pt(12).0)
        .unwrap();
    assert_eq!(r.tfm, "ectt1200");
    assert_eq!(r.hyphen_char, -1);
    let r = n.resolve(&k, "T1", "lmr", "bx", "n", ten).unwrap();
    assert_eq!(r.tfm, "ec-lmbx10");
    let r = n
        .resolve(&k, "OT1", "cmr", "m", "it", folio_layout::Scaled::pt(10).0)
        .unwrap();
    assert_eq!(r.tfm, "cmti10");
    // a missing shape falls back (bx/sc → bx/n here, as NFSS substitutes)
    assert!(n.resolve(&k, "OT1", "cmtt", "bx", "sc", ten).is_some());
}

#[test]
fn s9_pipeline_writes_a_pdf() {
    let (doc, ast, _) = build(
        "\\documentclass{article}\\usepackage[T1]{fontenc}\\begin{document}Gr\u{fc}\u{df}e \\texttt{tt} --- ``q''.\\footnote{n}\\end{document}",
    );
    let k = kpse();
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    let pdf = folio_doc::write_pdf(&doc, &r, &k).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, .. ProptestConfig::default() })]
    /// SPEC §1, ENGINEERING: random small documents never panic the pipeline.
    #[test]
    fn s1_random_documents_never_panic(parts in proptest::collection::vec(prop_oneof![
        Just("word "), Just("\\section{T}"), Just("\\label{x}"), Just("\\ref{x}"),
        Just("\\begin{itemize}\\item a"), Just("\\end{itemize}"), Just("$x^2$"),
        Just("\\footnote{f}"), Just("\\begin{tabular}{l|c}a&b\\\\\\hline"), Just("\\end{tabular}"),
        Just("\\begin{figure}[h]\\caption{c}"), Just("\\end{figure}"), Just("\n\n"), Just("{"), Just("}"),
        Just("\\textbf{b"), Just("\\\\"), Just("&"), Just("\\vspace{1cm}"), Just("\\newpage"),
        Just("\\begin{center}"), Just("\\end{center}"), Just("é—«"), Just("\\clearpage"),
    ], 0..24)) {
        let body: String = parts.concat();
        let src = format!("\\documentclass{{article}}\\begin{{document}}{body}\\end{{document}}");
        let (doc, ast, _) = build(&src);
        let k = kpse();
        let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
        let _ = folio_doc::write_pdf(&doc, &r, &k);
    }
}
