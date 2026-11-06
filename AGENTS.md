# folio: orientation for agents and new sessions (AGENTS.md)

folio is a spec-first LaTeX-*document* compiler in Rust. It compiles real papers to PDF in a single invocation: one run, no `.aux` round-trips, no external bibtex. It is about 10–20x faster than pdflatex and needs no TeX Live, because it ships its own data tree. It has best-effort compatibility with the LaTeX authoring language, and **its own consistent semantics**; it is not a TeX emulator.

This file follows the AGENTS.md convention, so any coding agent reads it. Keep it current when you change the layout of the code or the rules.

Read these in order before changing anything substantial:
1. `ROADMAP.md`: phases, the decisions log, and the **session log** (newest first). The session log tells you what is in flight.
2. `spec/SPEC.md`: normative behaviour. `spec/DEVIATIONS.md` lists deliberate differences from LaTeX.
3. `docs/CODEMAP.md` (every source file and what it owns; start here to find where a change goes), `ENGINEERING.md` (quality gates), `CONTRIBUTING.md` (workflow, golden snapshots), `docs/MAINTAINABILITY.md` (refactor plan, waves 1–3).
4. `docs/adr/`: architecture decisions. Don't re-litigate an accepted ADR without a new ADR.
5. `RELEASING.md`: how releases are built and published.

## Hard rules
- **Spec first.** A behaviour change updates `spec/SPEC.md` (and `DEVIATIONS.md` if it departs from LaTeX) in the same commit. Tests are spec-traced: test names start with `s<sec>_<sub>_`, or carry a `SPEC §x.y` comment. `cargo xtask spec-coverage` enforces this.
- **Format only what you changed:** `rustfmt <file>`, or `cargo xtask ci` (its fmt gate passes `-p` per member). Avoid a bare `cargo fmt`: in a shared working tree it reformats other agents' files. There are no path or git dependencies (ADR-0011).
- **slimtex is unrelated now.** folio no longer depends on it (ADR-0011); don't modify `~/slimtex`, and don't port code from it or from pdfTeX/kpathsea: new backend code is clean-room, from specifications (ADR-0007, ADR-0012).
- **Golden snapshots** (`crates/folio-doc/tests/golden/`, 113 files) are deliberately brittle. Regenerate them only for intended behaviour changes, and explain each changed doc in the commit message. Review with `cargo insta review`, or with `INSTA_FORCE_PASS=1`; see CONTRIBUTING.md.
- **The IR contract (ADR-0006):** every match on `folio_layout::Node` or `Whatsit` is exhaustive, with no `_ =>`. New variants must be layout *primitives*, never package-specific. When you add one, extend the contract test in `crates/folio-pdf/tests/pdf.rs`. Vector graphics go through `Whatsit::Fill` (a filled path of lines and Bézier curves in its own colour; tcolorbox frames, TikZ fills) and `Whatsit::Stroke` (the same path stroked with a width, caps, joins and dashes; ADR-0015).
- **Lints:** `unsafe` is forbidden; clippy pedantic runs with `-D warnings`; MSRV is **1.86**, pinned in `rust-toolchain.toml`. Pin new dependencies to versions that build on 1.86, and keep them licence-compatible: `cargo xtask deny` checks this against `deny.toml`.
- **Hermetic libraries (ADR-0005):** no hidden caches or subprocesses by default. Only the CLI opts in.
- **No network in tests or gates (ADR-0013):** the CLI fetches data packs on demand by default. Anything that runs the `folio` binary in a test, `dist check` or a harness sets `FOLIO_PACKS=never` (or `FOLIO_OFFLINE=1` with a prepared cache, as `crates/folio-cli/tests/packs.rs` does). Never publish packs or indexes; RELEASING.md "Data packs" is the maintainer's step.
- **Private data:** the maintainer's real test papers live outside the repo. Never copy a private paper, its `.bib` files, or anything derived from one (text, names, titles) into the repo, its tests, or a release artifact. The public source tarball is built from the repo.
- **Commits:** follow conventional commits, and make no Claude co-author or "Generated with" trailers. The pre-commit hook (`.githooks/pre-commit`, installed by `cargo xtask install-hooks`) runs the gates. When several agents work in parallel, the coordinating session commits; agents don't.
- **HUMAN.md is the maintainer's queue.** Anything only a person can do (keys, publishing, a decision, a review) goes there as a checkbox item, not in a report that scrolls away.

## Commands
```sh
cargo xtask ci                 # all gates: fmt, clippy, test (FOLIO_REQUIRE_TEXLIVE=1), doc, fuzz check, spec-coverage, codemap, deny
cargo xtask codemap            # regenerate docs/CODEMAP.md after changing a file header or adding a file
cargo xtask conform --no-record  # corpus vs pdflatex: grades A/B/C/F, plus speed and RSS (use --record only on a clean tree)
cargo xtask conform --visual --sbs DIR  # + per-page visual-difference flags (informational) and side-by-side PNGs
cargo xtask corpus all all      # real-document corpus: sets arxiv/books/beamer/journals/templates (tests/corpus-sets/*.toml, sources cached in ~/.cache/folio/corpus/<set>) -> target/corpus/report.md; `cargo xtask arxiv <cmd>` = `corpus arxiv <cmd>`
cargo xtask dist check         # the corpus compiles from the folio data tree alone (no TeX Live)
cargo xtask dist               # build the .deb/.tar.zst packages -> target/dist/
cargo xtask dist release       # reproducible release build -> target/release-artifacts/<ver>/ (see RELEASING.md)
cargo xtask dist packs --tlpdb F [--tlnet DIR] [--test-key] [--pin]  # data packs + index -> target/packs/<ver>/ (ADR-0013)
cargo build --release -p folio-cli && target/release/folio doc.tex   # writes doc.pdf
folio doctor                   # which data tree, fallback tree and fallback engine are in use
folio fetch [--lock] doc.tex   # fetch the data packs a document needs; folio fetch --locked; folio cache list|verify|gc
folio --timings --trace-files doc.tex   # per-stage times; every data file looked up
```

## Pipeline and where code lives
`.tex` → **syntax** (lex, parse, expand) → **doc** (document tree, packages, classes) → **typeset** (paragraphs, math, floats, pages; fixpoint over page refs) → **layout IR** → **pdf**

| Crate | Owns | Start reading at |
|---|---|---|
| `folio-syntax` | lexer, parser, AST, macro expander, command signatures, **package manifest** | `src/manifest.rs` (every known package/class), `signatures/*.sig` (argument signatures), `src/expand/` (`cond.rs`, `kernel.rs`, `package.rs` for the class-author `.sty` subset, SPEC §5.8) |
| `folio-doc` | document model, builder (kernel commands), **package and class modules** (`packages/`, registry ADR-0008; beamer in `packages/beamer/`), NFSS fonts, counters/refs, bibliography wiring, the **typesetter**, the fixpoint | `src/packages/mod.rs` (`Module`, `MODULES`, dispatch), `src/build.rs` (commands → tree; the kernel match), `src/class.rs` + `src/classes.rs` (native class layout data), `src/packages/bookclass/` (memoir, KOMA-Script, amsbook), `src/inputs.rs` (`\input`/`\import`/`\subfile` splicing), `src/typeset/{mod,blocks,inline,pages,titles,table}.rs`, `src/resolve.rs` (§7 fixpoint) |
| `folio-layout` | the **IR** (nodes, whatsits), TFM/VF fonts, Knuth–Plass line breaking, hyphenation, microtype, the page builder | `src/node.rs` (IR contract doc), `src/linebreak.rs`, `src/page.rs`, `src/output.rs` |
| `folio-math` | TeX Appendix G math layout, math fonts, mathcodes, amsmath displays | `src/engine.rs` (rules 1–22), `src/build.rs` (AST → noads), `tests/oracle/` (pdflatex `\showbox` oracle) |
| `folio-pdf` | the PDF writer: content streams, colour stack, font objects, images (PNG, JPEG, PDF pages via its own reader), links and named destinations, outlines | `src/content.rs`, `src/fonts.rs`, `src/images.rs`, `src/jpeg.rs`, `src/pdfread.rs` (SPEC §8, §8.2) |
| `folio-fonts` | font programs, clean-room (ADR-0012): `pdftex.map`/`.enc`, Type 1 parsing and subsetting, ToUnicode CMaps, PK fonts | `src/type1.rs`, `src/mapfile.rs`, `src/tounicode.rs`, `src/pk.rs` |
| `folio-bib` | in-process BibTeX 0.99d: `.bib` parser, `.bst` interpreter (byte-identical `.bbl`) | `src/interp.rs`, `tests/oracle/` |
| `folio-data` | data-file lookup, kpathsea-compatible but folio's own: the folio data tree, then the **pack cache** (read-only: index lookup, records pack misses), then an installed TeX Live (its `texmf.cnf`, else `kpsewhich`, else the standard roots), `ls-R`, PK resolutions, mktexpk, tracing | `src/lib.rs`, `src/tree.rs` (search), `src/packs.rs` (index format, pack tier), `src/cnf.rs`, `src/lsr.rs` (SPEC §8.1, ADR-0010/0011/0013) |
| `folio-packs` | data packs, CLI side only (ADR-0013): canonical tar, gzip, SHA-256, Minisign index verification, the pin (`dist/packs-pin.txt`), the content-addressed cache, `folio.lock`, HTTPS fetch (`ureq`+rustls, feature `net`) | `src/lib.rs`, `src/cache.rs`, `src/trust.rs`, `src/net.rs` |
| `folio-diag` | spans, the source map, the diagnostic **code registry**, rustc-style rendering | `src/codes.rs`: every new diagnostic gets a code here |
| `folio-cli` | the `folio` binary: orchestration, \input/.sty/.bbl splicing, flags, and the §9.3 fallback (`--fallback=auto|never|pdflatex`: an installed `pdflatex`/`pdftex`, else W0802 and the native compile); data packs: fetch-and-recompile on pack misses, `--offline`, `folio fetch`, `folio cache` | `src/main.rs`, `src/packs.rs`, `tests/fallback.rs`, `tests/packs.rs` |
| `folio-testkit` | test helper: skip, or fail in CI, when TeX inputs are missing | — |
| `xtask/` | CI gates, conformance harness, dist/release, fuzz, bench | `src/ci.rs`, `src/conform/`, `src/dist/` |

## Work from the docs, not by reading code
Reading code to find out *where* a change goes is the expensive path; the docs answer it.
1. **Find the file** in `docs/CODEMAP.md`: every source file with one line saying what it owns (files over 2000 lines are marked large: navigate those by their item docs). It is generated from the files' `//!` headers (`cargo xtask codemap`; `ci` fails when a header is missing or the map is stale).
2. **Find the recipe** in "I want to…" below. A recipe names every file a change of that kind touches, in order.
3. **Read only** that file's `//!` header and the items it names; `cargo doc --no-deps --open` gives the item docs.
4. **When you learn something the docs did not tell you, fix the docs in the same change:** the file's `//!` header (then `cargo xtask codemap`), a recipe here, or SPEC.md. A header says what the file owns, its SPEC sections, its entry points, and what it does *not* own (with the file that does).

### Parallel work zones
Agents can work in parallel without conflicts when each stays in one zone. A zone owns its files outright; the shared files below take only *additive* edits.

| zone | owns |
|---|---|
| syntax | `folio-syntax/src/{lexer,parser,expand}/` |
| one package or class | its module under `folio-doc/src/packages/<name>` (+ its `.sig`, golden doc, spec tests) |
| document model | `folio-doc/src/{build.rs,build/,tree.rs,counters.rs,dims.rs,nfss.rs,inputs.rs}` |
| typesetting | `folio-doc/src/typeset/` (`blocks` headings/lists/floats, `pages` page loop, `table`, `inline`, `titles`) |
| layout | `folio-layout` (line breaking, page builder, fonts, IR) |
| math | `folio-math` |
| output | `folio-pdf`, `folio-fonts` |
| bibliography | `folio-bib`, `folio-doc/src/bib.rs` |
| data and CLI | `folio-data`, `folio-packs`, `folio-cli`, `xtask/src/dist/` |
| tooling | `xtask/src/{ci,conform,corpus,codemap}.rs` |

Shared files, additive edits only (add your line or arm; don't reorder, reformat or rewrite others'): `packages/mod.rs` (`MODULES`, `State`), `folio-syntax/src/manifest.rs`, `folio-doc/src/tree.rs` (`Node`), `folio-diag/src/codes.rs` (take the next free code in your range), `spec/SPEC.md` (your section), `spec/DEVIATIONS.md` (next D- number; check for collisions at merge), `ROADMAP.md` (a new session-log entry at the top), `HUMAN.md`. A change to the IR (`folio-layout/src/node.rs`) or to the parser's fences needs an ADR and is never done in parallel.

### "I want to…"
- **Support a new LaTeX package** (ADR-0008, SPEC §5.8).
  0. **Start with `docs/PACKAGES.md`** (ADR-0016, the package-author guide) and `cargo xtask new-package <name>`: it writes the module file, its `MODULES` line, the manifest row, the `.sig` (generated from the module's `signatures`) and a golden document. Handlers then need only `use super::api::prelude::*;` (`packages/api.rs`: arguments, options, output nodes, counters, diagnostics, typed state `state::<T>(b)` without a `State` field, whole-document scans) and are tested in one line with `crate::testing::compile_body(..)`; `cargo xtask package-check <name>` compares the golden document with pdflatex. The steps below are what the scaffold does, for packages it does not fit (directories, classes).
  1. Identity: a row in `folio-syntax/src/manifest.rs` (`native(name, sig!("name"), &[requires])`) and `signatures/<name>.sig` for its argument signatures. That is all a package needs whose commands only take arguments; for simple packages you may instead let the `.sty` execute in the class-author subset (no row: `execute: IfFound`).
  2. Behaviour: one module in `folio-doc/src/packages/` — a file `<name>.rs`, or a directory `<name>/` with `mod.rs` (the declaration), `build.rs`, `typeset.rs` — plus its line in `packages::MODULES` (and `mod <name>;` above it). Lower everything to existing tree nodes; a new tree node (with its typesetter arm and a `typeset.rs` mounted by `#[path]` in `typeset/mod.rs`) only when no existing node fits, and never a new layout-IR variant (ADR-0006). Typed state goes in `packages::State` (`b.pkg.<name>`). A small complete example is `packages/graphicx.rs`:
     ```rust
     pub(crate) const MODULE: Module = Module {
         packages: &["graphicx"],                            // manifest names
         commands: &[(&["includegraphics"], includegraphics), (&["scalebox"], scalebox)],
         ..Module::EMPTY                                      // + load, environments, preludes, ...
     };
     fn scalebox(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
         // read call.cmd.args, push tree nodes to out
         true                                                 // false: not mine, pass it on
     }
     ```
     A package whose commands are mostly macros over a few layout primitives can ship that macro layer as TeX: `preludes: &[("name", include_str!("name.tex"))]` is spliced after the `\usepackage` like a package file and runs in the class-author subset, so documents can `\renewcommand` its keywords (`packages/algorithmic/`: algorithmic, algorithmicx/algpseudocode, algcompatible over five `\FolioAlg..` primitives).
     `load: Some(f)` reads `\usepackage` options (`packages/page.rs`, `fonts.rs`); `defined_environment` serves environments the document defines through the package (`\newtcolorbox`); `any_command` is for dispatch not by name (beamer overlays) — avoid it. The `packages::tests` check the module against the manifest and the kernel.
  3. Add a golden doc in `crates/folio-doc/tests/golden/`; a test enforces that every native package has one.
- **Support a new document class** (or a style that sets the whole page, like ICML's): write a native class module, never rely on executing a big `.cls`.
  1. Add a manifest entry in `folio-syntax/src/manifest.rs` (kind `Class`, `module: true`; `requires` lists the packages the class loads) and a `signatures/<class>.sig` for its commands.
  2. Add a `ClassModule` setup fn in `folio-doc/src/classes.rs` and register it in `CLASSES` (or `PACKAGE_MODULES` for a package, like ICML's: its commands are `packages/icml.rs`). It is data: size table, lengths (geometry, `\topskip`, `\footins`, `@footnoterule`, list/display/float skips), value macros (fonts, float fractions), `\@startsection` styles, counter formats, packages to load, caption setup, page style. `build.rs::apply_class_module` feeds it into the same channels a class-author `.cls` uses. Take the numbers from a pdflatex probe (`\typeout{\the\textwidth}`…) and the `.cls`.
  3. Title block, abstract and caption layouts are `ClassStyle` kinds, typeset in `folio-doc/src/typeset/titles.rs` (calibrate the skips against pdflatex with `pdftotext -bbox`). Class commands (`\institute`, `\affiliation`, …) are handlers in `packages/titleblock.rs` (add the class to its `packages`).
  4. Add a golden doc `crates/folio-doc/tests/golden/cls_<name>.tex` and a `tests/dist/common_class_<name>.tex`; add the class's `.bst`/fonts to `dist/selection.txt`.
- **Support a book-family class** (one laid out as `book`/`report`/`article` plus its own data, like memoir or KOMA-Script): add it to `packages/bookclass/mod.rs` `lookup` (base class, defaults, option parsing), its geometry/size table/heading styles there, its document commands in `packages/bookclass/build.rs` and the module's tables (layout and style commands accepted silently: `MEMOIR_STYLE`, `KOMA_STYLE`), family-specific chapter heads and page styles keyed by `ClassInfo::family` in `typeset/blocks.rs`/`pages.rs`; manifest entry with `requires` `book`/`report` and a `.sig`; a golden `cls_<name>.tex`.
- **Fix a mode error (`E0110` `_`/`^` outside math, `&` outside alignment) that a user macro causes:** the argument's mode comes from where its `#n` is used in the body (`folio-syntax/src/parser/defs.rs::register_command`: `text_args`/`math_args`/`lenient_args`, param bits in `parser/mod.rs::param_node`); label/key arguments are lenient through `@lenient`/`@larg=` in the `.sig` files (`\ref`, `\hyperref`, `\@namedef`). Aliases (`\renewcommand\cite{\citep}`) take the target's signature (`defs.rs::alias_entry`). Bodies that only open or close an environment (`\be`/`\ee`) are opener regions: `parser/mod.rs::opener_region` (parse mode) and `expand/mod.rs::run_stack`/`close_region` (splice into the environment). SPEC §4.1, §4.2.
- **Support a package whose commands are macros over a few layout primitives** (pseudocode, keyword-heavy styles): ship the macro layer as TeX in the module (`Module::preludes`, spliced by `packages/splice.rs` after the `\usepackage`, transitively for `requires`) and implement only the primitives natively; example `packages/algorithmic/` (SPEC §5.8).
- **Change line breaking, hyphenation or microtype:** `folio-layout/src/linebreak.rs`, `hyph*.rs`, `microtype.rs`. Guard each change with `tests/layout.rs`, which checks line breaks against pdflatex.
- **Change TikZ** (SPEC §5.11): `folio-doc/src/packages/tikz/`. `build.rs` reads a picture's statements from the AST (the body is `@foreign`: TikZ code parsed as text; tokens, styles, `\foreach`, typed keys `Opt`, beamer overlays) into a `Picture` tree node; `typeset.rs` evaluates coordinates (`math.rs`: pgfmath), typesets node texts, computes shapes, anchors, paths, arrow tips and pgf's bounding box, and emits an hbox of `Fill`/`Stroke` whatsits and text boxes. Spec tests in `tests/tikz.rs`; compare sizes against pdflatex with `\setbox0\hbox{\tikz..}\typeout{\the\wd0}`.
- **Change tables or tcolorbox:** tables are `folio-doc/src/typeset/table.rs` (array.sty templates, booktabs, colortbl backgrounds; spec tests in `tests/tables_boxes.rs`), multirow/adjustbox/`\shortstack`/tcolorbox layout `packages/boxes/typeset.rs`, tcolorbox keys and styles (and `\tcbsubtitle`) `packages/boxes/build.rs`.
- **Change code listings (`listings`):** keys, styles, languages and the lexer that splits lines into keyword/comment/string pieces are `folio-doc/src/packages/listings/build.rs`; line boxes, fixed columns, `breaklines`, numbers, frame and background fills are `packages/listings/typeset.rs`; `\lstinputlisting` is spliced in `lib.rs::inline_inputs`. Spec tests in `tests/fidelity.rs` (with the `\flushbottom`, float-page, list and theorem spacing tests).
- **Change float or page placement:** `folio-doc/src/typeset/pages.rs` and `spec/floats.md`. The page loop (`Loop`) feeds the TeX page builder (`folio-layout/src/page.rs`, which pauses after every fired column so the loop can act as `\output`) and ships *columns*: in two-column mode (SPEC §6.3 item 5, floats.md §F.9) the first column waits for the second, `double_page` pairs them under the `\@topnewpage` box and the `figure*` floats, `start_dbl` places deferred double-column floats. `multicols` is split and balanced in `Loop::multicol`; submission line-number rulers are `Engine::page_ruler`.
- **Change math:** `folio-math`. The oracle test must stay at 100%: regenerate with `FOLIO_ORACLE_REGEN=1`.
- **Add a diagnostic:** register its code in `folio-diag/src/codes.rs`; W/E ranges are documented there.
- **Need a TeX data file (font, .fd, .bst, patterns)?** Files of redistributable TeX Live packages already come from the data packs on demand (ADR-0013). Add a file to the offline bundle only when common documents need it: `dist/selection.txt`, then `cargo xtask dist manifest` and `cargo xtask dist check`. Licences must pass the allow-list. A package the packs leave out for its licence (W0806) can be added with a hand-checked row in `dist/licenses.tsv`, then a new index version.
- **Change the data packs:** the pack/index builder is `xtask/src/dist/packs.rs`, the index reader and pack tier `folio-data/src/packs.rs`, the client `folio-packs` and `folio-cli/src/packs.rs`. A change to what is packed is a new index version (indexes are immutable); rebuild with `cargo xtask dist packs ... --pin` and review the `dist/packs-pin.txt` diff.
- **Run the corpus without disturbing other sessions:** `cargo xtask corpus <set> run [IDS..] --no-build --bin FILE` writes `run/<key>/` in the cache; point `FOLIO_CORPUS_CACHE` at a private dir whose `<set>/{src,ref,dl}` are symlinks to `~/.cache/folio/corpus/<set>/*` so references are shared and runs are not. A run keeps only `run/<key>/ex/folio.pdf` and `result.json` (similarity, pages, diagnostics); the reference PDF is `ref/<key>/work/<main>.pdf` (`main` in `ref/<key>/meta.json`).
- **An environment whose body is another language** (TikZ): signature flag `@foreign` (parsed, no mode errors, no unknown-command warnings) and `@in=ENV` for commands that exist only inside it (`sigtable.rs` header, SPEC §2.5).
- **Fix a book page-count difference:** find the first page where folio and the reference diverge: for each reference page, look up its first words in folio's `pdftotext` stream and print the folio page whenever the drift (folio page − ref page) changes; a jump marks the cause, a slow creep is spacing. Compare that page pair with `pdftoppm -r 50` side by side, and baselines with `pdftotext -bbox` (line pitch: `\linespread`, `\parskip`; text block: geometry). Usual causes and where they live: a package read as text (`W0001` in `run/<id>/folio.out`: add its `.sig`, e.g. `bookmark.sig`), a `.sty` executed only in part (`W0113`: a native module, e.g. `packages/misc.rs` nextpage), lists of contents (`typeset/blocks.rs::list_of`, the `ListCall` depth and title at the call), the index (`print_index`, two-column via `VItem::Columns`), chapter heads (`chapter_head`/`chapter_title`), glossaries (`packages/glossaries.rs`), margin notes (`margin_note`), `picture` (`packages/picture/`), breakable tcolorboxes (`VItem::Tcb`, split in `typeset/pages.rs`'s loop). Run one document with `FOLIO_PACKS=never folio --fallback=never` in a copy of `~/.cache/folio/corpus/<set>/src/<id>`; references are in `ref/<id>/work/`.
- **Check fidelity against pdflatex:** run `cargo xtask conform`, then compare page images with `pdftoppm -r 40`. Measure text similarity as the word-sequence ratio on `pdftotext` output. A `tools/sim.py`-style script is easy to recreate.
- **Release:** follow `RELEASING.md`. Versions: semver `0.1.0-alpha.N` maps to Debian `0.1.0~alphaN`, and the APT suite is `alpha`. The public APT repo is the separate repo `Flecart/folio-apt` (`~/folio-apt/publish.sh`). Signing uses the maintainer's local GPG key; it needs an unlocked gpg-agent, so ask the user to cache the passphrase first.

## Error containment (SPEC §10, D-034) — read before touching the parser
An error degrades locally; it never discards the document. The parser enforces this with *fences*:
- Every spliced package (`\FolioPackage`..`\FolioEndPackage`) and the `.bbl` (`\FolioRegion{bbl}`) is parsed as a contained region (`Parser::package_region`, `file_region`): the lexer is truncated at the region end (`Lexer::set_end`), so anything left open ends there. A package with an unclosed construct is dropped whole (definitions rolled back via `SignatureTable::checkpoint`/`rollback`, one W0113).
- `\begin{document}` is a synchronisation point (`Parser::document_sync`): open preamble constructs end at it; raw readers (`is_document_begin`) never consume it.
- Speculative parses (unknown `\if..` without `\fi`, unclosed `\iffalse`) go through `save_state`/`restore_state` in `parser/defs.rs`; new parser state that a parse can change must be added to `Saved`.
- Structural built-ins (`\begin`, `\end`, `\fi`, definers, ...) cannot be redefined (`Parser::is_structural`).
- Splices return a segment table (`folio_diag::SpliceMap`); the renderer maps spans back to the package/`.bbl` file.
- Guarded by `crates/folio-cli/tests/containment.rs` (pipeline invariant: pages + body words; add a fixture to `tests/containment/` for every new error class) and the `s10_*` proptests in `folio-syntax/tests/props.rs`.

## Current state (keep this section short; details live in ROADMAP.md)
- **Released:** `0.1.0-alpha.1` (2026-11-05). It is installable via APT from https://flecart.github.io/folio-apt (suite `alpha`). The workspace version is `0.1.0-alpha.2` (unreleased).
- **Conformance:**
  - The corpus is 28 docs, graded A 12 / B 2 / C 14 / F 0. Geomean about 20x faster than pdflatex, at about 0.24x its RSS.
  - The maintainer's NeurIPS paper comes out at 49 of 49 pages, with word similarity 0.988, in about 1 s against pdflatex's 12.4 s per run.
- **alpha.2:**
  - done: no slimtex dependency (ADR-0011): own lookup, `folio-fonts`, own PDF reader, pdflatex fallback and oracle; output pixel-identical to alpha.1's; hyperref links per line with named destinations (`section.2`, `cite.key`);
  - done: two-column output (`\twocolumn[top]`, `figure*`, per-column footnotes), `multicols` balancing, native class modules for IEEEtran, acmart (+ aamas), llncs, elsarticle, revtex4-2 and ICML's style, conference submission rulers (ICLR/ICML), makecell; package code fails fast (per-package budgets).
- **Data packs (ADR-0013):** implemented and validated end to end in a container without TeX Live (59 documents byte-identical to the TeX-Live-backed run). The pinned index `tl2023.1` is a *candidate* signed with a throwaway key; nothing is published (RELEASING.md "Data packs").
- **Unsupported classes (SPEC §9.3):** a class without a module, or whose `.cls` ran only in part, gives `W0114` and goes to pdflatex under `--fallback=auto` (`folio-doc/src/support.rs`, hook in `folio-cli/src/main.rs`).
- **beamer** (SPEC §5.10, ADR-0014): native class; frames expand to slides at build time (overlays, handout, notes, article mode), themes are folio's theme files in `folio-doc/src/packages/beamer/themes/` (beamer's template language), slides composed in `packages/beamer/typeset.rs`.
- **Performance:** books compile in one run faster than one pdflatex run (memoir manual 3.1 s vs 7.9 s, hott-book 3.7 s vs 10.6 s) at ~0.2–0.35 MB/page peak RSS (pdflatex: flat ~70 MB); what is left and why is in MAINTAINABILITY.md wave 3 "Streaming layout". Keep it: the kernel `SignatureTable`, typesetter `Lengths` and per-font lookups are shared/memoised, not cloned per call.
- **Books** (`cargo xtask corpus books`): native book-family classes (memoir with its layout commands, scrbook/scrreprt/scrartcl with typearea, amsbook; `packages/bookclass/`), `bk1x.clo` geometry, `\prevdepth` after `\clearpage`, expanded `\input` names, `import`/`subfiles`, user verbatim environments, `\string`, `\@ifnextchar\cs`, per-page `\pagecolor`, `fullpage`, `imakeidx`. Also native: glossaries/acronym (`packages/glossaries.rs`), `\marginpar`/`\marginnote`, `picture` (`packages/picture/`), breakable tcolorboxes, the exam class (`packages/exam.rs`), two-column indexes. Gaps: a `\subfile` inside a user macro (Open Logic, D-038), memoir's own glossary (`\printglossary` of its `.glo`), files written and read back (`\write` + `\input`: lshort's examples), the all-or-nothing package drop on expansion limits; moderncv/europecv/newlfm still go to the fallback (HUMAN.md).
- **Known gaps:** pgfplots, biblatex/biber, and expl3-heavy packages (`listings` and TikZ are native subsets, SPEC §5.8, §5.11). These are SPEC §9.3; the paths are fallback or best-effort. Class modules model only the tested options (IEEEtran `conference`/`journal` and the ieeeconf/ieeecolor variants, acmart `sigconf`, elsarticle `preprint`, revtex `aps,prl,reprint`); acmart math stays CM (newtxmath not mapped); revtex's endnote-footnotes, `\balance`, `\marginpar` and todonotes drawing are missing; a float ending mid-paragraph waits for the paragraph end (D-019). The corpus report gives two-column documents a column-order similarity too (`similarity_cols`).
- **Repos:** `Flecart/folio` (private, this one) and `Flecart/folio-apt` (public: APT repo and releases).
