//! folio-syntax: lexer (SPEC §2), parser and AST (§3), macro expander (§4).
//!
//! # Entry points
//!
//! - [`load_source`]: validate UTF-8 (§2.1) and register a file in a [`SourceMap`].
//! - [`lex`]: tokenize a string (§2).
//! - [`parse`] / [`parse_with`]: parse a file into an [`Ast`] (§3).
//! - [`expand`] / [`expand_with`]: expand macros into the expanded [`Ast`] (§4).
//! - [`print()`]: pretty-print an AST back to LaTeX.
//!
//! ```
//! use folio_diag::{DiagSink, SourceMap};
//! let mut sm = SourceMap::new();
//! let f = sm.add_file("a.tex", r"\newcommand{\hi}[1]{Hello #1!}\hi{world}").unwrap();
//! let (ast, diags) = folio_syntax::parse(&sm, f);
//! assert!(diags.is_empty());
//! let mut sink = DiagSink::new();
//! let ex = folio_syntax::expand(&ast, &mut sink);
//! assert!(!ex.needs_fallback);
//! assert_eq!(folio_syntax::print(&ex.ast, false).ends_with("Hello world!"), true);
//! ```

// Parsers and tree walkers naturally bind `c`, `s`, `t`, `n` side by side; renaming them
// does not make the code clearer.
#![allow(clippy::similar_names, clippy::many_single_char_names)]

pub mod ast;
mod expand;
pub mod lexer;
pub mod manifest;
mod parser;
mod printer;
pub mod signature;
pub mod sigtable;

pub use ast::{Ast, Node, NodeId, NodeKind, Sym};
pub use expand::{
    expand, expand_snippet, expand_with, DocumentClass, ExpandOptions, Expansion, FileOracle,
};
pub use lexer::{tokenize, LexConfig, Lexer, Token, TokenKind};
pub use parser::{parse, parse_with, ParseOptions, MAX_NESTING};
pub use printer::{print, print_nodes};
pub use signature::Signature;
pub use sigtable::SignatureTable;

use folio_diag::{codes, Diagnostic, FileId, SourceMap, Span};

/// Tokenizes `src` with the default configuration (SPEC §2). Never panics.
pub fn lex(src: &str) -> Vec<Token<'_>> {
    tokenize(src, LexConfig::default())
}

/// Parses a string as a file named `input.tex` (convenience for tests and fuzzing).
pub fn parse_str(src: &str) -> (SourceMap, Ast, Vec<Diagnostic>) {
    let mut sm = SourceMap::new();
    let Ok(f) = sm.add_file("input.tex", src) else {
        return (sm, Ast::new(FileId(0)), Vec::new());
    };
    let (ast, diags) = parse(&sm, f);
    (sm, ast, diags)
}

/// Registers a file from raw bytes, validating UTF-8 (SPEC §2.1).
///
/// Each invalid byte is replaced by `?` (so byte offsets stay unchanged) and reported
/// with its offset as `E0001`. At most 20 invalid sequences are reported individually.
/// Files over 4 GiB are rejected with a fatal `E0002`.
pub fn load_source(
    sources: &mut SourceMap,
    name: &str,
    bytes: &[u8],
) -> (Option<FileId>, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let mut text = String::with_capacity(bytes.len());
    let mut bad: Vec<(usize, usize)> = Vec::new();
    let mut rest = bytes;
    let mut offset = 0usize;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                text.push_str(s);
                break;
            }
            Err(e) => {
                let good = e.valid_up_to();
                // valid prefix: checked above
                text.push_str(std::str::from_utf8(&rest[..good]).unwrap_or_default());
                let n = e.error_len().unwrap_or(rest.len() - good).max(1);
                bad.push((offset + good, n));
                for _ in 0..n {
                    text.push('?');
                }
                offset += good + n;
                rest = &rest[good + n..];
            }
        }
    }
    let id = match sources.add_file(name, text) {
        Ok(id) => id,
        Err(e) => {
            diags.push(Diagnostic::new(
                codes::FILE_TOO_LARGE,
                format!("`{name}`: {e}"),
            ));
            return (None, diags);
        }
    };
    for (i, &(off, n)) in bad.iter().enumerate() {
        if i == 20 {
            diags.push(
                Diagnostic::new(
                    codes::INVALID_UTF8,
                    format!("{} more invalid UTF-8 sequences", bad.len() - 20),
                )
                .with_primary(Span::new(id, off as u32, (off + n) as u32), "first of them"),
            );
            break;
        }
        diags.push(
            Diagnostic::new(
                codes::INVALID_UTF8,
                format!("invalid UTF-8 at byte offset {off}"),
            )
            .with_primary(
                Span::new(id, off as u32, (off + n) as u32),
                "replaced by `?`",
            )
            .with_note("folio sources must be UTF-8 (SPEC §2.1)"),
        );
    }
    (Some(id), diags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s2_1_invalid_utf8_reported_with_offset() {
        let mut sm = SourceMap::new();
        let (id, d) = load_source(&mut sm, "a.tex", b"ab\xffc\xe2\x82");
        let id = id.expect("loaded");
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].code, codes::INVALID_UTF8);
        assert_eq!(d[0].primary_span().map(|s| s.start), Some(2));
        assert_eq!(sm.file(id).text(), "ab?c??");
        let (_, d) = load_source(&mut sm, "b.tex", "é".as_bytes());
        assert!(d.is_empty());
    }
}
