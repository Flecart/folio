# ADR-0003: License
Status: accepted (2026-11-05)

folio is **GPL-2.0-or-later**.

Until 0.1.0-alpha.1 this was forced: folio linked `slimtex-fonts` and `slimtex-images`,
ports of GPL pdfTeX code. Since ADR-0011 folio has no slimtex dependency; lookup, fonts and
images are clean-room code written from specifications. The licence stays GPL for now,
because some folio code still follows GPL sources (the 2026-11-05 provenance audit):
`folio-layout/src/microtype.rs` (a port of pdftex.web's protrusion and expansion
routines), the font-expansion helpers in `folio-layout/src/font.rs`, and the VF reader in
`folio-layout/src/vf.rs` and `folio-pdf/src/content.rs` (pdfTeX's `do_vf`). Code derived
from tex.web and bibtex.web is under Knuth's terms (redistribution allowed, modified
versions must not be called TeX/BibTeX), which permit a permissive licence with
attribution. Before a relicence: rewrite those GPL-derived parts from documentation
(`vftype.web`, the pdfTeX manual), settle the status of `bibtex.ch` (web2c, followed by
`folio-bib/src/names.rs`), and add the attribution notices. Record the change here.
