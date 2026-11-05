//! Fuzz target: the whole pipeline (SPEC §1) never panics: lex → parse → expand →
//! resolve → layout → PDF. Malformed input must only ever produce diagnostics.
//!
//! Today the syntax stages exist (P1). Add the later stages as they land:
//!     // P3: let doc = folio_doc::resolve(doc);            (SPEC §7)
//!     // P2: let pages = folio_layout::layout(&doc, &cfg); (SPEC §6)
//!     //     let _pdf = folio_pdf::write(&pages);          (SPEC §8)
//! Keep inputs small (`-max_len=4096`) so layout doesn't dominate the run time.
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
    let _ = folio_syntax::print(&expanded.ast, false);
});
