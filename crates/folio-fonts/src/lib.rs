//! # folio-fonts
//!
//! Font programs for Folio's PDF writer (SPEC §8.2), written from the public format
//! specifications (ADR-0012):
//!
//! - [`mapfile`]: `pdftex.map` lines (the pdfTeX manual's map-file syntax), indexed by
//!   TFM name;
//! - [`enc`]: PostScript encoding vectors (`.enc`);
//! - [`type1`]: Type 1 fonts (Adobe's *Type 1 Font Format*): parsing, glyph subsetting
//!   with `seac` and `Subrs` dependencies, re-encryption;
//! - [`tounicode`]: `ToUnicode` `CMap`s from `glyphtounicode.tex` and the Adobe Glyph List
//!   rules (Adobe Technical Note #5014);
//! - [`pk`]: packed bitmap fonts (the PK format of `pktype.web`), drawn as Type 3 fonts.
//!
//! The crate does no file lookup and writes no PDF objects: `folio-pdf` finds the files
//! and turns these programs into font dictionaries.

pub mod enc;
pub mod mapfile;
pub mod pk;
pub mod tounicode;
pub mod type1;
