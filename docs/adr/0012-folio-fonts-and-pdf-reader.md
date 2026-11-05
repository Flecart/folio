# ADR-0012: A font crate and an own PDF reader
Status: accepted (2026-11-05)

**Context.** Removing slimtex (ADR-0011) needs Type 1 subsetting, map/encoding parsing,
ToUnicode CMaps, PK fonts and, for `\includegraphics` of PDF files, a PDF reader that can
copy a page and its resources. These are written from the public specifications: Adobe's
*Type 1 Font Format* and Technical Notes #5014 (CMap) and #5015, ISO 32000-1 (fonts,
ToUnicode, Form XObjects, images, cross-reference streams, object streams, filters), the
PNG specification, JPEG/JFIF markers, the pdfTeX manual's map-file syntax, the dvips
`.enc` format, and `pktype.web`'s description of the PK format.

**Decision.**
1. **`folio-fonts`** is a new crate, not a module of `folio-pdf`. It is pure: it parses
   and produces font programs (bytes in, bytes out) and does no lookup and no PDF object
   writing. `folio-pdf` (`fonts.rs`) finds the files and writes the font dictionaries,
   descriptors, encodings, CMaps and Type 3 glyph procedures. Reasons: the font code can be
   tested and fuzzed on its own, it is the part most likely to be reused (an OpenType
   back end will sit next to it), and the PDF writer stays about layout-IR output.
2. **The PDF reader is folio's own** (`folio-pdf/src/pdfread.rs`, ~1300 lines with
   tests), not `lopdf`. Inclusion needs only a small, read-only part of PDF: the object
   syntax, classic and stream cross-references (with `/Prev` and hybrid files), object
   streams, five standard filters, the page tree and a deep copy with renumbering. lopdf
   would bring about 15 transitive crates (a parser combinator library, date/time,
   encoding tables, crypto for encryption) for that, more than the code it replaces, and
   its MSRV follows recent Rust. `pdf-writer` writes only. Encrypted PDFs are rejected
   (pdflatex cannot include them without a password either).
3. **No new third-party dependencies.** Flate is `miniz_oxide`, already used for PNGs
   (MIT/Zlib/Apache-2.0; recorded in `deny.toml` via its licence). TrueType/OpenType
   embedding is not implemented: no corpus document, test or the user's paper uses a
   TrueType map entry, so `ttf-parser` is not needed yet.

**Validation.** Every Type 1 font of the local TeX Live (7524 `.pfb` files) parses, and a
subset of each re-parses with the kept glyphs. The corpus, `tests/dist` and the paper are
pixel-identical to the slimtex-backed output (ADR-0011); the embedded font bytes are
within a few percent of pdfTeX's (smaller for cm-super, whose unused `Subrs` are dropped).

**Rejected.** Porting slimtex's `fonts`/`images` crates (the point of ADR-0011 is not
to); `lopdf` (above); byte-identical zlib streams (not needed: SPEC §0).
