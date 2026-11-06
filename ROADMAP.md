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
| P7 | tikz subset | Native subset (SPEC §5.11) 2026-11-06; pgfplots open |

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

- 2026-11-05: **Visual-difference flags are informational** (user request). `cargo xtask conform` reports, per
  document and page, five flags computed on 50 dpi RGB renders and `pdftotext -bbox-layout` lines
  (`xtask/src/conform/vdiff.rs`; thresholds are documented constants): `GAP` (a blank vertical run differs by
  more than a text line), `SHIFT` (matched lines move by more than a line, or the page reflowed), `COLOR`
  (coloured area or hue), `SHAPE` (16×16 block differences) and `LINKS` (link count/targets). They appear in
  `report.json` (`vdiff`), in the console table (`vflags`), per page with `--visual`, and as side-by-side PNGs
  with `--sbs DIR`. They do **not** enter the A/B/C/F grades; grading on them would be a separate decision once
  they have been calibrated on more documents. The same flags are used on the arXiv corpus (`cargo xtask arxiv`).
- 2026-11-05: **arXiv corpus** (`tests/arxiv/manifest.toml`, `cargo xtask arxiv fetch|build-ref|run|report`):
  recent CC-BY papers across cs/stat/math/physics; only IDs, versions, licences and tags are in the repo, the
  sources are cached outside it (`$FOLIO_ARXIV_CACHE`, default `~/.cache/folio/arxiv/`; at most one request per
  3 s, at most 60 e-prints). The report (`target/arxiv/report.md`) ranks gaps by the number of papers they affect.

## Session log
- **2026-11-06:** **TikZ, native subset (P7, SPEC §5.11, ADR-0015).** `tikzpicture` is no longer `@opaque`: its body is `@foreign` (parsed as text, no mode errors or unknown-command warnings; `@in=tikzpicture` makes TikZ's `\path` and the loop-variable accents `\c`/`\r`/.. local to pictures). New module `folio-doc/src/packages/tikz/` (`build.rs`: statements, styles, `\foreach`, typed keys, beamer overlays → `Node::Picture`; `math.rs`: pgfmath; `typeset.rs`: coordinates, node shapes and anchors, paths, tips, pgf's bounding box → an hbox of `Fill`, the new IR primitive `Whatsit::Stroke` and text boxes). Supported: `\draw`/`\fill`/`\filldraw`/`\path`/`\node`/`\coordinate`/`\tikz`, `--` `|-` `-|` `..controls..` `rectangle` `circle` `ellipse` `arc` `grid` `to`/`edge` (bend, out/in, loop) `cycle` `plot`; polar, relative, calc and `|-` coordinates; nodes on paths (`midway`, `pos`), positioning (`right=of`, `below=7mm of a.south west`, the old `right of`), `fit`, `label`/`pin`, `rectangle split`, `text width`/`align` (pgf's 2em raggedness), rectangle/circle/ellipse/diamond shapes; colours and xcolor mixes, widths, dashes, caps/joins, classic and arrows.meta tips, `rounded corners`, scale/shift/rotate/x/y, opacity (mixed with white); `\tikzset`, `.style`, `.default`, `.append style`, `\tikzstyle`, `every node`..; `scope`, background layers, `baseline`; beamer `\only`/`\uncover`/`\pause`/`\draw<2->`/`onslide=<..>{..}`/`visible on`. Sizes calibrated with pdflatex probes (`\setbox0\hbox{\tikz..}`): a stroke adds half its line width, node boxes exclude the outer sep, classic tips do not count, arrows.meta tips do. pgfplots `axis` keeps its room (240×207pt) and is left empty. Corpus (private cache, shared references): arXiv median similarity 0.836 → 0.836 (mean 0.834 → 0.839; 2610.33036 0.669 → 0.810, 2510.15476 0.675 → 0.717, 2609.18346 0.814 → 0.835, 2610.36204 0.960 → 0.974), beamer median 0.922 → 0.922 (mean 0.906 → 0.910; thesis-defense 63 → 64 pages = ref, 0.737 → 0.779; conference-talk 0.872 → 0.897), templates unchanged except tikzposter (unsupported class, fallback). 58 of 77 corpus PDFs byte-identical; the 19 that changed all use TikZ or pgf (one only `\pgfmathsetmacro` in a table: 0.791 → 0.825). Gaps: pgfplots, matrices, trees, `pic`, decorations, patterns/shadings (approximated, D-044), clipping, transparency, `remember picture`; text-mode `\vphantom` (kernel) is typeset visibly.
- **2026-11-06:** **arXiv/journals generic gaps** (`cargo xtask corpus arxiv|journals`). Pseudocode: `algorithm` is a float of its own (ruled: float.sty `\fs@ruled` rules and caption), and `algorithmic`, `algorithmicx`/`algpseudocode`, `algcompatible` are folio's own TeX (`packages/algorithmic/*.tex`, spliced after `\usepackage` by the new `Module::preludes`) over five native layout primitives (`\FolioAlgLine/Open/Close/Item/End`): keywords renamable by `\renewcommand`/`\algrenewcommand`, line numbers, block indentation (first line for algorithmicx, whole item for algorithmic.sty via `Item::indent`), `\label` on lines, `\algstore`; positions match pdflatex to 0.01pt on the test pages. Parser/expander: command bodies that only open (`\newcommand\be{\begin{eqnarray}}`, `\def\bdm{\[}`) or only close environments start a region parsed in the environment's mode and spliced into it (D-002, was W0111); parameters used only in label/key arguments are lenient (`\figref{fig:a_b}`, `@larg=`); parameterless aliases of commands take their signature (`\renewcommand\cite{\citep}`, `\def\m{\mathbf}`); `\ref*`; `\equal` of a formula and plain text is false; etoolbox `\AtBeginEnvironment`/`\AtEndEnvironment`; environ's `\NewEnviron` (`\BODY`; NeurIPS's `ack`); url's `\urldef`; `\renewcommand` of `\the..`/`@` names is no E0202 (D-043). Kernel `eqnarray` laid out (rows were run together); text font commands end with the italic correction (`\check@icr`); the standard `thebibliography` has `\itemsep`+`\parsep` between items and `\sfcode`.` 1000; `cite.sty` native (sort, compress, thin space, `\citen`); `\url` always known (a `.bbl`'s `\providecommand{\url}` keeps it); a shipped `<jobname>.bbl` is used when the `.bib` or `.bst` is missing; `\flushleft`/`\center` as declarations, `\extracolsep`, `\pdfoutput`; expl3/ltxcmds/infwarerr/... load silently. arXiv (53): median similarity 0.836 → 0.865 (column order 0.848 → 0.895), pages equal 13 → 20, ±1 26 → 33, status errors 28 → 20; E0110 528 → 63 occurrences (15 → 7 docs; before the last `\url`/`\ref*` fixes), E0202 24 → 6 (14 → 6 docs), W0111 172 → 2, W0001 796 → 661, unknown `\State`/`\Return`/`\ALG@..`/`ack` 0 docs, undefined citations 836 → 275 (shipped `.bbl`). journals (12): unchanged (0.689, 6/7 pages), its gaps are amsart/revtex title blocks. Peak RSS unchanged; times within noise. Open: `algorithm2e`, `\algdef`, delimited `\def\bal#1\eal`, `physics`, amsart's `\address`/`\email`/`\subjclass`, `noend`'s empty line.
- **2026-11-06:** **Performance on long documents** (behaviour-preserving: the 99 corpus PDFs and their diagnostics are byte-identical by sha256, golden snapshots unchanged, conform grades unchanged A16 B2 C10). Profiled with perf and massif on memman, hott-book, diffyqs and an arXiv paper; root causes and fixes: (1) every `\index`/label sub-parse (`Builder::label_nodes`) re-parsed all kernel `.sig` files twice: the kernel `SignatureTable` is built once and shared copy-on-write (`base: Arc<Layer>`), 46% of memman's time; (2) the "did you mean" suggestion compared each unknown name with every known one, allocating per candidate: one-row DP on the stack, early exit, and a length-sorted name index per base layer; (3) every group cloned the typesetter `State` with its `BTreeMap` of lengths: `Lengths` is shared copy-on-write; `Engine::font` cloned the state and allocated four strings per call: memoised by (encoding, family, series, shape, size); `class::size_table` parsed its decimals per call; (4) memory: a document with a bibliography was parsed, expanded and built twice with the first copy alive (now dropped before the second), the page builder kept every fired page and the shipping loop cloned it (`PageBuilder::take_pages` moves them), `tree::Node` 160 → 72 bytes (boxed `Heading`, `DisplayMath`, list options, cite notes, rule raise), the AST node arena is chunked (no doubling copies or slack), line and discretionary lists are shrunk, `Item::Leftover` boxes its argument; (5) PDF streams are compressed by a pool of up to 8 worker threads while the writer goes on (only once 256 KB of stream data is queued: short documents stay single-threaded); output does not depend on the threads. Results (one compile, min of 3): memoir manual 13.8 s / 255 MB → 3.1 s / 172 MB (pdflatex 7.9 s / 74 MB per run), hott-book 7.6 s / 430 MB → 3.7 s / 197 MB (10.6 s / 72 MB), diffyqs 4.0 s / 175 MB → 2.1 s / 121 MB, lshort 3.7 s → 0.95 s, a 34-page arXiv paper with large PDF figures 1.33 s → 0.75 s; synthetic book (`book`, amsthm, hyperref) at 50/200/500/1000 pages 0.41/1.30/3.21/6.46 s, 30/84/196/381 MB → 0.31/0.74/1.72/3.31 s, 24/51/108/203 MB (pdflatex per run 1.2/2.1/4.2/7.5 s, flat 70 MB; 3.3 ms/page vs 7.5). Conform geomean speedup 6.05× → 6.26× (RSS ratio 0.27). Remaining memory is the expanded AST (needed by math in every layout iteration), the document tree, and the whole document's layout (the body is typeset into one main list before pagination, then composed, then written): flat RSS needs incremental pagination and streaming to the PDF writer, which changes when `paginate`/`compose` read engine registers (today: their end-of-document values) — an ADR-level change, not done (MAINTAINABILITY.md wave 3).
- **2026-11-06:** **Package module registry (ADR-0008 implemented).** Package and class behaviour moved out of `build.rs` into `crates/folio-doc/src/packages/`: one `Module` per package or family (manifest names, load hook, command/environment tables, rare catch-all hooks), listed in `packages::MODULES` and dispatched through name tables built once; typed state in `packages::State`; layout hooks (`typeset.rs`) live in the module directory, mounted into the typesetter. Migrated: beamer, tcolorbox/adjustbox/wrapfig/caption, xcolor, listings, memoir/KOMA, ICML, algorithmic, conference title blocks, fonts, fancyhdr, hyperref/url, geometry/fullpage/parskip, babel, graphicx, enumitem, array/multirow/makecell, todonotes, siunitx, pifont, microtype, multicol, placeins, makeidx; the `Package` trait is gone, `build.rs` 4,918 → ~4,060 lines, one `Builder::new`. Adding a package: 18 edit sites → 5–9. Behaviour-preserving: golden snapshots, conform grades and the corpus PDFs unchanged. Left in the kernel match: natbib cites, cleveref, amsmath displays, amsthm `proof`, subcaption, booktabs/longtable rules (ADR-0008 "Remaining").
- **2026-11-06:** **Books** (`cargo xtask corpus books`). Native book-family classes (`bookclasses.rs`, `build/bookclass.rs`): memoir (default block, own size table, `\settypeblocksize`..`\checkandfixthelayout`, documentation commands `\cmd`/`\cs`/`\meta`, lists in the contents, strut-set heads), KOMA-Script scrbook/scrreprt/scrartcl (typearea, sans headings, one-line chapter head, non-uppercased marks, page number in the foot), amsbook; `book` uses `bk1x.clo` (`\headsep`/`\footskip`); `\prevdepth` is 0 after `\begin{document}`/`\clearpage` and kept by `\vspace*` (chapter heads were ~10pt high); file names in `\input`/`\include` are expanded (parameterless macros, `\jobname`; `inputs.rs`), `import`'s `\import`/`\subimport` and `\subfile` are spliced; user environments over `\verbatim`; `\string\cs`; `\@ifnextchar\cs` compares without expanding (hott's `\sm` recursed to the budget: 1.5 GB → 0.43 GB); per-page `\pagecolor` (D-024 withdrawn); `fullpage`, `imakeidx`. Books: median similarity 0.838 → 0.838; hott 440 → 489/492 pages, memoir manual 753 → 599/619 (blank pages 132 → 53 over the set, ref 41), wisconsin 237 → 206/194, kaobook 19 → 33/45 (0.42 → 0.61), diffyqs 473 → 441/466; GAP pages 2118 → 1796. Conform unchanged (A16 B2 C10), arXiv 0.834 → 0.836. Open: Open Logic (`\olimport` wraps `\subfile`, D-038, HUMAN.md), glossaries, packages dropped all-or-nothing on expansion limits, kaobook/classicthesis restyling (titlesec, kao.sty).
- **2026-11-06:** **Wider corpus + generic gaps.** New corpus sets `journals` (13: IEEEtran journal/compsoc/transmag, acmart acmsmall/manuscript/sigplan, elsarticle num/harv, llncsdoc (skipped), amsart/amsproc, REVTeX APS/AIP; TL 2023 doc archives, LPPL / CC-BY) and `templates` (8: moderncv, europecv, exam, tikzposter ×2, newlfm, cleanthesis, kks32 Cambridge thesis (MIT)). Fixes: unexecuted `.sty`/`.cls` still load their unconditional *native* requirements (`\url`, booktabs, hyperref in classicthesis-like docs; revtex `amsmath`/`amssymb` options via manifest `option_requires`); kernel layout booleans (`\if@twocolumn`, `\if@twoside`, ...), `ifpdf`/`iftex` engine tests, class option booleans from `.sig` `@if=` (IEEEtran `\ifCLASSOPTION..`); math `\rm \bf \it \sf \tt \cal \mit`, `\bm`, `\ensuremath`, text boxes in math, `\qedhere` (D-041), revtex `\agt`/`\alt`; `\xspace`; placeins `\FloatBarrier`; `\cref{a,b}` links every key; IEEEtran `journal` geometry, ieeeconf/ieeecolor class modules (2604.02644 18→8 pages = ref, 2510.07328 38→16, ref 18); revtex `reprint` two-column; an unevaluable length assignment keeps the old value (D-040; jheppub 2610.36045 427→16 pages, ref 17); `\@ifnextchar\bgroup` false (D-042). **Unsupported classes (SPEC §9.3, W0114):** no module, partly executed or dropped class code → `--fallback=auto` uses pdflatex (`folio-doc/src/support.rs`); plain-TeX detection now from the main source (an executed class's `\LoadClass` made such documents look plain); the fallback mirrors sub-directories for `\include` `.aux` files. Corpus tool: sibling sample documents no longer pollute source detection, a column-order similarity for two-column documents (`similarity_cols`). Corpus (all 104, shared tree incl. other agents' work): median similarity 0.807→0.821 (column order 0.837), pages equal/±1 11/26 → 30/49, arXiv unknown-math warnings 78→49; conform A 12→16, ≥B 14→18, F 0. Open: hott-book expansion recursion (`\sm@parens`: a macro ending a branch does not take the following group) blows the budget, 1.5 GB RSS; `\marginpar`, `picture`, `\def\beq{\begin{equation}}` idioms (parser), amsart front matter, extarticle as a native size class.
- **2026-11-06:** **beamer** (ADR-0014, SPEC §5.10): a native class. Frames expand to one slide per overlay slide at build time (beamer's loop; `<n->`, `+`/`.`, modes, actions, `\pause`, `\only`/`\uncover`/`\visible`/`\onslide`/`\alt`/`\temporal`, `\item<..>`, `[<+->]`, `overprint`, specifications in formulas and TikZ pictures counted), covered material hidden or mixed by a doc-layer marker pass (no IR change); slides are full-paper pages through the ordinary page builder (aspect ratios, headline/footline/sidebars, frame title, `t`/`c`/`b`, `plain`, `allowframebreaks`). Themes are data: folio ships beamer's 28 presentation, 19 colour, 6 font and 9 outer themes as theme files in beamer's template language (`beamer/themes/`, spliced at `\usetheme` like local packages; local `beamertheme*.sty` too), `\setbeamercolor`/`\setbeamerfont` inheritance, `beamercolorbox`, templates and inserts native; inner themes (triangles/circles/balls/squares, rounded blocks with shadow) native; a metropolis approximation. Title page, TOC (`currentsection`, `pausesections`), sections as navigation, blocks/theorems, columns, handout (`\PassOptionsToClass` now reaches the class), `show notes`, `beamerarticle`. Also: 8-bit (latin1) sources are read as ISO 8859-1 (SPEC §2.1). Corpus `beamer`: median similarity 0.600 → 0.902, page counts equal 0 → 10 of 16 (±1: 1 → 13); 24.8× faster than a pdflatex run, 0.23× its peak RSS. Gaps: third-party themes (focus, trigon: default look, missing section pages), TikZ content, theme visuals not pixel-calibrated (shadings as strips, no navigation symbols), lecture-style custom templates.
- **2026-11-05:** **Paper fidelity (three real papers, vdiff flags).** `\flushbottom` in one column (the text is unboxed into the page box, its glue set; bottom floats end with `-\floatsep`), float pages with the preamble's `\@fpsep`/`\@fptop`/`\@fpbot`, flafter, float.sty `H` floats without penalties, displays in vertical mode keep their empty line, `\@nbitem` after headings, kernel/amsthm theorem skips, fancyhdr's default fields, `\addcontentsline` switched off and `\contentsname`, `\tcbsubtitle` (+ `frame hidden`, `interior hidden`, `oversize`), and a native `listings` (`build/listings.rs`, `typeset/listings.rs`). NeurIPS 49/49 pages, word similarity 0.989 → 0.998, flags GAP 18 → 2, SHIFT 13 → 0, SHAPE 4 → 0; ICML 23/23, 0.889 → 0.934, COLOR 14 → 1; ICLR 40 → 41 pages (breakable tcolorboxes are set unbroken), 0.803 → 0.887, GAP 40 → 0 (page numbers back). Remaining: breakable tcolorbox splitting, `\vspace` inside displays (`\vadjust`), ICML page-break choices.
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
