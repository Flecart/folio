# folio: orientation for agents and new sessions (AGENTS.md)

folio is a spec-first LaTeX-*document* compiler in Rust. It compiles real papers to PDF in a single invocation: one run, no `.aux` round-trips, no external bibtex. It is about 10–20x faster than pdflatex and needs no TeX Live, because it ships its own data tree. It has best-effort compatibility with the LaTeX authoring language, and **its own consistent semantics**; it is not a TeX emulator.

This file follows the AGENTS.md convention, so any coding agent reads it. Keep it current when you change the layout of the code or the rules.

Read these in order before changing anything substantial:
1. `ROADMAP.md`: phases, the decisions log, and the **session log** (newest first). The session log tells you what is in flight.
2. `spec/SPEC.md`: normative behaviour. `spec/DEVIATIONS.md` lists deliberate differences from LaTeX.
3. `ENGINEERING.md` (quality gates), `CONTRIBUTING.md` (workflow, golden snapshots), `docs/MAINTAINABILITY.md` (refactor plan, waves 1–3).
4. `docs/adr/`: architecture decisions. Don't re-litigate an accepted ADR without a new ADR.
5. `RELEASING.md`: how releases are built and published.

## Hard rules
- **Spec first.** A behaviour change updates `spec/SPEC.md` (and `DEVIATIONS.md` if it departs from LaTeX) in the same commit. Tests are spec-traced: test names start with `s<sec>_<sub>_`, or carry a `SPEC §x.y` comment. `cargo xtask spec-coverage` enforces this.
- **Format only what you changed:** `rustfmt <file>`, or `cargo xtask ci` (its fmt gate passes `-p` per member). Avoid a bare `cargo fmt`: in a shared working tree it reformats other agents' files. There are no path or git dependencies (ADR-0011).
- **slimtex is unrelated now.** folio no longer depends on it (ADR-0011); don't modify `~/slimtex`, and don't port code from it or from pdfTeX/kpathsea: new backend code is clean-room, from specifications (ADR-0007, ADR-0012).
- **Golden snapshots** (`crates/folio-doc/tests/golden/`, 113 files) are deliberately brittle. Regenerate them only for intended behaviour changes, and explain each changed doc in the commit message. Review with `cargo insta review`, or with `INSTA_FORCE_PASS=1`; see CONTRIBUTING.md.
- **The IR contract (ADR-0006):** every match on `folio_layout::Node` or `Whatsit` is exhaustive, with no `_ =>`. New variants must be layout *primitives*, never package-specific. When you add one, extend the contract test in `crates/folio-pdf/tests/pdf.rs`. Vector graphics go through `Whatsit::Fill` (a filled path of lines and Bézier curves in its own colour; tcolorbox frames today, the building block for TikZ).
- **Lints:** `unsafe` is forbidden; clippy pedantic runs with `-D warnings`; MSRV is **1.86**, pinned in `rust-toolchain.toml`. Pin new dependencies to versions that build on 1.86, and keep them licence-compatible: `cargo xtask deny` checks this against `deny.toml`.
- **Hermetic libraries (ADR-0005):** no hidden caches or subprocesses by default. Only the CLI opts in.
- **Private data:** the maintainer's real test papers live outside the repo. Never copy a private paper, its `.bib` files, or anything derived from one (text, names, titles) into the repo, its tests, or a release artifact. The public source tarball is built from the repo.
- **Commits:** follow conventional commits, and make no Claude co-author or "Generated with" trailers. The pre-commit hook (`.githooks/pre-commit`, installed by `cargo xtask install-hooks`) runs the gates. When several agents work in parallel, the coordinating session commits; agents don't.

## Commands
```sh
cargo xtask ci                 # all gates: fmt, clippy, test (FOLIO_REQUIRE_TEXLIVE=1), doc, fuzz check, spec-coverage, deny
cargo xtask conform --no-record  # corpus vs pdflatex: grades A/B/C/F, plus speed and RSS (use --record only on a clean tree)
cargo xtask dist check         # the corpus compiles from the folio data tree alone (no TeX Live)
cargo xtask dist               # build the .deb/.tar.zst packages -> target/dist/
cargo xtask dist release       # reproducible release build -> target/release-artifacts/<ver>/ (see RELEASING.md)
cargo build --release -p folio-cli && target/release/folio doc.tex   # writes doc.pdf
folio doctor                   # which data tree, fallback tree and fallback engine are in use
folio --timings --trace-files doc.tex   # per-stage times; every data file looked up
```

## Pipeline and where code lives
`.tex` → **syntax** (lex, parse, expand) → **doc** (document tree, packages, classes) → **typeset** (paragraphs, math, floats, pages; fixpoint over page refs) → **layout IR** → **pdf**

| Crate | Owns | Start reading at |
|---|---|---|
| `folio-syntax` | lexer, parser, AST, macro expander, command signatures, **package manifest** | `src/manifest.rs` (every known package/class), `signatures/*.sig` (argument signatures), `src/expand/` (`cond.rs`, `kernel.rs`, `package.rs` for the class-author `.sty` subset, SPEC §5.8) |
| `folio-doc` | document model, builder, packages/classes, NFSS fonts, counters/refs, bibliography wiring, the **typesetter**, the fixpoint | `src/build.rs` (commands → tree; big `match`, see ADR-0008), `src/packages.rs`, `src/class.rs` + `src/classes.rs` (native class modules), `src/typeset/{mod,blocks,inline,pages,titles,table,boxes}.rs`, `src/resolve.rs` (§7 fixpoint) |
| `folio-layout` | the **IR** (nodes, whatsits), TFM/VF fonts, Knuth–Plass line breaking, hyphenation, microtype, the page builder | `src/node.rs` (IR contract doc), `src/linebreak.rs`, `src/page.rs`, `src/output.rs` |
| `folio-math` | TeX Appendix G math layout, math fonts, mathcodes, amsmath displays | `src/engine.rs` (rules 1–22), `src/build.rs` (AST → noads), `tests/oracle/` (pdflatex `\showbox` oracle) |
| `folio-pdf` | the PDF writer: content streams, colour stack, font objects, images (PNG, JPEG, PDF pages via its own reader), links and named destinations, outlines | `src/content.rs`, `src/fonts.rs`, `src/images.rs`, `src/jpeg.rs`, `src/pdfread.rs` (SPEC §8, §8.2) |
| `folio-fonts` | font programs, clean-room (ADR-0012): `pdftex.map`/`.enc`, Type 1 parsing and subsetting, ToUnicode CMaps, PK fonts | `src/type1.rs`, `src/mapfile.rs`, `src/tounicode.rs`, `src/pk.rs` |
| `folio-bib` | in-process BibTeX 0.99d: `.bib` parser, `.bst` interpreter (byte-identical `.bbl`) | `src/interp.rs`, `tests/oracle/` |
| `folio-data` | data-file lookup, kpathsea-compatible but folio's own: the folio data tree, then an installed TeX Live (its `texmf.cnf`, else `kpsewhich`, else the standard roots), `ls-R`, PK resolutions, mktexpk, tracing | `src/lib.rs`, `src/tree.rs` (search), `src/cnf.rs`, `src/lsr.rs` (SPEC §8.1, ADR-0010/0011) |
| `folio-diag` | spans, the source map, the diagnostic **code registry**, rustc-style rendering | `src/codes.rs`: every new diagnostic gets a code here |
| `folio-cli` | the `folio` binary: orchestration, \input/.sty/.bbl splicing, flags, and the §9.3 fallback (`--fallback=auto|never|pdflatex`: an installed `pdflatex`/`pdftex`, else W0802 and the native compile) | `src/main.rs`, `tests/fallback.rs` |
| `folio-testkit` | test helper: skip, or fail in CI, when TeX inputs are missing | — |
| `xtask/` | CI gates, conformance harness, dist/release, fuzz, bench | `src/ci.rs`, `src/conform/`, `src/dist/` |

### "I want to…"
- **Support a new LaTeX package.**
  1. Add an entry to `folio-syntax/src/manifest.rs`, with a `.sig` file for its commands.
  2. Choose a path:
     - for simple packages, let them execute in the class-author subset (`execute: IfFound`);
     - otherwise, write a native module: a `Package` impl in `folio-doc/src/packages.rs`, plus handlers in `build.rs` (or `build/<pkg>.rs`, the pattern ADR-0008 is moving toward).
  3. Lower everything to existing tree and IR nodes.
  4. Add a golden doc in `crates/folio-doc/tests/golden/`; a test enforces that every native package has one.
- **Support a new document class** (or a style that sets the whole page, like ICML's): write a native class module, never rely on executing a big `.cls`.
  1. Add a manifest entry in `folio-syntax/src/manifest.rs` (kind `Class`, `module: true`; `requires` lists the packages the class loads) and a `signatures/<class>.sig` for its commands.
  2. Add a `ClassModule` setup fn in `folio-doc/src/classes.rs` and register it in `CLASSES` (or `PACKAGE_MODULES` for a package). It is data: size table, lengths (geometry, `\topskip`, `\footins`, `@footnoterule`, list/display/float skips), value macros (fonts, float fractions), `\@startsection` styles, counter formats, packages to load, caption setup, page style. `build.rs::apply_class_module` feeds it into the same channels a class-author `.cls` uses. Take the numbers from a pdflatex probe (`\typeout{\the\textwidth}`…) and the `.cls`.
  3. Title block, abstract and caption layouts are `ClassStyle` kinds, typeset in `folio-doc/src/typeset/titles.rs` (calibrate the skips against pdflatex with `pdftotext -bbox`). Class commands (`\institute`, `\affiliation`, …) are cases in `build.rs`.
  4. Add a golden doc `crates/folio-doc/tests/golden/cls_<name>.tex` and a `tests/dist/common_class_<name>.tex`; add the class's `.bst`/fonts to `dist/selection.txt`.
- **Change line breaking, hyphenation or microtype:** `folio-layout/src/linebreak.rs`, `hyph*.rs`, `microtype.rs`. Guard each change with `tests/layout.rs`, which checks line breaks against pdflatex.
- **Change tables or tcolorbox:** tables are `folio-doc/src/typeset/table.rs` (array.sty templates, booktabs, colortbl backgrounds; spec tests in `tests/tables_boxes.rs`), multirow/adjustbox/`\shortstack`/tcolorbox layout `typeset/boxes.rs`, tcolorbox keys and styles `build/boxes.rs`.
- **Change float or page placement:** `folio-doc/src/typeset/pages.rs` and `spec/floats.md`. The page loop (`Loop`) feeds the TeX page builder (`folio-layout/src/page.rs`, which pauses after every fired column so the loop can act as `\output`) and ships *columns*: in two-column mode (SPEC §6.3 item 5, floats.md §F.9) the first column waits for the second, `double_page` pairs them under the `\@topnewpage` box and the `figure*` floats, `start_dbl` places deferred double-column floats. `multicols` is split and balanced in `Loop::multicol`; submission line-number rulers are `Engine::page_ruler`.
- **Change math:** `folio-math`. The oracle test must stay at 100%: regenerate with `FOLIO_ORACLE_REGEN=1`.
- **Add a diagnostic:** register its code in `folio-diag/src/codes.rs`; W/E ranges are documented there.
- **Need a TeX data file (font, .fd, .bst, patterns)?** Add it to `dist/selection.txt`, then run `cargo xtask dist manifest` and `cargo xtask dist check`. Licences must pass the allow-list.
- **Check fidelity against pdflatex:** run `cargo xtask conform`, then compare page images with `pdftoppm -r 40`. Measure text similarity as the word-sequence ratio on `pdftotext` output. A `tools/sim.py`-style script is easy to recreate.
- **Release:** follow `RELEASING.md`. Versions: semver `0.1.0-alpha.N` maps to Debian `0.1.0~alphaN`, and the APT suite is `alpha`. The public APT repo is the separate repo `Flecart/folio-apt` (`~/folio-apt/publish.sh`). Signing uses the maintainer's local GPG key; it needs an unlocked gpg-agent, so ask the user to cache the passphrase first.

## Current state (keep this section short; details live in ROADMAP.md)
- **Released:** `0.1.0-alpha.1` (2026-11-05). It is installable via APT from https://flecart.github.io/folio-apt (suite `alpha`). The workspace version is `0.1.0-alpha.2` (unreleased).
- **Conformance:**
  - The corpus is 28 docs, graded A 12 / B 2 / C 14 / F 0. Geomean about 20x faster than pdflatex, at about 0.24x its RSS.
  - The maintainer's NeurIPS paper comes out at 49 of 49 pages, with word similarity 0.988, in about 1 s against pdflatex's 12.4 s per run.
- **alpha.2:**
  - done: no slimtex dependency (ADR-0011): own lookup, `folio-fonts`, own PDF reader, pdflatex fallback and oracle; output pixel-identical to alpha.1's; hyperref links per line with named destinations (`section.2`, `cite.key`);
  - done: two-column output (`\twocolumn[top]`, `figure*`, per-column footnotes), `multicols` balancing, native class modules for IEEEtran, acmart (+ aamas), llncs, elsarticle, revtex4-2 and ICML's style, conference submission rulers (ICLR/ICML), makecell; package code fails fast (per-package budgets).
- **Known gaps:** TikZ, beamer, biblatex/biber, `listings`, and expl3-heavy packages. These are SPEC §9.3; the paths are fallback or best-effort. Class modules model only the tested options (IEEEtran `conference`, acmart `sigconf`, elsarticle `preprint`, revtex `aps,prl`); acmart math stays CM (newtxmath not mapped); revtex's endnote-footnotes, `\balance`, `\marginpar` and todonotes drawing are missing; a float ending mid-paragraph waits for the paragraph end (D-019). Word similarity on two-column output should be measured per column (pdftotext merges columns).
- **Repos:** `Flecart/folio` (private, this one) and `Flecart/folio-apt` (public: APT repo and releases).
