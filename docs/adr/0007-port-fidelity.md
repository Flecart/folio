# ADR-0007: Faithful port vs idiomatic rewrite
Status: accepted (2026-11-05)

Each component that mirrors an existing program records which approach it takes and which source revision it follows.

| Component | Approach | Source |
|---|---|---|
| folio-bib | Faithful port, including quirks | bibtex.web 0.99d + TeX Live `bibtex.ch` (TL2023) |
| folio-math engine | Faithful to Appendix G | tex.web §719–767 (+ eTeX `\middle`) |
| folio-math builder | Hand translation of the LaTeX macros | fontmath.ltx, amsmath.sty, amssymb.sty (TL2023 versions) |
| folio-layout line breaking | Same algorithm and results; delta nodes replaced by prefix sums | tex.web §813–890 |
| folio-layout VF | Follows pdfTeX `do_vf` (GPL-derived; ADR-0003) | pdftex.web 1.40.25 |
| folio-layout microtype | Port of pdfTeX's protrusion/expansion (GPL-derived; ADR-0003) | pdftex.web 1.40.25 |
| folio-data lookup | Clean-room reimplementation of documented behaviour (ADR-0011) | kpathsea manual (texmf.cnf, ls-R, path expansion, PK glyph lookup) |
| folio-fonts | Clean-room, from the format specifications (ADR-0012) | Adobe Type 1 spec, TN #5014, Glyph List spec; pdfTeX manual (map files); pktype.web (PK format) |
| folio-pdf images and PDF inclusion | Clean-room, from the format specifications (ADR-0012) | PNG spec, JPEG T.81/JFIF, ISO 32000-1 §7–§8 |

A *clean-room* component is written from the cited documents and from black-box
observation of pdfTeX's output only; it never reads pdfTeX's, kpathsea's or slimtex's code.

**Rules.**
- New port code cites its source (`// bibtex.web §NNN`, `// amsmath.sty \genfrac`).
- Old code gains citations when it is touched.
- Oracle data records the generator version (TeX Live, pdfTeX, bibtex) in its header.
- Inputs the oracle depends on are vendored when their licence permits (e.g. the `.bst` files), so that a TeX Live upgrade cannot change test results.

**Why.** A faithful port can only be maintained if each piece can be checked against its source. Without citations, every later fix turns into an archaeology project.
