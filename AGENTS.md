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
- **Never run `cargo fmt --all` or a bare `cargo fmt`.** While path or git dependencies exist, it can rewrite foreign trees. Use `cargo xtask ci` (its fmt gate passes `-p` per member) or `rustfmt <file>`.
- **Never modify `~/slimtex`.** It is a separate project; folio is dropping its dependency on it (alpha.2).
- **Golden snapshots** (`crates/folio-doc/tests/golden/`, 113 files) are deliberately brittle. Regenerate them only for intended behaviour changes, and explain each changed doc in the commit message. Review with `cargo insta review`, or with `INSTA_FORCE_PASS=1`; see CONTRIBUTING.md.
- **The IR contract (ADR-0006):** every match on `folio_layout::Node` or `Whatsit` is exhaustive, with no `_ =>`. New variants must be layout *primitives*, never package-specific. When you add one, extend the contract test in `crates/folio-pdf/tests/pdf.rs`.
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
| `folio-doc` | document model, builder, packages/classes, NFSS fonts, counters/refs, bibliography wiring, the **typesetter**, the fixpoint | `src/build.rs` (commands → tree; big `match`, see ADR-0008), `src/packages.rs`, `src/class.rs`, `src/typeset/{mod,blocks,inline,pages,table,boxes}.rs`, `src/resolve.rs` (§7 fixpoint), `src/paths.rs` (document-file search: project root, then main dir), `src/origin.rs` (parsed byte → file:line, for SyncTeX) |
| `folio-layout` | the **IR** (nodes, whatsits), TFM/VF fonts, Knuth–Plass line breaking, hyphenation, microtype, the page builder | `src/node.rs` (IR contract doc), `src/linebreak.rs`, `src/page.rs`, `src/output.rs` |
| `folio-math` | TeX Appendix G math layout, math fonts, mathcodes, amsmath displays | `src/engine.rs` (rules 1–22), `src/build.rs` (AST → noads), `tests/oracle/` (pdflatex `\showbox` oracle) |
| `folio-pdf` | the PDF writer: content streams, colour stack, images, links, outlines, SyncTeX records | `src/content.rs`, `src/images.rs`, `src/color.rs`, `src/synctex.rs` (§9.4) |
| `folio-fonts` | font programs: map/enc, Type 1 subsetting, ToUnicode, PK → Type 3 (replaces slimtex-fonts, alpha.2) | `src/lib.rs` |
| `folio-bib` | in-process BibTeX 0.99d: `.bib` parser, `.bst` interpreter (byte-identical `.bbl`) | `src/interp.rs`, `tests/oracle/` |
| `folio-data` | data-file lookup: the folio data tree, then an installed TeX Live, with tracing | `src/lib.rs` (SPEC §8.1, ADR-0010) |
| `folio-diag` | spans, the source map, the diagnostic **code registry**, rustc-style rendering | `src/codes.rs`: every new diagnostic gets a code here |
| `folio-cli` | the `folio` binary: orchestration, \input/.sty/.bbl splicing, fallback, flags | `src/main.rs` |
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
- **Support a new document class:** `folio-doc/src/class.rs` plus a manifest entry (kind `Class`). Model geometry, sizes, headings and the title block from the `.cls` and the pdflatex output.
- **Change line breaking, hyphenation or microtype:** `folio-layout/src/linebreak.rs`, `hyph*.rs`, `microtype.rs`. Guard each change with `tests/layout.rs`, which checks line breaks against pdflatex.
- **Change float or page placement:** `folio-doc/src/typeset/pages.rs` and `spec/floats.md`.
- **Change math:** `folio-math`. The oracle test must stay at 100%: regenerate with `FOLIO_ORACLE_REGEN=1`.
- **Add a diagnostic:** register its code in `folio-diag/src/codes.rs`; W/E ranges are documented there.
- **Need a TeX data file (font, .fd, .bst, patterns)?** Add it to `dist/selection.txt`, then run `cargo xtask dist manifest` and `cargo xtask dist check`. Licences must pass the allow-list.
- **Check fidelity against pdflatex:** run `cargo xtask conform`, then compare page images with `pdftoppm -r 40`. Measure text similarity as the word-sequence ratio on `pdftotext` output. A `tools/sim.py`-style script is easy to recreate.
- **Release:** follow `RELEASING.md`. Versions: semver `0.1.0-alpha.N` maps to Debian `0.1.0~alphaN`, and the APT suite is `alpha`. The public APT repo is the separate repo `Flecart/folio-apt` (`~/folio-apt/publish.sh`). Signing uses the maintainer's local GPG key; it needs an unlocked gpg-agent, so ask the user to cache the passphrase first.

## Current state (keep this section short; details live in ROADMAP.md)
- **Released:** `0.1.0-alpha.1` (2026-11-05). It is installable via APT from https://flecart.github.io/folio-apt (suite `alpha`).
- **Conformance:**
  - The corpus is 28 docs, graded A 12 / B 2 / C 14 / F 0. Geomean about 20x faster than pdflatex, at about 0.24x its RSS.
  - The maintainer's NeurIPS paper comes out at 49 of 49 pages, with word similarity 0.988, in about 1 s against pdflatex's 12.4 s per run.
- **In progress for alpha.2:**
  - removing the slimtex dependency (clean-room `folio-fonts`, own PDF reader, `texmf.cnf` reader, system-pdflatex fallback);
  - two-column layout plus native IEEEtran/acmart/llncs/elsarticle classes.
- **Known gaps:** TikZ, beamer, biblatex/biber, `listings`, and expl3-heavy packages. These are SPEC §9.3; the paths are fallback or best-effort.
- **Repos:** `Flecart/folio` (private, this one), `Flecart/folio-apt` (public: APT repo and releases), and `Flecart/slimtex` (private; the old dependency).
