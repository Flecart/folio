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
    clippy::fn_params_excessive_bools,
    // layout code indexes parallel per-column arrays and mirrors TeX's loops
    clippy::needless_range_loop,
    clippy::assigning_clones,
    clippy::bool_to_int_with_if,
    clippy::unused_self,
    clippy::default_trait_access,
    clippy::format_push_string,
    clippy::items_after_statements,
    clippy::struct_field_names
)]

pub mod bib;
mod biblatex;
pub mod build;
pub mod class;
pub mod classes;
pub mod color;
mod color_names;
pub mod counters;
pub mod dims;
pub mod encoding;
pub mod inputs;
pub mod keyval;
pub mod language;
pub mod math;
pub mod microtype;
pub mod nfss;
pub mod origin;
pub mod packages;
pub mod paths;
pub mod resolve;
pub mod support;
pub mod testing;
pub mod tree;
pub mod typeset;

pub use build::{build, BuildOptions, IndexStyle};
pub use inputs::{has_inputs, inline_inputs, inline_inputs_job, inline_inputs_mapped};
pub use origin::OriginMap;
pub use paths::SearchDirs;
pub use resolve::{fixpoint, Resolved};
pub use tree::Document;
pub use typeset::LayoutOptions;

/// Writes the resolved document as PDF (SPEC §8): fonts, images, bookmarks and the
/// hyperref document information.
/// The text of a source file (SPEC §2.1): UTF-8, or, when the bytes are not valid UTF-8,
/// an 8-bit file read as ISO 8859-1 (what `\usepackage[latin1]{inputenc}` documents and
/// their `\input` files are; beamer's own examples are).
pub fn decode_source(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(t) => std::borrow::Cow::Borrowed(t),
        Err(_) => std::borrow::Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect()),
    }
}

pub fn write_pdf(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
) -> Result<Vec<u8>, folio_pdf::PdfError> {
    write_pdf_with(doc, r, files, folio_pdf::PdfOptions::from_env())
}

/// [`write_pdf`] starting from the caller's `opts` (e.g. with a creation date); the
/// document's info, outlines and link style are filled in.
pub fn write_pdf_with(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
    opts: folio_pdf::PdfOptions,
) -> Result<Vec<u8>, folio_pdf::PdfError> {
    let opts = pdf_options(doc, r, opts);
    folio_pdf::write_pdf(&r.laid.pages, &r.laid.fonts, &r.laid.images, files, &opts)
}

/// [`write_pdf_with`], also returning the `SyncTeX` boxes of every page (SPEC §9.4); the
/// PDF is the same byte for byte.
pub fn write_pdf_synced(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
    opts: folio_pdf::PdfOptions,
) -> Result<(Vec<u8>, Vec<folio_pdf::synctex::SyncPage>), folio_pdf::PdfError> {
    let opts = pdf_options(doc, r, opts);
    folio_pdf::write_pdf_synced(&r.laid.pages, &r.laid.fonts, &r.laid.images, files, &opts)
}

/// `opts` with the document's info, outlines and link style filled in.
fn pdf_options(
    doc: &Document,
    r: &Resolved,
    mut opts: folio_pdf::PdfOptions,
) -> folio_pdf::PdfOptions {
    let info = &doc.settings.pdf_info;
    opts.info.title = info.get("pdftitle").cloned();
    opts.info.author = info.get("pdfauthor").cloned();
    opts.info.subject = info.get("pdfsubject").cloned();
    opts.info.keywords = info.get("pdfkeywords").cloned();
    opts.outlines.clone_from(&r.laid.outlines);
    opts.link_borders = typeset::link_borders(&doc.settings);
    opts.dest_names = typeset::dest_names(doc);
    opts.link_dests.clone_from(&r.link_dests);
    opts
}
