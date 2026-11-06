# Conformance suite (SPEC §9.2)

```sh
cargo xtask conform                 # whole corpus; appends to history.jsonl
cargo xtask conform 04 22_report    # subset by name prefix (history not recorded)
cargo xtask conform --self-test     # oracle vs itself: must grade every doc A
cargo xtask conform -v              # per-check details
```

Options: `--oracle BIN`, `--cand BIN` (default `target/release/folio`, built first
unless `--no-build`), `-j N`, `--no-stress`, `--no-visual`, `--text-threshold R`
(default 0.98), `--ssim S` (default 0.95), `--timeout SECS` (default 300),
`--refresh-oracle`, `--record`/`--no-record`, `--deny-regressions`, `--perf-runs N`
(default 3, 0 disables the perf phase), `--perf-only` (perf phase only, no grades),
`--visual` (print the per-page visual-difference flags), `--sbs DIR` (write side-by-side
PNGs, reference left, of every flagged page).

Implementation: `xtask/src/conform/` (`mod.rs` runs the engines, caches and reports;
`metrics.rs` holds the checks as pure, unit-tested functions; `vdiff.rs` the visual flags).

## Pipeline per document

1. **Oracle.** TeX Live's `pdflatex` (`pdftex` for `fmt=pdftex` docs), from `/usr/bin`
   or `PATH`, or from the directory of an explicit `--oracle .../pdflatex` (ADR-0011).
   The oracle runs in `target/conform/work/<doc>/oracle/` with `tests/corpus/fixtures/`
   copied alongside. It is invoked as `-fmt=<fmt> -progname=<fmt> -interaction=nonstopmode`,
   `runs` times, with bibtex/biber/makeindex after the first run as the doc's `%!` header
   says (`%! fmt=pdflatex runs=2 bib=bibtex|biber index=makeindex expect_fail=1 stress=1`).
   The environment is deterministic: `SOURCE_DATE_EPOCH=0 FORCE_SOURCE_DATE=1 TZ=UTC
   LC_ALL=C.UTF-8`, with the `TEXINPUTS` family unset.
2. **Candidate.** `folio <doc>.tex` runs in `target/conform/work/<doc>/cand/`, in the
   same environment. It is expected to write `<doc>.pdf` next to the input. stdout and
   stderr go to `cand.out`. Diagnostics are counted from lines that start with
   `error:`/`error[`, `fatal…`, or `warning…` (rustc style, SPEC §10). If the binary is
   missing, or the run fails, times out or writes no PDF, the doc grades **F**. The
   harness never aborts because of the candidate.
3. **Extraction**, for both PDFs: `pdftotext` (raw reading order), `pdftotext -layout`,
   and `mutool draw -r 72 -c gray` to PGM pages.
4. **Checks and grade** (below). Work dirs are kept until the next run, for debugging.

## Checks

| check | passes when | notes |
|---|---|---|
| `compiles` | exit 0, no error diagnostics, PDF written | For `expect_fail` docs: exit 1, ≥ 1 error, and a PDF still written (error recovery, SPEC §10) |
| `text` | word-level similarity ≥ **0.98** | `2·matches/(n+m)` over words (difflib's ratio). Matches are computed exactly with Myers' O((n+m)·D) diff. Words: ligatures expanded (`ﬁ`→`fi`), line-end hyphenation undone (only when the next line starts lowercase), page breaks are whitespace. Ratios below 0.80 aren't computed exactly (shown `<0.80`) to bound the run time |
| `layout` | equal page count, and every page's non-blank line count (from `-layout` text) within **±1** | |
| `visual` | equal page count, and every page's SSIM ≥ **0.95** at **72 dpi** | Mean SSIM over a 7×7 uniform window, stride 1, sample covariance, K1 = 0.01, K2 = 0.03, on grayscale: scikit-image's `structural_similarity` defaults. Computed in Rust with integral images. Pages of different size score 0 |
| `structure` | the multisets of structural strings are equal | Heuristic, see below |

**Grades** (SPEC §9.2): **A** = all five pass; **B** = compiles, text and structure;
**C** = compiles; **F** = otherwise. **`-`** = the oracle itself produced no PDF, so the doc
can't be graded (it is reported separately and excluded from the percentages).
`--no-visual` caps grades at B.

### The structure heuristic

SPEC §9.2 asks that headings, TOC entries, refs and cites "resolve to the same strings".
Without a document model of the oracle's output, we approximate this from the PDF text.
These items are extracted (`metrics::structure_items`):

- `heading: …`: a `-layout` line that starts with a section number (`2`, `1.1.1`, `A`,
  `A.1`) followed by a capitalised word, or with `Chapter`/`Part`/`Appendix`. The line
  has at most 16 words. Dot leaders and a trailing page number are stripped, so TOC, LOF
  and LOT entries produce the same string as the heading they point to. Each one
  appears once per occurrence.
- `ref: <Word> <n>`: a reference word (`Figure`, `Fig.`, `Table`, `Section`, `Eqs.`,
  `Theorem`, `page`, …, case-insensitive) followed by a number, `(n)` or `??`.
- `eqno: (n)`: a parenthesised equation number that stands alone as a word.
- `cite: [...]`: bracketed text of ≤ 40 chars, as in numeric and alpha cites (`[3, 4]`,
  `[Knu84]`); `cite: (...)`: parenthesised text of ≤ 80 chars that contains a year, as
  in author-year cites (`(Lamport, 1994; Knuth, 1986)`).
- `unresolved: ??`: every `??` (LaTeX's undefined ref/cite marker).

The check passes if the candidate's multiset equals the oracle's. Known limits: false
positives (math intervals `[0, 1]`, numbered list items, a table row starting
"2 Apples") are harmless, because they are extracted the same way from both sides and
only matter if the candidate typesets them differently. A wrong heading *number* or
a wrong ref target number fails, which is what we want. Changes that
only affect page numbers in the TOC or in `\pageref` also fail through `ref: page n`.
The heuristic can't see link targets or bookmarks. If that matters, compare
`mutool show outline` output later.

## Visual-difference flags (informational)

Not part of the grade (ROADMAP decisions log). For every page pair, on 50 dpi RGB renders
(`mutool draw -c rgb`) and `pdftotext -bbox-layout` text lines, `vdiff.rs` reports:

| flag | raised when |
|---|---|
| `GAP` | a blank vertical run taller than 1.8 lines has no counterpart within 3 lines whose height is within 1.2 lines (one text line = 11 pt) |
| `SHIFT` | text lines matched by content (LCS) moved by more than one line, or fewer than half of the reference's lines match (reflow) |
| `COLOR` | coloured-pixel area (saturation > 40) differs by more than 35%, or with similar area the mean colour differs by more than 45 in a channel (pages under 150 coloured px are skipped) |
| `SHAPE` | at least 6 of the 16×16-px blocks differ by more than 60 in mean gray |
| `LINKS` | link count differs by more than max(1, 20%), or more than max(1, 25%) of the sorted targets differ; skipped when `mutool run` is unavailable |

The thresholds are the constants at the top of `vdiff.rs`. The console table's `vflags`
column counts flagged pages per category (`G S C H L`; `L-` = links not checked), the
summary line gives docs/pages flagged per category, and `report.json` has every flag
under `docs[].vdiff`. The same flags drive `cargo xtask arxiv` (`target/arxiv/report.md`).

## Caching

Oracle artefacts are cached in `target/conform/oracle/<doc>-<key>/`: `oracle.pdf`,
`raw.txt`, `layout.txt`, `bbox.html`, `links.tsv`, `pages/*.pgm`, `rgb/*.ppm`, and `meta.json`. `meta.json` is written last and
marks a complete entry. The key is a 64-bit FNV-1a hash of a cache version string, the
oracle binary's identity (path, size, mtime), the document bytes, every fixture (path +
bytes), and whether pages were rendered. Changing a doc, a fixture or the oracle
invalidates only the affected entries. Stale entries for the same doc are deleted. A warm
run only runs the candidate and the comparison. Use `--refresh-oracle` to force a rebuild.
The `oracle s` column shows the oracle time, with a `c` suffix when it came from cache.

## Speed and memory vs pdflatex

After the quality checks, a perf phase (`xtask/src/conform/perf.rs`) builds every doc
`--perf-runs` times (default 3) with the **reference**, the real TeX Live
`/usr/bin/pdflatex` (`pdftex` for `fmt=pdftex` docs), the same engine as the oracle. The
**candidate** gets the same number of runs. The runs are fresh and uncached, one doc at a
time, so runs don't compete for cores.

- **What's timed.** For the reference, a "build" is the doc's whole sequence: every
  engine run plus bibtex/biber/makeindex. For the candidate it's a single invocation,
  because folio converges internally (SPEC §7). The time is wall-clock; the calling
  thread blocks in `wait()`, so there's no polling error. The median over runs is reported.
- **Peak RSS.** `ru_maxrss` from `wait4`, via GNU `/usr/bin/time -f %M`. The build's peak
  is the max over its processes, and the median over runs is reported. Linux carries
  `ru_maxrss` across `execve`, so forking directly from xtask could report xtask's own
  size. `/usr/bin/time` is a ~1 MB process that does the
  fork/exec itself. Its floor is measured on `/bin/true` at startup and printed as
  `rss floor` (1.1 MB on croco). Without GNU time, RSS shows `-`.
- **Table.** Per doc: ref s, cand s, speedup (ref/cand), ref MB, cand MB, ratio
  (cand/ref). Totals give the summed reference time, and, over the docs where the
  candidate exited 0 and wrote a PDF on every run, the summed times, the total speedup,
  the **geomean speedup**, the candidate's peak RSS and the geomean RSS ratio. Docs the
  candidate doesn't build are marked `*` and left out of the aggregates, because timing
  a binary that does nothing is meaningless.
- The numbers go into report.json and into the history line as `perf`.
- `--self-test --perf-only` measures pdflatex against itself (a sanity check of the
  meter).

## History

A full-corpus run (no doc filter, stress docs and visual check included, default
candidate, not `--self-test`) appends one JSON line to `tests/conformance/history.jsonl`:

```json
{"ts":"2026-11-05T11:20:00Z","git":"abc1234-dirty","oracle":"pdflatex",
 "oracle_version":"pdfTeX 3.141592653-2.6-1.40.25 (TeX Live 2023/Debian)",
 "candidate":"target/release/folio","candidate_present":true,
 "subset":false,"docs":28,"levels":{"A":0,"B":0,"C":0,"F":28,"-":0},
 "thresholds":{"text":0.98,"ssim":0.95},"wall_secs":7.6,"grades":{"01_plain_hello":"F",...},
 "perf":{"reference":"/usr/bin/pdflatex ...","runs":3,"rss_floor_kb":1120,
         "totals":{"ref_secs":44.8,"ref_peak_kb":93632,"cand_valid_docs":0,"geomean_speedup":null,...},
         "docs":{"04_amsmath":{"ref_s":1.187,"ref_rss_kb":69760,"cand_s":0.004,"cand_rss_kb":1920,"cand_valid":false},...}}}
```

Lines before 0.1.0-alpha.2 carry `"oracle":"slimtex"` and `"slimtex"`, the slimtex commit
of that build (ADR-0004, superseded by ADR-0011): slimtex was byte-identical to pdflatex
1.40.25, so those grades compare with the new ones.

**Links** (informational, not graded): every line also has `"links"`, per document the
number of link annotations in the oracle's and folio's PDF, how many named destinations
both link to, and on how many of those the target page is the same (mupdf's
`resolveLinkDestination`). The run prints the totals.

Records must be reproducible, so recording needs a clean folio tree (`history.jsonl`
itself is ignored by the check). An explicit `--record` on a dirty tree is refused before
the run; an implicit full-run record is skipped with a notice. `--allow-dirty` records
anyway and adds `"dirty":true` to the line.

A `--perf-only` full run is recorded too, with `"perf_only":true` and no grades. The
grade diff always compares against the last line that has grades.

Every run (recorded or not) prints the grade changes against the last recorded line with grades:
`+ doc F→C` (newly passing) and `- REGRESSED doc B→C`. Use `--deny-regressions` to make
regressions fail the run. Commit history.jsonl together with the change that moved the
numbers. The full per-check report of the latest run is in `target/conform/report.json`.

## Corpus

`tests/corpus/` holds 28 docs plus `fixtures/` (written for the sibling project slimtex
and copied on 2026-11-05). `01_plain_hello` and `02_plain_tables_math` are plain TeX (`fmt=pdftex`).
These are outside folio's scope as a LaTeX-document compiler (SPEC §0), but they are
graded like any other doc. `27_errors` is `expect_fail`. `99_stress` (`stress=1`, about
100 pages) is skipped with `--no-stress`.
