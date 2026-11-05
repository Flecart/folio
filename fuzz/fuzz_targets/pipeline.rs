//! Fuzz target: the whole pipeline (SPEC §1) never panics: lex → parse → expand →
//! document tree (§5) → resolve + layout (§6, §7) → PDF (§8). Malformed input must only
//! ever produce diagnostics. Keep inputs small (`-max_len=4096`) so layout doesn't
//! dominate the run time.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut sm = folio_diag::SourceMap::new();
    let (Some(id), _) = folio_syntax::load_source(&mut sm, "fuzz.tex", data) else {
        return;
    };
    let (ast, _) = folio_syntax::parse(&sm, id);
    let mut sink = folio_diag::DiagSink::new();
    let expanded = folio_syntax::expand(&ast, &mut sink);
    let len = sm.file(id).text().len() as u32;
    expanded.ast.walk(expanded.ast.root, |n| {
        assert!(expanded.ast.span(n).end <= len);
    });
    let doc = folio_doc::build(&expanded.ast, folio_doc::BuildOptions::default(), &mut sink);
    let kpse = folio_layout::KpseResolver::new("pdflatex");
    let resolved = folio_doc::fixpoint(&doc, &expanded.ast, &kpse, &Default::default());
    let _ = folio_doc::write_pdf(&doc, &resolved, &kpse);
});
