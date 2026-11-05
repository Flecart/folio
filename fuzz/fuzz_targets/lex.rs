//! Fuzz target: the lexer (SPEC §2) never panics, on any byte input.
//!
//! Expected API (wire up when folio-syntax lands, then drop the `wired` cfg):
//!     folio_syntax::lex(&str) -> tokens (+ diagnostics)
//! Invalid UTF-8 must be a diagnostic with a byte offset (SPEC §2.1); once the lexer takes
//! bytes (`lex_bytes(&[u8])` or similar), feed `data` directly instead of `from_utf8`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    #[cfg(feature = "wired")]
    {
        let _tokens = folio_syntax::lex(src);
        // TODO(wire): assert every token span is in bounds and on a char boundary
        // (SPEC §2.6), e.g. `assert!(src.get(t.span.start..t.span.end).is_some())`.
    }
    #[cfg(not(feature = "wired"))]
    let _ = src;
});
