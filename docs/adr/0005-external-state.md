# ADR-0005: Unsafe code and on-disk state in dependencies
Status: accepted (2026-11-05)

**Context.** The workspace forbids `unsafe`. slimtex-kpse (its ls-R database) and slimtex-fonts (its map cache) use mmap and `unsafe impl Sync`. The fonts map cache writes to `$XDG_CACHE_HOME/slimtex`. `KpseResolver::new` enables mktexpk, which spawns a subprocess that writes into the TeX tree.

**Decision.**
- The mmap `unsafe` is accepted *in slimtex only*. It is confined to its `db.rs` and `mapcache.rs`, and read-only after creation. folio's own crates stay `forbid(unsafe_code)`.
- Library defaults are hermetic: the map cache is off and mktexpk is off. The CLI opts in to both.
- Tests never enable either. The one exception is a test that exercises them, and it must use a temporary cache directory.

**Implementation (2026-11-05).**
- `folio_layout::KpseResolver::new` finds existing files only. `.with_mktexpk()` opts in
  (it sets slimtex-kpse's `MakeTex::RunScripts` and enables the PK program).
- `folio_pdf::PdfOptions::font_map_cache` defaults to `false`;
  `folio_doc::write_pdf_with` lets a caller pass options with it turned on.
- `folio` (the CLI) opts in to both by default; `--hermetic` turns both off.
- PK-based tests use installed PK files and go through `folio-testkit` when one is
  missing (a failure under `FOLIO_REQUIRE_TEXLIVE=1`).

**Why.** Shared mutable caches and subprocesses make tests flaky and order-dependent, especially when several runners or agents run in parallel.
