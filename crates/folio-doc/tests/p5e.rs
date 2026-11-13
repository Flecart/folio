//! Spec tests for the P5e package modules (SPEC §5.8, §7.1): tcolorbox, adjustbox,
//! wrapfig, caption, subcaption, `\arraystretch` scoping and the bibliography wiring.
#![allow(clippy::unwrap_used, clippy::default_trait_access)]

use folio_diag::{DiagSink, SourceMap};
use folio_doc::tree::{BoxKind, Node};

fn build(src: &str) -> (folio_doc::Document, DiagSink) {
    let mut sm = SourceMap::new();
    let f = sm.add_file("t.tex", src).unwrap();
    let (ast, _) = folio_syntax::parse(&sm, f);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let doc = folio_doc::build(&ex.ast, folio_doc::BuildOptions::default(), &mut sink);
    (doc, sink)
}

fn walk<'a>(nodes: &'a [Node], out: &mut Vec<&'a Node>) {
    for n in nodes {
        out.push(n);
        match n {
            Node::Group(c) | Node::Inline(c) => walk(c, out),
            Node::Box { body, .. } | Node::Float { body, .. } | Node::Env { body, .. } => {
                walk(body, out);
            }
            Node::TcBox(b) => walk(&b.body, out),
            Node::Wrap(w) => walk(&w.body, out),
            _ => {}
        }
    }
}

fn all(doc: &folio_doc::Document) -> Vec<&Node> {
    let mut v = Vec::new();
    walk(&doc.body, &mut v);
    v
}

#[test]
fn s5_8_newtcolorbox_substitutes_parameters_into_options() {
    let (doc, sink) = build(
        r"\documentclass{article}\usepackage{tcolorbox}
\newtcolorbox{notebox}[2][]{
  colback=gray!5!white, % comment
  colframe=black!75!white,
  fonttitle=\bfseries, title={#2}, arc=3mm, boxrule=0.5mm, #1}
\begin{document}
\begin{notebox}[left=1mm]{Example (42)}Body.\end{notebox}
\begin{tcolorbox}[colback=white,title=\textbf{T},bogus key=1]x\end{tcolorbox}
\end{document}",
    );
    let boxes: Vec<_> = all(&doc)
        .into_iter()
        .filter_map(|n| match n {
            Node::TcBox(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 2);
    let b = &boxes[0];
    assert_eq!(b.colback, "gray!5!white");
    assert_eq!(b.colframe, "black!75!white");
    assert_eq!(b.arc.0, "3mm");
    assert_eq!(b.rules[0].0, "0.5mm");
    assert_eq!(b.titlerule.0, "0.5mm");
    assert_eq!(b.pad[0].0, "1mm"); // from #1
    let title = folio_doc::tree::plain_text(b.title.as_ref().unwrap());
    assert_eq!(title, "Example (42)");
    assert_eq!(boxes[1].colback, "white");
    // unknown keys warn once
    assert!(sink
        .diagnostics()
        .iter()
        .any(|d| d.message.contains("bogus key")));
}

#[test]
fn s5_8_adjustbox_and_resizebox_specs() {
    let (doc, _) = build(
        r"\documentclass{article}\usepackage{adjustbox}\usepackage{graphicx}
\begin{document}
\begin{adjustbox}{max width=\textwidth}x\end{adjustbox}
\resizebox{3cm}{!}{y}\rotatebox{90}{z}\scalebox{2}[3]{w}
\end{document}",
    );
    let kinds: Vec<BoxKind> = all(&doc)
        .into_iter()
        .filter_map(|n| match n {
            Node::Box { kind, .. } => Some(kind.clone()),
            _ => None,
        })
        .collect();
    let adj: Vec<_> = kinds
        .iter()
        .filter_map(|k| match k {
            BoxKind::Adjust(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(adj[0].max_width.as_ref().unwrap().0, "\\textwidth");
    assert_eq!(adj[1].width.as_ref().unwrap().0, "3cm");
    assert!(adj[1].height.is_none());
    assert!(kinds
        .iter()
        .any(|k| matches!(k, BoxKind::Rotate(d) if d.0 == "90")));
    assert!(kinds
        .iter()
        .any(|k| matches!(k, BoxKind::Scale(2000, 3000))));
}

#[test]
fn s5_8_wrapfigure_node_and_comment_dropped() {
    let (doc, _) = build(
        r"\documentclass{article}\usepackage{wrapfig}\usepackage{comment}
\begin{document}
\begin{wrapfigure}[12]{r}{0.4\textwidth}\caption{W}\label{w}\end{wrapfigure}
\begin{comment}
hidden \undefinedcommand
\end{comment}
text
\end{document}",
    );
    let w = all(&doc)
        .into_iter()
        .find_map(|n| match n {
            Node::Wrap(w) => Some(w),
            _ => None,
        })
        .unwrap();
    assert_eq!(w.lines, Some(12));
    assert_eq!(w.side, 'r');
    assert_eq!(w.width.0, "0.4\\textwidth");
    assert_eq!(doc.labels["w"].value, "1");
    let text: String = all(&doc)
        .into_iter()
        .filter_map(|n| match n {
            Node::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert!(!text.contains("hidden"));
}

#[test]
fn s5_8_captionsetup_and_captionof() {
    let (doc, _) = build(
        r"\documentclass{article}\usepackage{caption}
\captionsetup[table]{font=small,skip=10pt}
\begin{document}
\begin{minipage}{3cm}\captionof{table}{T}\label{t}\end{minipage}
\end{document}",
    );
    assert!(doc
        .settings
        .caption
        .contains(&("table".into(), "font".into(), "small".into())));
    assert!(doc
        .settings
        .caption
        .contains(&("table".into(), "skip".into(), "10pt".into())));
    assert_eq!(doc.labels["t"].value, "1");
    assert_eq!(doc.labels["t"].counter, "table");
}

#[test]
fn s5_4_subcaption_letters_restart_per_float() {
    let (doc, _) = build(
        r"\documentclass{article}\usepackage{subcaption}
\begin{document}
\begin{figure}\begin{subfigure}{.4\linewidth}\caption{a}\label{a}\end{subfigure}
\begin{subfigure}{.4\linewidth}\caption{b}\label{b}\end{subfigure}
\caption{F}\label{f}\end{figure}
\begin{figure}\begin{subfigure}{.4\linewidth}\caption{c}\label{c}\end{subfigure}
\caption{G}\label{g}\end{figure}
\end{document}",
    );
    assert_eq!(doc.labels["a"].value, "1a");
    assert_eq!(doc.labels["b"].value, "1b");
    assert_eq!(doc.labels["f"].value, "1");
    assert_eq!(doc.labels["c"].value, "2a");
    assert_eq!(doc.labels["g"].value, "2");
}

#[test]
fn s5_1_arraystretch_is_scoped() {
    let (doc, _) = build(
        r"\documentclass{article}
\begin{document}
{\renewcommand{\arraystretch}{2}\begin{tabular}{l}a\end{tabular}}
\end{document}",
    );
    let set = all(&doc).into_iter().any(|n| {
        matches!(n, Node::SetLength { name, value, .. } if name == "@arraystretch" && value.0 == "2pt")
    });
    assert!(set);
    // not a document-wide setting
    assert!(!doc
        .settings
        .lengths
        .iter()
        .any(|(n, _, _)| n == "@arraystretch"));
}

#[test]
fn s7_1_bibliography_request_and_natbib_labels() {
    let (doc, _) = build(
        r"\documentclass{article}\usepackage{natbib}
\begin{document}
\citet{a} \citep[p.~2]{b,c} \nocite{*}
\bibliographystyle{plainnat}
\begin{thebibliography}{2}
\bibitem[Akata et~al.(2023)Akata, Schulz, and Oh]{a}
E.~Akata. \newblock Title.
\bibitem[{U.S. Dept}(2026)]{DoW_AI_2026}
U.S. Dept. \newblock Other.
\end{thebibliography}
\bibliography{refs,more}
\end{document}",
    );
    let r = &doc.settings.bib;
    assert_eq!(r.cites, vec!["a", "b", "c", "*"]);
    assert_eq!(r.style.as_deref(), Some("plainnat"));
    assert_eq!(r.files, vec!["refs", "more"]);
    assert!(r.span.is_some());
    assert!(r.author_year);
    let a = &r.labels["a"];
    assert_eq!(folio_doc::tree::plain_text(&a.year), "2023");
    assert!(folio_doc::tree::plain_text(&a.short).starts_with("Akata et"));
    let d = &r.labels["DoW_AI_2026"];
    assert_eq!(folio_doc::tree::plain_text(&d.short), "U.S. Dept");
}

#[test]
fn s7_1_shipped_bbl_when_the_database_is_missing() {
    // arXiv sources ship `<jobname>.bbl` without the `.bib`: it is used
    let dir = std::env::temp_dir().join(format!("folio-s7-1-bbl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bbl =
        "\\begin{thebibliography}{1}\n\\bibitem{k} A. Author. Shipped.\n\\end{thebibliography}\n";
    std::fs::write(dir.join("paper.bbl"), bbl).unwrap();
    let (doc, _) = build(
        r"\documentclass{article}
\begin{document}
\cite{k}
\bibliographystyle{plain}
\bibliography{nowhere}
\end{document}",
    );
    let dirs = folio_doc::SearchDirs::single(&dir);
    let loc = folio_bib::Locator::new();
    let s = folio_doc::bib::prepare_job(&doc, &dirs, &loc, "paper").unwrap();
    assert!(s.text.contains("Shipped."), "{}", s.text);
    let s = folio_doc::bib::prepare_job(&doc, &dirs, &loc, "other").unwrap();
    assert!(!s.text.contains("Shipped."));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn s7_1_speculation_reads_the_request_from_the_source() {
    let src = r"\documentclass[%
 aip,% the journal
 reprint]{revtex4-2}
\newcommand{\citeme}{\cite{inmacro}}
\begin{document}
\cite{a,b} % \cite{commented}
\verb+\cite{verb}+ \citep[see][p.~2]{c}
\begin{verbatim}
\cite{verbatim}
\end{verbatim}
\nocite{*}
\bibliography{refs, more}
\end{document}";
    let g = folio_doc::bib::guess(src).unwrap();
    assert_eq!(g.request.cites, vec!["a", "b", "c", "*"]);
    assert_eq!(g.request.files, vec!["refs", "more"]);
    assert_eq!(g.request.style, None);
    // the class's default style, its options read past comments
    assert_eq!(g.style.as_deref(), Some("aipnum4-2"));
    let (a, b) = g.request.span.unwrap();
    assert_eq!(&src[a as usize..b as usize], r"\bibliography{refs, more}");
    // what cannot be read literally gives no guess
    assert!(folio_doc::bib::guess(r"\cite{\k}\bibliography{r}").is_none());
    assert!(folio_doc::bib::guess(r"\bibliography{\jobname}").is_none());
    assert!(folio_doc::bib::guess(r"\cite{a}\printbibliography\bibliography{r}").is_none());
    assert!(folio_doc::bib::guess(r"\cite{a}").is_none());
}

#[test]
fn s7_1_speculation_is_confirmed_and_equals_two_builds() {
    let dir = std::env::temp_dir().join(format!("folio-s7-1-spec-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bbl = "\\begin{thebibliography}{2}\n\\bibitem{k} A. Author. Shipped.\n\
               \\bibitem{m} B. Author. Other.\n\\end{thebibliography}\n";
    std::fs::write(dir.join("paper.bbl"), bbl).unwrap();
    let dirs = folio_doc::SearchDirs::single(&dir);
    let loc = folio_bib::Locator::new();
    let build = |src: &str, bbl_after| {
        let mut sm = SourceMap::new();
        let f = sm.add_file("t.tex", src).unwrap();
        let (ast, _) = folio_syntax::parse(&sm, f);
        let mut sink = DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        let opts = folio_doc::BuildOptions {
            bbl_after,
            ..Default::default()
        };
        folio_doc::build(&ex.ast, opts, &mut sink)
    };
    let check = |src: &str, confirmed: bool| {
        // two builds: the request, then the `.bbl` in place of `\bibliography`
        let first = build(src, None);
        let s = folio_doc::bib::prepare_job(&first, &dirs, &loc, "paper").unwrap();
        let (a, b) = (s.span.0 as usize, s.span.1 as usize);
        let two = format!(
            "{}{}{}",
            &src[..a],
            folio_doc::bib::contain(&s.text),
            &src[b..]
        );
        let two = build(&two, None);
        // one build: the guessed `.bbl` after `\bibliography`
        let g = folio_doc::bib::guess(src).unwrap();
        let s = folio_doc::bib::prepare_guess(&g, &dirs, &loc, "paper").unwrap();
        let at = g.request.span.unwrap().1 as usize;
        let one = format!(
            "{}{}{}",
            &src[..at],
            folio_doc::bib::contain(&s.text),
            &src[at..]
        );
        let one = build(&one, g.request.span);
        assert_eq!(folio_doc::bib::confirms(&g, &one), confirmed);
        assert!(folio_doc::bib::confirms_but_keys(&g, &one));
        if confirmed {
            assert_eq!(format!("{:?}", one.body), format!("{:?}", two.body));
        }
    };
    check(
        r"\documentclass{article}
\begin{document}
Text \cite{k}.
\bibliographystyle{plain}
\bibliography{nowhere}
More \cite{m}.
\end{document}",
        true,
    );
    // a citation made by a macro: the guess misses its key
    check(
        r"\documentclass{article}
\newcommand{\both}{\cite{k,m}}
\begin{document}
Text \both.
\bibliographystyle{plain}
\bibliography{nowhere}
\end{document}",
        false,
    );
    let _ = std::fs::remove_dir_all(&dir);
}
