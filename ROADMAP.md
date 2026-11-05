# Folio roadmap

Folio is a spec-first LaTeX-*document* compiler written in Rust. It is best-effort
compatible with the LaTeX authoring language, has its own consistent semantics, and is
written from scratch. It was started on 2026-11-05 after the user decided that LaTeX's
macro-level design is not worth reproducing exactly.

- The spec is `spec/SPEC.md` (normative). Deliberate departures from LaTeX are logged in
  `spec/DEVIATIONS.md`.
- The oracle for visual and text conformance (§9.2) is TeX Live's `pdflatex`, which is also
  the optional §9.3 fallback engine. folio has no code dependency on any TeX engine: lookup,
  fonts and images are its own (ADR-0011, ADR-0012; until 0.1.0-alpha.1 they came from the
  sibling project slimtex).

## Working rules
1. Change the spec first, then the code. Any behaviour change updates `SPEC.md` (and
   `DEVIATIONS.md` if it departs from LaTeX) in the same commit.
2. Each spec section has tests in `tests/spec/<section>/`. Conformance is measured on
   `tests/corpus` (written for slimtex, copied 2026-11-05) and later on arXiv samples.
3. Never add token-level TeX emulation to the core. If something needs it, it is a §9.3
   fallback case.

## Phases

| Phase | Deliverable | Done when |
|---|---|---|
| P0 | Spec v0.1, repo set up | ✅ 2026-11-05 |
| P1 ✅ | Lexer, parser and AST with spans; diagnostics; macro expander (§2–4) | Parses 100% of the corpus without panics; spec tests pass |
| P2 ✅ | Box/glue model, TFM fonts, Knuth–Plass, hyphenation, simple page builder, PDF writer | A plain article with sections renders, and its text matches pdflatex |
| P3 | Document model: article/report/book, counters, refs, TOC, fixpoint (§7), lists, footnotes, floats | Level B on ≥ 60% of the corpus |
| P4 | Math layout (App. G) + amsmath; tables (tabular, booktabs, tabularx, longtable) | Level A on the math and table corpus docs |
| P5 | Phase-1 packages (§9.1), bibliography (BibTeX styles), hyperref, graphicx | Level A on ≥ 70% of the corpus |
| P6 | Phase-2 packages (microtype, listings, beamer, fontspec/OpenType); fallback mode | Measured on an arXiv sample |
| P7 | tikz subset | |

## Paper target: NeurIPS 2026 paper (user-provided)
The source is a private, unpublished paper on the maintainer's machine; the path is in the maintainer's local notes. It is **not** copied into the repo, and neither is anything derived from it.
Run it from a scratch copy in which the body directory sits next to main.tex.

**pdflatex baseline:** 49 pages, 12.4 s per run, 100 MB peak RSS. A full 3-run+bibtex build takes 42 s.
**folio on 2026-11-05:** 1 page in 0.05 s and 14 MB. It aborts on `no font for T1/cmtt/m/n`.

Gaps, by priority:
1. **Fonts:**
   - T1/EC (cm-super) TFMs.
   - Virtual fonts (VF), needed by `ptm` Times, which neurips_2026.sty sets as `\rmdefault`.
   - `phv` for sans; pifont `\ding` (Zapf Dingbats); bbm; fontawesome.
   - NFSS substitution that never aborts.
2. **Local .sty execution:** neurips_2026.sty uses LaTeX2e class-author macros:
   - `\DeclareOption`/`\ProcessOptions`, `\newif`
   - `\@setfontsize`, `\renewcommand\normalsize`
   - `\@maketitle` redefinition
   - geometry, natbib, lineno, environ.

   This needs a supported "class-author subset" in the expander. It is a spec decision.
3. **Bibliography:** natbib (`\citep`/`\citet`), `\bibliographystyle{abbrvnat}`. The folio-bib crate (a .bst interpreter) is in progress.
4. **Colour and tables:**
   - xcolor (dvipsnames, `\definecolor`, `blue!100`), `[table]` / colortbl `\cellcolor` (628 uses)
   - multirow, tabularx, booktabs `\cmidrule`, `\arraystretch`
   - adjustbox around tables.
5. **Boxes and floats:** tcolorbox (`\newtcolorbox` subset), wrapfig, subfigure, caption (`\captionsetup`), algorithm float, minipage, figure*/table*.
6. **Cross-references and links:** hyperref (links and outlines), cleveref (`\cref`), amsthm (`\newtheorem` with shared counters, `\theoremstyle`), enumitem.
7. **Images:** 37 PNG and 1 PDF via `\includegraphics` (native PNG; PDF pages as Form XObjects).
8. **No-ops or approximations:** microtype (no-op at first; this is a layout delta), comment, nicefrac, url `[hyphens]`, tikz loaded but unused (`\usetikzlibrary` should be accepted).

## Open questions (decide as we go; record decisions here)
- Q1 (decided, ADR-0001): Should line and page breaking match pdflatex exactly, which needs TeX's
  exact parameters and algorithms (tempting, because the visual check then becomes nearly
  exact), or just be "TeX-quality"? Current answer: use TeX's algorithms and parameters,
  but don't promise identity.
- Q2 (decided, ADR-0002): Should native package modules be Rust code only, or should there also be a small
  declarative layer (signature + template), so that simple `.sty` files can be described
  without Rust?

## Decisions log
- 2026-11-05: **No slimtex dependency** (user decision, ADR-0011, supersedes ADR-0004). Lookup (folio-data reads `texmf.cnf`/`ls-R` itself), fonts (new crate folio-fonts, ADR-0012) and images (JPEG, interlaced PNG, PDF pages through folio's own PDF reader) are clean-room code from the format specifications; Flate is `miniz_oxide`. The §9.3 fallback is an installed `pdflatex` (`--fallback=auto|never|pdflatex`, else W0802), and the conformance oracle is pdflatex only. No new crates.io dependencies.
- 2026-11-05: **Distribution without TeX Live** (user: "tex live is bloated"). folio ships as a .deb or tarball with its own curated, licence-checked data tree: fonts, .fd/.bst/.sty and patterns. It is chosen by tracing what folio actually opens. An installed TeX Live is used only as an optional fallback for the long tail. The slimtex fallback engine is unavailable in the bundle. Design: ADR-0010; build: `cargo xtask dist`.
- 2026-11-05: proptest is pinned to 1.7.0 to keep MSRV 1.86.
- 2026-11-05: **CLI contract** (the conformance harness depends on it): `folio <doc>.tex` writes `<doc>.pdf`
  next to the input. Exit codes are 0 ok / 1 errors / 2 fatal (SPEC §10). Diagnostics are rustc-style
  `error:`/`warning:` lines on stderr.
- 2026-11-05: Conformance thresholds are text similarity ≥ 0.98 and SSIM ≥ 0.95 per page. SSIM is weak on mostly-white
  pages, so Level A must also pass structure (it does by definition).
- 2026-11-05: The plain-TeX corpus docs (01, 02) are out of scope (SPEC §0). They are still graded, as a
  fallback-mode check from P6 on, and excluded from the P3–P5 targets.
- 2026-11-05: The spec-coverage gate stays report-only until P1 lands; then `--fail-under` is added to ci.
- 2026-11-05: **Spec-coverage gate is on** (maintainability R5): `cargo xtask ci` runs `spec-coverage --fail-under 93%`,
  the coverage at the time (42/45 sections; untested §0, §5.2, §9.2; `### §7.1` headings now count as sections).
  Raise the threshold as sections gain tests; never lower it. The same change made the test gate run with
  `FOLIO_REQUIRE_TEXLIVE=1` (missing TeX Live inputs fail instead of skipping, via `folio-testkit`) and added a
  cargo-deny licence/bans/sources gate (`deny.toml`, skipped if cargo-deny is absent).

- 2026-11-05: **Every milestone report includes speed and peak-RSS numbers against pdflatex** (user request),
  measured with `cargo xtask conform` / `bench`. Report per document and overall, and quote
  pdflatex's own numbers (~0.51 s and ~68 MB for an empty article on this machine; see
  ~/slimtex/bench/BASELINE.md).

- 2026-11-05: **Self-contained distribution** (ADR-0010): `folio` ships its own data tree (`/usr/share/folio/texmf`,
  36 MiB from TeX Live 2023: CM/AMS, EC, a cm-super subset, LM, URW Times/Helvetica/Courier, bbm PK, 12 pattern
  languages, standard .bst) and needs no TeX Live; an installed TeX Live is the long-tail fallback (SPEC §8.1).
  `cargo xtask dist` builds the .deb/.tar.zst, `cargo xtask dist check` (CI) compiles the corpus from the tree alone.
  A data file folio starts reading must be added to `dist/selection.txt` (+ `cargo xtask dist manifest`).

## Session log
- **2026-11-05:** **slimtex removed** (ADR-0011/0012), version 0.1.0-alpha.2 (unreleased).
  - **Equivalence with alpha.1** (same layout code): text, word boxes, `pdffonts` and the 72 dpi page renders are identical for the 28 corpus docs, the 17 `tests/dist` docs and the NeurIPS paper; file lookup traces are identical. Font programs are within about 1% in size (paper 318 → 316 KB of fonts).
  - **Links** (high priority bug): one rectangle per line, named destinations (`/Dests`: `section.N`, `cite.key`, `Hfootnote.N`, ...), `\ref` to the counter's anchor, per-part natbib links, TOC and footnote links, hypcap float tops. Paper: 330 links like pdflatex's 330; corpus link metric in `xtask conform`.
  - Fixes: `\includegraphics{example-image}` (graphicx's extension list, data trees), `\maketitle` without `\date` printed January 1, 1970.
  - Conformance (pdflatex oracle): A 12 / B 2 / C 14, no grade changes. Paper about 1.2 s / 102 MB (pdflatex 12.4 s / 100 MB); small documents pay about 10–20 ms for indexing TeX Live's 5 MB `ls-R` and `pdftex.map` without slimtex's mmap caches (nothing with the folio data tree).
- **2026-11-05:** **0.1.0-alpha.1 released**: signed tag v0.1.0-alpha.1 (0eb7b61), a GitHub pre-release and the signed APT suite `alpha` at https://flecart.github.io/folio-apt. Verified end to end: `apt install folio` works in a clean ubuntu:24.04 with no TeX Live. Launched for alpha.2: slimtex removal (with extensionless `\includegraphics` and the `\today` fixes) and two-column layout plus native conference classes.
- **2026-11-05:** Committed in one batch: P5f fidelity (paper 49/49 pages, word similarity 0.988, microtype), maintainability R1/R2/R6/R7 (113 golden snapshots, package manifest, typed markers), the no-TeX-Live distribution (ADR-0010; 30.5 MiB .deb, hermetic container check) and the release tooling (0.1.0-alpha.1, reproducible container build, GPL source tarball, folio-apt APT repo). Next: release alpha.1, then for alpha.2 remove slimtex (plan approved), add two-column layout and the IEEEtran/acmart/llncs/elsarticle classes, and fix the extensionless `\includegraphics`, the `\today`=1970 bug with a bibliography, and the llncs runaway.
- **2026-11-05:** P5a–e all committed (ca78744, 02b54cf, d88e6bc, 05ed4ea, 7ad2c10).
  - **Paper:** compiles natively by default, 51 pages (ref 49), word similarity 0.911, a font set identical to pdflatex's, 0 undefined citations. 0.91 s / 92 MB vs 12.4 s / 100 MB per pdflatex run (42 s for the full build).
  - **Corpus:** A 12 / B 2 / C 14, geomean 22.5x.
  - **Launched:** P5f (paper fidelity), maintainability wave 1 infra (R4/R5/R8/R9/R10 plus making ci green), and wave 1 doc refactors (R1/R2/R6/R7).
- **2026-11-05:** Maintainability review (two reviewers) written up as docs/MAINTAINABILITY.md (waves 1–3) and ADR-0004..0009. Wave 1 starts after P5c/d/e land. The IR exhaustive-match fix and `LinkTarget` were handed to P5d immediately. Slimtex rustfmt churn (from `cargo fmt --all` over path deps) was stashed in slimtex as stash@{0}.
- **2026-11-05:** P3 committed (8adf973).
  - Corpus: A 10, ≥B 13/28; geomean 10.8x faster than pdflatex; geomean RSS ratio 0.22.
  - Paper: 65 pages natively vs 49 in the reference; the layout stage takes 0.36 s and the pdf stage 8.9 s (images).
  - Launched P5b (fonts: VF/Times/Type1), P5c (expander gaps, class-author subset for local .sty), P5d (image fast path, colour IR, xcolor/colortbl, hyperref) and P5e (tcolorbox, adjustbox, wrapfig, subfigure, caption, amsthm, tables, float order). P5a (bib) is still running.
- **2026-11-05:** The user gave a real NeurIPS paper as the target (see "Paper target"). Snapshot of P3 committed as 85e14fd. P5a (folio-bib .bst interpreter) launched. P3 was told to prioritise font fallback, T1, nested \\input and greedy unknown environments.
- **2026-11-05:** P4a committed (714ccc0): folio-math matches pdflatex on 203/203 formulas and 29/29 displays to the sp, at 8.7 µs per formula. Follow-ups: fix the folio-syntax .sig files (`\genfrac` takes 6 args, `\sideset` takes 3, and `\\` should split rows in `\substack`); fleqn; leqno shifting in align; `\shoveleft`/`\shoveright`. P4b (tables) is still open.
- **2026-11-05:** P1 committed (111 tests; corpus parses; 25 ms for the stress doc) and P2 committed (100% line-break agreement, 198/198 paragraphs). Conformance harness with speed and RSS. Launched P3 (folio-doc + folio-cli) and P4a (folio-math, Appendix G) in parallel.
- **2026-11-05:** ADRs 0001–0003, ENGINEERING.md (quality gates), and the workspace scaffold. Agents launched for P1 (syntax), P2 (layout+pdf) and infra (xtask, CI, conformance harness).
- **2026-11-05:** Spec v0.1 and the deviations log (D-001..D-007) written; repo created.
