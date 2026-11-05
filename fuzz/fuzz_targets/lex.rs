//! Fuzz target: the lexer (SPEC §2) never panics, on any byte input.
//!
//! Bytes go through `folio_syntax::load_source` first, which validates UTF-8 and reports
//! invalid bytes with their offset (SPEC §2.1) while keeping offsets unchanged.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut sm = folio_diag::SourceMap::new();
    let (Some(id), _diags) = folio_syntax::load_source(&mut sm, "fuzz.tex", data) else {
        return;
    };
    let src = sm.file(id).text();
    assert_eq!(src.len(), data.len(), "UTF-8 repair must keep byte offsets");
    let mut prev = 0u32;
    for t in folio_syntax::lex(src) {
        // SPEC §2.6: spans are in bounds, ordered, and on char boundaries
        assert!(t.start >= prev && t.start <= t.end && t.end as usize <= src.len());
        assert!(src.is_char_boundary(t.start as usize) && src.is_char_boundary(t.end as usize));
        prev = t.end;
    }
});
