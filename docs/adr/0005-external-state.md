# ADR-0005: Unsafe code and on-disk state in dependencies
Status: accepted (2026-11-05); revised 2026-11-05 for ADR-0011 (no slimtex).

**Context.** The workspace forbids `unsafe`. Until ADR-0011 the slimtex crates used mmap
and `unsafe impl Sync` (an `ls-R` index and a font-map cache under
`$XDG_CACHE_HOME/slimtex`). `mktexpk` spawns a subprocess that writes into the TeX tree.

**Decision.**
- No dependency of folio uses `unsafe` for folio's own data: `folio-data` reads `ls-R` and
  `folio-pdf` reads `pdftex.map` into memory once per run (one shared index per run) and
  write nothing to disk. There is no persistent cache.
- Library defaults are hermetic: mktexpk is off. The CLI opts in.
- Tests never enable it. The one exception is a test that exercises it, and it must use a
  temporary tree.

**Implementation (2026-11-05).**
- `folio_layout::KpseResolver::new` finds existing files only. `.with_mktexpk()` opts in:
  the system tree then runs `mktexpk` (when it is on `PATH`) for a PK font that is still
  missing after the resolution tolerance (SPEC §8.1).
- `folio` (the CLI) opts in by default; `--hermetic` turns it off. (The font-map cache
  option `PdfOptions::font_map_cache` was removed with slimtex.)
- PK-based tests use installed PK files and go through `folio-testkit` when one is
  missing (a failure under `FOLIO_REQUIRE_TEXLIVE=1`).

**Why.** Shared mutable caches and subprocesses make tests flaky and order-dependent, especially when several runners or agents run in parallel.

**Amendment (2026-11-05, ADR-0013).** The CLI also opts in to on-demand *data packs*: it
downloads packs and indexes into `~/.cache/folio` (`$FOLIO_CACHE`), with `--offline` /
`FOLIO_OFFLINE=1` to turn fetching off and `FOLIO_PACKS=never` to turn the tier off.
`folio-data` only reads the index and the cache and records misses; it never downloads,
writes or spawns. Tests and gates that run the binary set `FOLIO_PACKS=never`.
