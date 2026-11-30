# The project goal: definition of done

folio's goal is **good visual fidelity on the test documents, and good package
management**. This file makes that measurable: six gates, each computed from the existing
tools by `cargo xtask goal` (`xtask/src/goal.rs`), which prints a table of
gate | criterion | value | PASS/FAIL/BLOCKED | what is failing, and an overall line.
The goal is reached when every gate passes; BLOCKED (waiting on the maintainer) and
"not measured" (no data on this machine) are not failures, but the overall verdict then
reads "PASS (incomplete)".

```sh
cargo xtask goal                 # cached measurements where fresh (~1 min when cached)
cargo xtask goal --refresh       # recompute difftest, papers, fallback, package checks
cargo xtask goal --corpus        # also rerun the corpus (corpus all run + report; ~1 h)
cargo xtask goal --json          # for machines; --only G2,G3 for a subset
```

This file is maintained by hand. Change a threshold in the table below and the command
follows; change a gate's *definition* here and in `goal.rs` together.

## Gates

**G1: the maintainer's papers.** For each paper: the page count equals pdflatex's and the
paragraph line-break agreement (`conform/parbreak.rs`: paragraphs whose lines break at
the same words, of the paragraphs matched between the two PDFs) is at least
`g1_parbreak_min`. The papers are private, so they are listed in a per-machine config
outside the repo: `$FOLIO_PAPERS`, else `~/.config/folio/papers.toml`:

```toml
root = "/path/to/papers"        # folio and pdflatex run from here
[[paper]]
name = "conf26"                 # a label; it appears in the output, never paper text
dir = "conf26"                  # on TEXINPUTS/BIBINPUTS/BSTINPUTS as .:<dir>:
main = "main.tex"               # relative to dir
ref = "/path/to/refs/conf26/main.pdf"   # the pdflatex reference; its .log must be error-free
# pdflatex_secs = 12.4          # optional; else one pdflatex run is measured and cached
```

The command builds folio, compiles each paper with `--fallback=never` (`FOLIO_PACKS=never`)
into `$CARGO_TARGET_DIR/goal/papers/<name>/`, and runs the `corpus compare` metrics on it.
A reference whose log has TeX errors fails the paper ("fix the reference"). Without a
config the gate is *not measured*. Never commit the config or anything it produces.

**G2: features (difftest).** For each `cargo xtask difftest` area (`g2_areas`, `all` =
every area the generator has: floats, vspace, chapters, paragraphs, and math once it
exists), `g2_n` documents from seed `g2_seed` (fixed, so runs compare): at most
`g2_max_mismatch_pct` percent of the documents whose reference compiled mismatch (or
fail in folio). The failing column names the top mismatch classes and example seeds:
`cargo xtask difftest AREA --seeds S --reduce` takes it from there.

**G3: the supported corpus.** From `target/corpus/results.json` (`cargo xtask corpus all
run` + `report`, or `goal --corpus`; `--results FILE` for another): the documents whose
reference built without TeX errors and that have no `W0114` (folio claims the class).
At least `g3_within1_min_pct` percent of them have a page count within ±1 of pdflatex's,
and at most `g3_max_outlier_docs` have a *visual outlier*:

- **Visual outlier** (a gross difference, not drift noise): a page with a `SHAPE` flag
  of at least `g3_shape_cells` differing 16×16-px blocks at 50 dpi (about a tenth of a
  letter page: a figure, box or table drawn differently or missing); or a page with a
  `COLOR` flag whose coloured area on one side is below `g3_color_ratio` of the other's,
  the larger at least `g3_color_px` pixels (a coloured block missing or added), unless a
  page within two pages has the opposite flag with at least half that area (the block
  only moved with the page drift, which the ±1 criterion and the jump already count); or a
  first-divergence *jump* (`conform/diverge.rs`) of at least `g3_jump_pages` pages (a
  lost or added block).

The failing column lists the documents outside ±1 (largest difference first), then the
outlier documents with their outlier pages.

- **Blocked offenders.** A document whose offence (outside ±1, or its outliers) waits on
  a maintainer decision in HUMAN.md, or is an accepted deviation (spec/DEVIATIONS.md),
  is listed in the table below with what blocks it. Its offence is reported as
  `blocked: ..`, not failing: the gate is PASS when it passes counting the blocked
  offences as failures too, BLOCKED when it passes only with them counted as passing,
  and FAIL otherwise. List a document only when that one cause explains its offence;
  remove it when the decision is taken.

<!-- goal:g3-blocked -->
| document | blocked by |
|---|---|
| `books/open-logic-complete` | HUMAN.md "File inclusion at expansion time? (D-038)": the body is `\subfile`d by an xparse macro |
| `beamer/thesis-defense-1610` | HUMAN.md "TikZ: pgfplots": the coloured plots are pgfplots `axis` environments |
| `beamer/metropolis-demo` | HUMAN.md "TikZ: pgfplots": the p24 bar chart is a pgfplots `axis` (the p19 TikZ figure is drawn since round 3) |
| `arxiv/2510.15476v6` | HUMAN.md "TikZ: forest trees": the three taxonomy figures are `forest` trees (p4); the later figure (p9) moves with them |
| `books/classicthesis` | HUMAN.md "classicthesis: native module?": `classicthesis.sty` exceeds the package expansion limits as a whole and is dropped (chapter/part layout, spacing, fonts); its biblatex bibliography has no `.bbl` (HUMAN.md biber item) |
<!-- /goal:g3-blocked -->

**G4: unsupported documents.** Every corpus document with `W0114` (a class folio has no
module for, or whose class code ran only in part) compiled with `folio --fallback=auto`
in a scratch copy: folio says it hands the document to pdflatex (SPEC §9.3), exits 0, and
the PDF has the reference's page count. Lists the documents that do not.

**G5: package management.** Computed checks, all must pass: (1) every native package is
a registry module (`packages::tests` in folio-doc: modules match the manifest, no
module shadows a kernel name, signatures generated); (2) `cargo xtask new-package` works:
run in a scratch copy of the tree, the scaffolded package builds and passes the registry
tests; (3) `cargo xtask ci-deps` passes (skipped without dpkg); (4) the data-pack tests
pass (`xtask` `dist::packs`, `folio-packs`, `folio-cli --test packs`). The unchecked items
of HUMAN.md's "Publishing and keys" section (the maintainer's private queue, `private/HUMAN.md`) are listed as *blocked on the maintainer*:
with every check passing the gate is BLOCKED, not FAIL, until they are done.

**G6: engineering.** The latest completed GitHub Actions `ci.yml` run on `main` succeeded
(`gh run list`; skipped without `gh`), and folio is at least `g6_speedup_min` times faster
than *one* pdflatex run (the corpus's steady-state `pdflatex.run_secs`; for papers the
config's `pdflatex_secs` or a measured run) on every compared corpus document and
paper. Peak RSS is reported (geometric mean of folio/pdflatex and the largest), not
gated. Lists the documents under the speed bar, slowest first.

*Maintainer decision (2026-11-14):* speed work is paused with G6 at 92/99 documents ≥ 5×
(geomean 11.7×). The remaining documents sit at 3.8–4.97×, inside this machine's
run-to-run noise (CPU turbo off, ±20–50%), and are accepted as met within noise; the
gate keeps reporting them. Levers left, for when speed work resumes: macro bodies parsed
twice (text and math), verbatim lines through the full line breaker, copies of large
figure streams (ROADMAP "Next").

*How the times are measured.* Each time is the **minimum of 3 runs** (`corpus run
--timing-runs N`; the papers use the same count) of folio and of pdflatex, and **no two
timed runs overlap**: the corpus's `-j` workers take a lock around every timed run, so
the parallel jobs only overlap the untimed work (references, page comparisons). folio
is multithreaded (ls-R preloading, Type 1 parsing, stream compression), and a
concurrent compile takes its cores and the package's turbo headroom: on the
20-thread maintainer machine, `-j 4` with unserialised single runs measured small
documents up to 1.6× slower than a quiet run (2608.07578v4 0.85 s vs 0.35 s, pdflatex
moving far less), which made the ratio depend on the scheduler, not on folio. The
minimum filters the remaining noise (page cache, frequency ramp-up) in both directions
alike. Both engines are measured warm: pdflatex in its finished reference directory (its
`.aux` and format in the page cache), folio with its derived-data cache (SPEC §8.1) filled
by the first run, as pdflatex's format is built once.

*Pinning.* On a hybrid CPU (Linux's `/sys/devices/cpu_core/cpus` exists) every timed run
of both engines is pinned to the performance cores with `taskset -c` (`perf::Meter::
pinned`): unpinned, the scheduler sometimes starts a run on an efficiency core, which
on the maintainer machine (i7-1280P: P-cores 0–11, E-cores 12–19) is about 1.6× slower.
Pinning does not make single runs reproducible there: with turbo off and the
energy-performance preference at `power`, a short run spends much of its time while
the core's frequency ramps up, so equal binaries still differ by up to 2× between single
runs (folio 0.36–0.77 s on one paper); the minimum of the runs is what is compared, and
two binaries are compared interleaved (A, B, A, B, ...), minimum of N each.

## Thresholds

<!-- goal:thresholds -->
| key | value | meaning |
|---|---|---|
| `g1_parbreak_min` | 97 | G1: minimum paragraph line-break agreement per paper, percent |
| `g2_areas` | all | G2: difftest areas (comma list, or `all`) |
| `g2_n` | 300 | G2: documents per area |
| `g2_seed` | 0 | G2: first seed |
| `g2_max_mismatch_pct` | 2 | G2: maximum mismatching documents per area, percent |
| `g3_within1_min_pct` | 90 | G3: minimum supported documents with pages within ±1, percent |
| `g3_max_outlier_docs` | 0 | G3: maximum supported documents with a visual outlier |
| `g3_shape_cells` | 100 | G3: SHAPE blocks on one page that make an outlier |
| `g3_color_px` | 2000 | G3: coloured pixels (larger side) for a COLOR outlier |
| `g3_color_ratio` | 0.1 | G3: smaller/larger coloured area below this is a COLOR outlier |
| `g3_jump_pages` | 1.0 | G3: first-divergence jump (pages) that makes an outlier |
| `g6_speedup_min` | 5 | G6: minimum speed-up over one pdflatex run, every document |
<!-- /goal:thresholds -->

## Caching and cost

Measurements are cached in `$CARGO_TARGET_DIR/goal/cache.json`: G1, G2 and G4 by the
folio binary (a rebuild invalidates them; G1 also by the reference PDF), G5 by the source
tree (HEAD plus the uncommitted diff); `goal.rs::MEASURE_VERSION` is bumped when a
measurement changes. `--refresh` recomputes all of them. G3 and the corpus half of G6
read `results.json` as it is (its timestamp is in the G3 value); `--corpus` reruns it.
The difftest pdflatex references are cached by `cargo xtask difftest`
(`$FOLIO_DIFFTEST_CACHE`), so a G2 refresh costs only the folio compiles.
