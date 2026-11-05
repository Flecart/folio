# ADR-0011: folio does not depend on slimtex
Status: accepted (2026-11-05). Supersedes ADR-0004.

**Context.** Until 0.1.0-alpha.1 folio used the sibling project slimtex, a Rust port of
pdfTeX (GPL, derived from pdfTeX's C and WEB sources), in four ways: `slimtex-kpse` for
file lookup, `slimtex-fonts` for font embedding (Type 1 subsets, map files, ToUnicode,
PK fonts, the map cache), `slimtex-images` for JPEG, PDF inclusion, interlaced PNGs and
the zlib-identical deflate, and the slimtex binary as the §9.3 fallback engine and the
conformance oracle. The user decided (2026-11-05) that folio must not depend on slimtex at
all, so that folio contains no code derived from pdfTeX's sources through it, which may
later allow a licence change (ADR-0003), and so that the build needs no private git
dependency.

**Decision.** Replace each use with clean-room code written from public specifications
(or permissively licensed crates), never by porting slimtex or pdfTeX:
- **Lookup:** `folio-data` implements kpathsea's documented behaviour itself (kpathsea
  manual: `texmf.cnf` syntax, variable and brace expansion, `!!` and `//`, `ls-R`, the
  format suffixes and path variables, PK resolutions, `mktexpk`). The system tree reads
  `texmf.cnf` directly; without one it asks `kpsewhich -var-value=TEXMF` once, lazily;
  without either it uses the standard roots (SPEC §8.1).
- **Fonts:** a new crate `folio-fonts` (ADR-0012): map and encoding files, Type 1 parsing
  and subsetting, ToUnicode, PK fonts. `folio-pdf` writes the font objects.
- **Images:** `folio-pdf` writes JPEG (`DCTDecode` pass-through), interlaced and 16-bit PNG,
  and PDF pages as Form XObjects through its own small PDF reader (ADR-0012). JBIG2 is
  rejected with a diagnostic; nothing in the corpus or the user's papers uses it. Flate
  is `miniz_oxide` (already a dependency).
- **Fallback engine:** an installed `pdflatex` (`pdftex` for plain TeX), when there is one
  (`--fallback=auto|never|pdflatex`, SPEC §9.3); otherwise warning `W0802` and the native
  compile.
- **Oracle:** the conformance harness and the tests compare with TeX Live's `pdflatex`
  only. History lines record `"oracle": "pdflatex"` and the pdfTeX version line.

**Equivalence check (2026-11-05).** Before the change, the slimtex-backed alpha.1 build's
output was captured for the 28 corpus documents, the 17 `tests/dist` documents and the
user's paper: PDFs, `pdftotext` text and word boxes, `pdffonts`, page renders and file
lookup traces. The slimtex-free build (same layout code) gives identical text, word
boxes, font lists (apart from subset tags and Type 3 `/Name`s) and pixel-identical pages
at 72 dpi for every document, and identical lookup traces. Byte identity with pdflatex is
not a goal (SPEC §0); compressed streams and subset tags differ.

**Consequences.**
- No git dependencies: `deny.toml` allows none, CI needs no token, `cargo fmt` cannot touch
  a sibling tree through a path dependency.
- The mmap'ed `ls-R` index and the persistent font-map cache of slimtex are gone
  (ADR-0005); `ls-R` and `pdftex.map` are indexed in memory once per run (shared by every
  `Search` of the run).
- The §9.3 fallback is TeX Live itself, so it needs a TeX Live installation, as before.
- slimtex stays a separate project; nothing in folio refers to it any more except the
  history in `tests/conformance/history.jsonl` and the ADRs.
