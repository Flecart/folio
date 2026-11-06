//! folio-diag: source files, spans and diagnostics for every folio stage (SPEC §10).
//!
//! - [`SourceMap`] owns the source files and maps byte offsets to lines and columns.
//! - [`Span`] is a `(file, start, end)` byte range (SPEC §2.6).
//! - [`Diagnostic`] carries a severity, a registered [`Code`] (all codes live in
//!   [`codes`]), a message, primary/secondary labels, notes and fix-it suggestions.
//! - [`DiagSink`] collects diagnostics; library code never prints.
//! - [`Renderer`] turns diagnostics into rustc-style text, optionally with ANSI colour.
//!
//! ```
//! use folio_diag::{codes, DiagSink, Diagnostic, Renderer, SourceMap, Span};
//! let mut sm = SourceMap::new();
//! let f = sm.add_file("a.tex", "x }").unwrap();
//! let mut sink = DiagSink::new();
//! sink.emit(Diagnostic::new(codes::UNMATCHED_CLOSE_BRACE, "unmatched `}`")
//!     .with_primary(Span::new(f, 2, 3), "this brace closes nothing"));
//! let text = Renderer::plain().render_all(sink.diagnostics(), &sm);
//! assert!(text.starts_with("error[E0101]: unmatched `}`"));
//! ```

pub mod codes;
mod diagnostic;
mod render;
mod sink;
mod source;
mod splice;

pub use codes::Code;
pub use diagnostic::{Diagnostic, Label, Severity, Suggestion};
pub use render::{ColorChoice, Renderer};
pub use sink::DiagSink;
pub use source::{AddFileError, FileId, LineCol, SourceFile, SourceMap, Span};
pub use splice::{Origin, Segment, SpliceMap};
