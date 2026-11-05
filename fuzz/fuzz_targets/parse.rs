//! Fuzz target: the parser (SPEC §3) never panics and always returns an AST plus
//! diagnostics, even for unbalanced braces or mismatched `\begin`/`\end`.
//!
//! Expected API (wire up when folio-syntax lands, then drop the `wired` cfg):
//!     folio_syntax::parse(&str) -> (Ast, Vec<Diagnostic>)
//! (or `parse(&tokens)`; adapt the call).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    #[cfg(feature = "wired")]
    {
        let _parsed = folio_syntax::parse(src);
        // TODO(wire): once a pretty-printer exists, check parse → print → parse
        // round-trips (ENGINEERING.md, property tests).
    }
    #[cfg(not(feature = "wired"))]
    let _ = src;
});
