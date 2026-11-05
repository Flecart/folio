//! # folio-doc
//!
//! The document stage of folio (SPEC §5 and §7) and the driver of layout (§6):
//!
//! 1. [`build::build`] turns the expanded AST of `folio-syntax` into the typed
//!    [`tree::Document`] (§5): classes and packages ([`class`], [`packages`]), counters
//!    ([`counters`], §5.4), labels (§5.5), the TOC/LOF/LOT, lists, floats, tables.
//! 2. [`resolve::fixpoint`] lays the document out with [`typeset::Engine`] until the
//!    page-dependent values (page references, TOC page numbers) are stable (§7).
//!    The engine selects fonts through NFSS ([`nfss`], [`encoding`], §5.3), breaks
//!    paragraphs and pages with `folio-layout`, and places floats as `spec/floats.md`
//!    specifies ([`typeset::pages`]).
//! 3. [`write_pdf`] writes the pages with `folio-pdf` (§8).
//!
//! ```no_run
//! use folio_diag::{DiagSink, SourceMap};
//! let mut sm = SourceMap::new();
//! let src = "\\documentclass{article}\\begin{document}Hello\\end{document}";
//! let f = sm.add_file("a.tex", src).unwrap();
//! let (ast, _) = folio_syntax::parse(&sm, f);
//! let mut sink = DiagSink::new();
//! let ex = folio_syntax::expand(&ast, &mut sink);
//! let doc = folio_doc::build::build(&ex.ast, Default::default(), &mut sink);
//! let kpse = folio_layout::KpseResolver::new("pdflatex");
//! let r = folio_doc::resolve::fixpoint(&doc, &ex.ast, &kpse, &Default::default());
//! let pdf = folio_doc::write_pdf(&doc, &r, &kpse).unwrap();
//! assert!(pdf.starts_with(b"%PDF"));
//! ```

#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::needless_pass_by_value,
    clippy::match_same_arms,
    clippy::struct_excessive_bools,
    clippy::fn_params_excessive_bools
)]

pub mod build;
pub mod class;
pub mod counters;
pub mod dims;
pub mod encoding;
pub mod math;
pub mod nfss;
pub mod packages;
pub mod resolve;
pub mod tree;
pub mod typeset;

pub use build::{build, BuildOptions};
pub use resolve::{fixpoint, Resolved};
pub use tree::Document;
pub use typeset::LayoutOptions;

/// Writes the resolved document as PDF (SPEC §8): fonts, images, bookmarks and the
/// hyperref document information.
pub fn write_pdf(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
) -> Result<Vec<u8>, folio_pdf::PdfError> {
    let mut opts = folio_pdf::PdfOptions::from_env();
    let info = &doc.settings.pdf_info;
    opts.info.title = info.get("pdftitle").cloned();
    opts.info.author = info.get("pdfauthor").cloned();
    opts.info.subject = info.get("pdfsubject").cloned();
    opts.info.keywords = info.get("pdfkeywords").cloned();
    opts.outlines.clone_from(&r.laid.outlines);
    folio_pdf::write_pdf(&r.laid.pages, &r.laid.fonts, &r.laid.images, files, &opts)
}
