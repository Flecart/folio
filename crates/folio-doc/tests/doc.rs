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

fn kpse() -> folio_doc::testing::RecordingResolver {
    folio_doc::testing::resolver()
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
    // Latin Modern is the Debian package `lmodern` (CI installs it explicitly)
    let r = n
        .resolve(&k, "T1", "lmr", "bx", "n", ten)
        .expect("T1 lmr/bx/n: are t1lmr.fd and ec-lmbx10.tfm installed (lmodern)?");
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

/// SPEC §9.4: `SyncTeX` points change nothing in the output, and the words after a space
/// or a paragraph break and the heading titles get a point at their source byte.
#[test]
fn s9_4_synctex_points_leave_the_pdf_unchanged() {
    let src = "\\documentclass{article}\\begin{document}\\section{Intro}\nFirst line of text\nsecond line with a \\emph{word}.\n\nNew paragraph\\footnote{note}.\n\\begin{itemize}\\item An item\\end{itemize}\n\\end{document}";
    let pdf_and_sync = |sync: bool| {
        let mut sm = SourceMap::new();
        let f = sm.add_file("t.tex", src).unwrap();
        let (ast, _) = folio_syntax::parse(&sm, f);
        let mut sink = DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        let opts = folio_doc::BuildOptions {
            sync,
            ..folio_doc::BuildOptions::default()
        };
        let doc = folio_doc::build(&ex.ast, opts, &mut sink);
        let k = kpse();
        let r = folio_doc::fixpoint(&doc, &ex.ast, &k, &folio_doc::LayoutOptions::default());
        let pdf_opts = folio_pdf::PdfOptions {
            creation_date: Some(0),
            ..folio_pdf::PdfOptions::default()
        };
        folio_doc::write_pdf_synced(&doc, &r, &k, pdf_opts).unwrap()
    };
    let (off, sync_off) = pdf_and_sync(false);
    let (on, sync_on) = pdf_and_sync(true);
    assert_eq!(off, on, "the PDF must not depend on --synctex");
    assert!(sync_off.iter().all(|p| p.boxes.is_empty()));
    let boxes: Vec<_> = sync_on.iter().flat_map(|p| &p.boxes).collect();
    let starts: Vec<u32> = boxes.iter().map(|b| b.source).collect();
    let at = |w: &str| u32::try_from(src.find(w).unwrap()).unwrap();
    // the heading, then the paragraph line by line (the first word of a paragraph that
    // follows a heading has no preceding space and inherits the heading's point)
    for w in ["Intro", "second", "New", "item\\end"] {
        assert!(
            boxes
                .iter()
                .any(|b| b.points.iter().any(|p| p.source == at(w))),
            "no point for `{w}`: {starts:?}"
        );
    }
    // every box has a source in the document text
    assert!(
        starts.iter().all(|&s| (s as usize) < src.len()),
        "{starts:?}"
    );
}

/// All glyphs of a node list, glue as a space.
fn glyph_text(list: &[folio_layout::Node], s: &mut String) {
    use folio_layout::Node as L;
    for n in list {
        match n {
            L::Glyph(g) => s.push(char::from(g.ch as u8)),
            L::Ligature(l) => s.extend(l.orig.iter().map(|&c| char::from(c as u8))),
            L::Glue(_) => s.push(' '),
            L::HList(b) | L::VList(b) => glyph_text(&b.list, s),
            _ => {}
        }
    }
}

// SPEC §5.7: `\maketitle` without `\date` prints the build date (`BuildOptions::today`),
// also in a document with a bibliography (regression: it printed January 1, 1970).
#[test]
fn s5_7_maketitle_date_is_the_build_date() {
    let src = r"\documentclass{article}\title{T}\author{A}\begin{document}\maketitle
Text \today.\bibliographystyle{plain}\bibliography{none}\end{document}";
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let opts = folio_doc::BuildOptions {
        today: (2026, 11, 5),
        ..Default::default()
    };
    let doc = folio_doc::build(&ex.ast, opts, &mut sink);
    let k = kpse();
    let r = folio_doc::fixpoint(&doc, &ex.ast, &k, &folio_doc::LayoutOptions::default());
    let mut text = String::new();
    for p in &r.laid.pages {
        glyph_text(&p.content.list, &mut text);
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(text.matches("November 5, 2026").count(), 2, "{text}");
    assert!(!text.contains("1970"), "{text}");
}

// SPEC §5.8 "Document files": `\includegraphics` without an extension tries pdfTeX's
// extensions, in the document directories, the `\graphicspath` entries and the data
// trees (regression: `example-image` was "not found").
#[test]
fn s5_8_includegraphics_extensions_and_graphicspath() {
    let k = kpse();
    if folio_testkit::require(
        folio_layout::FileResolver::find(&k, "example-image.pdf", folio_layout::FileKind::Tex),
        "example-image.pdf (mwe)",
    )
    .is_none()
    {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
    let (doc, ast, _) = build(
        r"\documentclass{article}\usepackage{graphicx}\graphicspath{{fixtures/}}
\begin{document}\includegraphics[width=1cm]{example-image}
\includegraphics[width=1cm]{gray}\includegraphics[width=1cm,page=1,pagebox=mediabox]{figure}
\end{document}",
    );
    let opts = folio_doc::LayoutOptions {
        dirs: folio_doc::SearchDirs::single(root),
    };
    let r = folio_doc::fixpoint(&doc, &ast, &k, &opts);
    let errs: Vec<String> = r.laid.diags.iter().map(|d| d.message.clone()).collect();
    assert!(errs.is_empty(), "{errs:?}");
    let names: Vec<String> = (0..r.laid.images.len())
        .filter_map(|i| r.laid.images.path(folio_layout::ImageId(i)))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["example-image.pdf", "gray.png", "figure.pdf"]);
}

// SPEC §8: with hyperref, `\ref` links to the heading's named destination
// (`section.1`), footnote marks to `Hfootnote.1`, and the destinations are in the
// catalog's name tree (regression: links went to the label's own position).
#[test]
fn s8_hyperref_named_destinations() {
    let (doc, ast, _) = build(
        r"\documentclass{article}\usepackage{hyperref}\begin{document}
\section{Intro}\label{sec:a}Some text.\footnote{A note.}
\newpage See Section~\ref{sec:a}.
\end{document}",
    );
    let k = kpse();
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    let opts = folio_pdf::PdfOptions {
        compress_level: 0,
        ..folio_pdf::PdfOptions::default()
    };
    let pdf = folio_doc::write_pdf_with(&doc, &r, &k, opts).unwrap();
    let t = String::from_utf8_lossy(&pdf);
    assert!(t.contains("/A << /S /GoTo /D (section.1) >>"), "ref link");
    assert!(
        t.contains("/A << /S /GoTo /D (Hfootnote.1) >>"),
        "footnote link"
    );
    assert!(t.contains("(section.1) ["), "named destination");
    assert!(t.contains("(Hfootnote.1) ["), "footnote destination");
}

// SPEC §7: a `\ref` link's target is chosen after layout, so a document that prints
// no page value is laid out once (the confirming iteration is counted, not run), and
// the link still goes to the heading's destination; a `\pageref` needs the second.
#[test]
fn s7_ref_links_need_no_second_layout() {
    let k = kpse();
    let laid = |src: &str| {
        let (doc, ast, _) = build(src);
        let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
        let opts = folio_pdf::PdfOptions {
            compress_level: 0,
            ..folio_pdf::PdfOptions::default()
        };
        let pdf = folio_doc::write_pdf_with(&doc, &r, &k, opts).unwrap();
        (
            r.iterations,
            r.layouts,
            String::from_utf8_lossy(&pdf).into_owned(),
        )
    };
    let (it, runs, t) = laid(
        r"\documentclass{article}\usepackage{hyperref}\begin{document}
\section{Intro}\label{sec:a}Some text. See Section~\ref{sec:a}.
\end{document}",
    );
    assert_eq!((it, runs), (2, 1));
    assert!(t.contains("/A << /S /GoTo /D (section.1) >>"), "ref link");
    let (it, runs, _) = laid(
        r"\documentclass{article}\usepackage{hyperref}\begin{document}
\section{Intro}\label{sec:a}Some text. See page~\pageref{sec:a}.
\end{document}",
    );
    assert_eq!((it, runs), (2, 2));
}

// SPEC §5.8: placeins' `\FloatBarrier` places the floats that wait (a `p` float here)
// before the text after it; without waiting floats it does nothing.
#[test]
fn s5_8_float_barrier_places_waiting_floats() {
    let pages = |barrier: &str| {
        let (doc, ast, _) = build(&format!(
            r"\documentclass{{article}}\usepackage{{placeins}}\begin{{document}}
Before.\begin{{figure}}[p]\rule{{1cm}}{{1cm}}\caption{{F}}\end{{figure}}
{barrier}After. Last.
\end{{document}}"
        ));
        let k = kpse();
        let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
        r.laid.pages.len()
    };
    assert_eq!(pages(""), 2, "text page, then the float page");
    assert_eq!(pages("\\FloatBarrier "), 3, "text, float page, the rest");
}

// SPEC §5.8, floats.md §F.7: `\FloatBarrier` ends the column rather than clearing the
// page: a waiting `figure*` goes to the top of the next page with the text after the
// barrier (2 pages, as pdflatex); afterwards `\suppressfloats[t]` keeps a `[t]` float off
// the barrier's page.
#[test]
fn s5_8_float_barrier_newpage_then_suppress_top() {
    let pages = |cls: &str, body: &str| {
        let (doc, ast, _) = build(&format!(
            r"\documentclass[{cls}]{{article}}\usepackage{{placeins}}\begin{{document}}
{body}
\end{{document}}"
        ));
        let k = kpse();
        let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
        r.laid.pages.len()
    };
    let wide = r"Before.\begin{figure*}\rule{1cm}{1cm}\caption{F}\end{figure*}
\FloatBarrier After. Last.";
    assert_eq!(pages("twocolumn", wide), 2, "figure* on top of page 2");
    let top = r"Before.\FloatBarrier After.\begin{figure}[t]\rule{1cm}{1cm}\caption{F}\end{figure}
Last.";
    assert_eq!(pages("", top), 2, "the [t] figure waits for page 2");
}

// SPEC §8: `\cref{a,b}` links each number to its own label ("sections 1 and 2": the
// name with the first number, then the second), as cleveref with hyperref does.
#[test]
fn s8_cref_links_every_key() {
    let (doc, ast, _) = build(
        r"\documentclass{article}\usepackage{hyperref,cleveref}\begin{document}
\section{A}\label{a}\section{B}\label{b}
See \cref{a,b} and \ref{a}.
\end{document}",
    );
    let k = kpse();
    let r = folio_doc::fixpoint(&doc, &ast, &k, &folio_doc::LayoutOptions::default());
    let opts = folio_pdf::PdfOptions {
        compress_level: 0,
        ..folio_pdf::PdfOptions::default()
    };
    let pdf = folio_doc::write_pdf_with(&doc, &r, &k, opts).unwrap();
    let t = String::from_utf8_lossy(&pdf);
    assert_eq!(
        t.matches("/D (section.1) >>").count(),
        2,
        "cref first key + ref"
    );
    assert_eq!(t.matches("/D (section.2) >>").count(), 1, "cref second key");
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
