//! Fuzz target: the whole pipeline (SPEC §1) never panics: lex → parse → expand →
//! resolve → layout → PDF. Malformed input must only ever produce diagnostics.
//!
//! Today only the syntax stages exist. Wire up as stages land (then drop the `wired` cfg):
//!     let parsed = folio_syntax::parse(src);
//!     // P1: let doc = folio_syntax::expand(&parsed);      (SPEC §4)
//!     // P3: let doc = folio_doc::resolve(doc);            (SPEC §7)
//!     // P2: let pages = folio_layout::layout(&doc, &cfg); (SPEC §6)
//!     //     let _pdf = folio_pdf::write(&pages);          (SPEC §8)
//! Add the crates to fuzz/Cargo.toml as they become dependencies. Keep inputs small
//! (`-max_len=4096`) so layout doesn't dominate the run time.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    #[cfg(feature = "wired")]
    {
        let _parsed = folio_syntax::parse(src);
    }
    #[cfg(not(feature = "wired"))]
    let _ = src;
});
