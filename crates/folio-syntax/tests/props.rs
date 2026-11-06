//! Property tests (ENGINEERING.md): the lexer, parser and expander never panic on any
//! input; spans are always in bounds; parse → print → parse round-trips.

mod common;

use folio_diag::{DiagSink, Renderer, SourceMap};
use folio_syntax::{LexConfig, TokenKind};
use proptest::prelude::*;

/// Strings biased towards LaTeX syntax.
fn latexish() -> impl Strategy<Value = String> {
    let atoms = prop_oneof![
        Just("\\".to_owned()),
        Just("{".to_owned()),
        Just("}".to_owned()),
        Just("$".to_owned()),
        Just("&".to_owned()),
        Just("#".to_owned()),
        Just("^".to_owned()),
        Just("_".to_owned()),
        Just("~".to_owned()),
        Just("%".to_owned()),
        Just("[".to_owned()),
        Just("]".to_owned()),
        Just("*".to_owned()),
        Just(" ".to_owned()),
        Just("\n".to_owned()),
        Just("\n\n".to_owned()),
        Just("'".to_owned()),
        Just("é".to_owned()),
        Just("@".to_owned()),
        Just("\\begin{".to_owned()),
        Just("\\end{".to_owned()),
        Just("itemize}".to_owned()),
        Just("tabular}".to_owned()),
        Just("align}".to_owned()),
        Just("verbatim}".to_owned()),
        Just("\\left(".to_owned()),
        Just("\\right)".to_owned()),
        Just("\\middle|".to_owned()),
        Just("\\verb|".to_owned()),
        Just("\\\\".to_owned()),
        Just("\\newcommand".to_owned()),
        Just("\\def".to_owned()),
        Just("\\let".to_owned()),
        Just("\\newenvironment".to_owned()),
        Just("\\NewDocumentCommand".to_owned()),
        Just("\\iffoo".to_owned()),
        Just("\\newif".to_owned()),
        Just("\\else".to_owned()),
        Just("\\fi".to_owned()),
        Just("\\or".to_owned()),
        Just("\\makeatletter".to_owned()),
        Just("\\ExplSyntaxOn".to_owned()),
        Just("\\frac".to_owned()),
        Just("\\section".to_owned()),
        Just("\\x".to_owned()),
        Just("\\usepackage{amsmath}".to_owned()),
        Just("#1".to_owned()),
        Just("##1".to_owned()),
        "[a-z]{1,4}",
    ];
    proptest::collection::vec(atoms, 0..60).prop_map(|v| v.concat())
}

/// Well-formed LaTeX fragments (for the round-trip property).
fn wellformed() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        "[a-z]{1,5}".prop_map(|s| s),
        Just(" ".to_owned()),
        Just("\n\n".to_owned()),
        Just("~".to_owned()),
        Just("\\,".to_owned()),
        Just("\\%".to_owned()),
        Just("\\LaTeX{}".to_owned()),
        Just("% note\n".to_owned()),
        Just("\\verb|a{b|".to_owned()),
        Just("$x^2_{i}+\\frac12$".to_owned()),
        Just("$\\left(a\\middle|b\\right]$".to_owned()),
        Just("\\[ f'(x) = \\sum\\limits_{k=1}^n k \\]".to_owned()),
        Just("\\item[a] ".to_owned()),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        let list = proptest::collection::vec(inner, 0..5).prop_map(|v| v.concat());
        prop_oneof![
            list.clone().prop_map(|s| format!("{{{s}}}")),
            list.clone().prop_map(|s| format!("\\textbf{{{s}}}")),
            list.clone().prop_map(|s| format!("\\section*[{s}]{{{s}}}")),
            list.clone().prop_map(|s| format!("\\begin{{center}}{s}\\end{{center}}")),
            list.clone().prop_map(|s| format!("\\begin{{itemize}}\\item {s}\\end{{itemize}}")),
            list.clone().prop_map(|s| format!("\\begin{{tabular}}{{ll}}{s}&{s}\\\\{s}\\end{{tabular}}")),
            list.clone().prop_map(|s| format!("\\newcommand{{\\m}}[1]{{<#1{s}>}}\\m{{{s}}}")),
            list.clone().prop_map(|s| format!("\\iftrue {s}\\else {s}\\fi ")),
            list.clone().prop_map(|s| format!("\\newenvironment{{e}}{{\\begin{{quote}}}}{{\\end{{quote}}}}\\begin{{e}}{s}\\end{{e}}")),
            list.prop_map(|s| format!("\\unknowncmd[{s}]{{{s}}}")),
        ]
    })
}

fn check_spans(sm: &SourceMap, ast: &folio_syntax::Ast) {
    let len = sm.file(ast.file).text().len() as u32;
    ast.walk(ast.root, |n| {
        let s = ast.span(n);
        assert!(
            s.start <= s.end && s.end <= len,
            "span {s:?} out of bounds (len {len})"
        );
        if let Some(o) = ast.node(n).origin {
            assert!(o.end <= len);
        }
    });
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn s2_lexer_never_panics_and_spans_are_ordered(src in "\\PC{0,200}") {
        // SPEC §2, §2.6
        let toks = folio_syntax::tokenize(&src, LexConfig::default());
        let mut prev = 0u32;
        for t in &toks {
            prop_assert!(t.start >= prev && t.end >= t.start && t.end as usize <= src.len());
            prop_assert!(src.is_char_boundary(t.start as usize) && src.is_char_boundary(t.end as usize));
            prev = t.end;
            if let TokenKind::Text(s) = t.kind {
                prop_assert_eq!(s, &src[t.start as usize..t.end as usize]);
            }
        }
    }

    #[test]
    fn s2_lexer_never_panics_on_latexish(src in latexish()) {
        let toks = folio_syntax::tokenize(&src, LexConfig { at_letter: true });
        for t in &toks {
            prop_assert!(t.end as usize <= src.len());
        }
    }

    #[test]
    fn s2_1_load_source_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
        let mut sm = SourceMap::new();
        let (id, diags) = folio_syntax::load_source(&mut sm, "x.tex", &bytes);
        let id = id.expect("small");
        // offsets are preserved: one byte in, one byte out
        prop_assert_eq!(sm.file(id).text().len(), bytes.len());
        prop_assert_eq!(diags.is_empty(), std::str::from_utf8(&bytes).is_ok());
        let (ast, _) = folio_syntax::parse(&sm, id);
        check_spans(&sm, &ast);
    }

    #[test]
    fn s3_parse_and_expand_never_panic(src in latexish()) {
        // SPEC §3, §4, §10: any input gives an AST plus diagnostics
        let (sm, ast, diags) = folio_syntax::parse_str(&src);
        check_spans(&sm, &ast);
        let mut sink = DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        check_spans(&sm, &ex.ast);
        for d in diags.iter().chain(sink.diagnostics()) {
            for l in &d.labels {
                prop_assert!(l.span.end as usize <= src.len());
            }
        }
        let _ = Renderer::plain().render_all(diags.iter().chain(sink.diagnostics()), &sm);
        let _ = folio_syntax::print(&ast, false);
        let _ = folio_syntax::print(&ex.ast, false);
    }

    #[test]
    fn s3_parse_never_panics_on_arbitrary_text(src in "\\PC{0,300}") {
        let (sm, ast, _) = folio_syntax::parse_str(&src);
        check_spans(&sm, &ast);
        let mut sink = DiagSink::new();
        let _ = folio_syntax::expand(&ast, &mut sink);
    }

    #[test]
    fn s3_print_parse_round_trip(src in wellformed()) {
        let (_, ast, diags) = folio_syntax::parse_str(&src);
        prop_assume!(diags.iter().all(|d| !d.is_error()));
        let printed = folio_syntax::print(&ast, false);
        let (_, ast2, diags2) = folio_syntax::parse_str(&printed);
        prop_assert!(diags2.iter().all(|d| !d.is_error()), "printed: {printed:?}");
        prop_assert_eq!(ast.dump(false), ast2.dump(false), "printed: {:?}", printed);
        // printing is idempotent
        prop_assert_eq!(folio_syntax::print(&ast2, false), printed);
    }

}

fn short_latexish() -> impl Strategy<Value = String> {
    proptest::collection::vec(latexish(), 1..4).prop_map(|v| v.concat().chars().take(24).collect())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, max_global_rejects: 200_000, ..ProptestConfig::default() })]

    #[test]
    fn s3_print_parse_round_trip_latexish(src in short_latexish()) {
        let (_, ast, diags) = folio_syntax::parse_str(&src);
        prop_assume!(diags.iter().all(|d| !d.is_error()));
        let printed = folio_syntax::print(&ast, false);
        let (_, ast2, _) = folio_syntax::parse_str(&printed);
        prop_assert_eq!(ast.dump(false), ast2.dump(false), "src {:?} printed {:?}", src, printed);
    }
}

// ---- SPEC §10: error containment ---------------------------------------------------

/// The text the expanded `document` environment typesets (words and spaces, in order).
fn body_text(src: &str) -> String {
    let (_, ast, _) = folio_syntax::parse_str(src);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&ast, &mut sink);
    let a = &ex.ast;
    let mut doc = None;
    a.walk(a.root, |n| {
        if let folio_syntax::NodeKind::Environment(e) = a.kind(n) {
            if doc.is_none() && a.str(e.name) == "document" {
                doc = Some(n);
            }
        }
    });
    let mut s = String::new();
    if let Some(d) = doc {
        a.walk(d, |n| match a.kind(n) {
            folio_syntax::NodeKind::Text(t) => s.push_str(a.str(*t)),
            folio_syntax::NodeKind::Space | folio_syntax::NodeKind::ParBreak => s.push(' '),
            _ => {}
        });
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

const BODY: &str = "Alpha beta gamma.\n\nDelta epsilon zeta.\n";

fn with_preamble(extra: &str) -> String {
    format!("\\documentclass{{article}}\n{extra}\n\\begin{{document}}\n{BODY}\\end{{document}}\n")
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn s10_garbage_in_a_package_region_never_changes_the_body(g in latexish()) {
        // SPEC §5.8/§10: whatever a spliced package contains, it is contained in its
        // region: the document body comes out exactly as without it
        let region = format!("\\FolioPackage{{junk}}{{}}%\n{g}\n\\FolioEndPackage{{junk}}");
        prop_assert_eq!(body_text(&with_preamble(&region)), body_text(&with_preamble("")));
    }

    #[test]
    fn s10_preamble_errors_never_lose_the_body(g in latexish()) {
        // SPEC §10: `\begin{document}` is a synchronisation point; no construct of the
        // preamble swallows the body
        // (an unclosed `\ExplSyntaxOn` changes the lexing of everything after it, as in
        // LaTeX: not an error folio can contain)
        let g = g.replace("\\ExplSyntaxOn", "");
        let t = body_text(&with_preamble(&g));
        for w in ["Alpha", "beta", "gamma", "Delta", "epsilon", "zeta"] {
            prop_assert!(t.contains(w), "{w} missing from {t:?}");
        }
    }
}
