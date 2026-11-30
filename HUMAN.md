# HUMAN.md — what the maintainer has to check or decide

Agents write here only what they cannot do themselves: decisions, keys, publishing, and
reviews that need a person. Delete an item when it is done. (Agent orientation is in
AGENTS.md; this file is the human's queue.)

## Publishing and keys (blocked on you)

- [ ] **Data packs (ADR-0013).** folio can download TeX files on demand. Until a release
      index is published the pack tier stays off (no trusted key in `dist/packs-pin.txt`).
      To turn it on (full steps in RELEASING.md, "Data packs"):
  1. `minisign -G -p folio-packs.pub -s ~/.minisign/folio-packs.key` (with a password).
  2. Cross-sign `folio-packs.pub` with GPG key B894…74E8, publish both in folio-apt, and
     add the `key <base64>` line to `dist/packs-pin.txt`.
  3. Decide and create the public repo **Flecart/folio-data** (GitHub release assets,
     about 1.06 GB for one TeX Live version). Optional second mirror: Cloudflare R2.
  4. Download the frozen tlpdb and the run-file containers (about 1.3 GB), then
     `cargo xtask dist packs --tlpdb … --tlnet … --minisign-key … --pin`; review
     `summary.txt` and the pin diff.
  5. Upload with `gh release create` per directory of `target/packs/tl2023.1/site/`.
- [x] **Release 0.1.0-alpha.2.** Done 2026-11-30 (signed tag on 82ab22c, published to folio-apt). When the tree is green: cache the gpg passphrase in a real
      terminal (`export GPG_TTY=$(tty); echo test | gpg --clearsign -u B894610BF670F51C24A645CB5480C67127C874E8`),
      then the signed tag `v0.1.0-alpha.2` and `~/folio-apt/publish.sh '0.1.0~alpha2' <dir>`.
- [ ] **Project page (after making the repository public).** The page is an Astro site in
      `site/` (`npm ci && npm run build` → one self-contained `site/dist/index.html`; every
      number comes from `site/src/data/measurements.ts`). `.github/workflows/pages.yml` builds
      it on pull requests and deploys from main, skipped while the repository is private.
      Settings → Pages → Source: "GitHub Actions", then `gh workflow run pages`; it is served at
      <https://flecart.github.io/folio/>. Refresh the measurements first (`cargo xtask goal`,
      `cargo xtask goal --corpus`; the page's figures are from 2026-11-30, 82ab22c).
- [ ] **CI secret.** `SLIMTEX_TOKEN` is no longer used (slimtex was removed in alpha.2); you
      can delete it from the GitHub repository secrets.

## Decisions

> **Decided 2026-11-14 (maintainer), not yet implemented:**
> - Fetching from data packs stays **on by default** (item removed).
> - **biber:** the CLI runs biber by default when it is on `PATH` and the document has no
>   `.bbl` (folio writes the `.bcf`; the library stays hermetic).
> - **pgfplots and forest:** route documents with an `axis` or `forest` environment to the
>   §9.3 fallback now (support.rs); native subsets later, in maintenance mode.
> - classicthesis and D-038: no decision yet (development paused).

- [ ] **D-043: `\renewcommand` of an unknown `\the..`/`@` name is no error.** Counter
      representations (`\thetheorem`, hyperref's `\theHsection`) and class internals
      (`\@makefntext`) are defined by code folio runs natively, so E0202 on them was noise
      in 13 arXiv papers. The cost: a typo in such a name is no longer reported. Keep, or
      narrow it (e.g. only names of known counters)?
- [ ] **Pseudocode beyond algorithmicx's basics.** `algorithm2e` (5 corpus papers:
      `\KwIn`, `\eIf`, `\tcp`, vertical block lines) and algorithmicx's `\algdef` block
      definers are not supported (SPEC §5.8). Worth a native module next?
- [ ] **TikZ: pgfplots.** TikZ pictures are now drawn natively (SPEC §5.11, ADR-0015), but
      pgfplots `axis` environments are left empty (their room kept, W0301), and
      `pgfplots` stays an unknown package, so `--fallback=auto` does not send such
      documents to pdflatex. Decide: route documents with an `axis` to the §9.3 fallback
      (support.rs), or start a native pgfplots subset (axes, ticks, `\addplot
      coordinates`/functions) on top of the TikZ module.
- [ ] **TikZ: forest trees.** The `forest` package (pgf trees with automatic packing,
      `for tree={..}` styles, `edge path`s) is `ignored` in the manifest: its `forest`
      environments are typeset as unknown environments (the bracket code as text), and
      the package does not trigger `W0114`, so `--fallback=auto` keeps such documents
      native. arxiv/2510.15476v6 draws its three taxonomy figures with it (G3 outlier p4,
      goal:g3-blocked). Decide: route documents with a `forest` environment to the §9.3
      fallback (support.rs), or a native subset (bracket syntax, `grow`, `parent anchor`,
      `edges`, node styles) on the TikZ module. (G3 outliers round.)
- [ ] **Review ADR-0015** (a second vector primitive, `Whatsit::Stroke`, in the layout IR
      contract of ADR-0006).

- [ ] **moderncv: native module or fallback?** The templates set's moderncv (and
      europecv, newlfm) still give W0114. moderncv's look is its style files (classic,
      casual, banking, oldstyle, fancy) and FontAwesome icons; a small module could do
      `\cventry`/`\cvitem` as a two-column layout and `\makecvtitle` for one style only.
      Left to the fallback for now (exam got a native module: `packages/exam.rs`). Decide
      whether CVs matter enough for a moderncv module. Books round 2 looked again: the
      corpus template uses the `casual` style (title in the footer, fontawesome icons for
      every `\social`), `\cvitemwithcomment`, `\cvdoubleitem`, `\cvlistdoubleitem`, the
      skill matrix (`\cvskillentry`, `\cvskillhead`), `cvcolumns` and the letter
      environment; a faithful class is closer to 800–1000 lines than a few hundred (only
      `classic` with `\cventry`/`\cvitem` would not match this template), so it stays with
      the fallback.
- [ ] **Check the two `@undefined`/requires behaviour changes** (SPEC §4.1, §5.8): `book`
      no longer has a built-in `abstract` environment (a book may define one; `\begin{abstract}`
      without a definition now warns W0002, as LaTeX errors, but is still set), and loading a
      package runs its manifest `requires`' load hooks (17 golden tree snapshots list the
      extra packages, e.g. `amstext`, `url`).
- [ ] **Package commands used without `\usepackage` (ADR-0008 item 7).** Module commands
      work whether or not the package was loaded (`\cref` without cleveref). Keep that
      silent (today), or warn once per package ("`\cref` used without cleveref")? A
      warning changes the diagnostics of corpus documents that rely on a class loading
      the package.

- [ ] **Run biber when a document needs it?** biblatex documents that ship no `.bbl`
      (the cleanthesis and classicthesis templates) get no bibliography in folio (D-211:
      folio reads biber's `.bbl` but runs no external programs, ADR-0005). The CLI could
      run `biber` when biber is on `PATH` and the document has no `.bbl`, as the §9.3
      fallback driver already does after pdflatex (`folio-cli/src/latexmk.rs`) — but
      biber needs a `.bcf` control file, which folio would have to write — or folio
      could stay hermetic and only warn. Decide:
      opt-in flag, default on in the CLI, or never. (G3 round 2.)
- [ ] **classicthesis: native module?** `classicthesis.sty` (with
      classicthesis-arsclassica, eulervm, typearea, mparhack, ..) exceeds the package
      expansion limits as a whole: `bisect-package` finds no single culprit (lines
      220–564: typearea, the paper and font setup, titlesec chapter/part layout), so the
      style is dropped and the document comes out in plain KOMA-Script layout (36 vs 41
      pages, books/classicthesis in goal:g3-blocked). Decide: a native module (spaced small
      capitals, its chapter/part pages and margins, as for tufte), a larger budget for
      such styles, or leave it to the §9.3 fallback. (G3 outliers round.)
- [ ] **File inclusion at expansion time? (D-038)** `\input`/`\include`/`\import`/`\subfile`
      are spliced before parsing; file names are expanded with the parameterless macros
      defined so far (`\input{\olpath/sty/x}` works). Splicing commands that only a macro
      produces are not seen: the Open Logic book wraps `\subfile` in its own `\olimport`
      (xparse), so its 1000-page body is not read. Reading files when the expander meets
      them (the expander parsing a second source into its arena) would fix this class of
      documents; it touches the expander's single-AST design and needs an ADR. Keep the
      splice-first design, or schedule the expander change?

- [ ] **Flat memory for long books: streaming layout?** (docs/MAINTAINABILITY.md wave 3,
      "Streaming layout"). folio holds the whole document's layout until the end, so a
      1000-page book peaks at ~200 MB (pdflatex ~71 MB; folio is already 2x faster).
      Streaming pages to the PDF writer would make memory flat, but page building reads a
      few settings (`\parskip`, `\footnoterule`, footnote skip) at their end-of-document
      values today; streaming reads them where they are in effect, as LaTeX does. That is
      a behaviour change needing an ADR. Schedule it?

- [ ] **Review ADR-0016 (package-author API, proposed).** `docs/PACKAGES.md` +
  `packages/api.rs`; decide whether to accept it and when to run the planned migration of
  the existing modules (ADR-0016 "Later"), and whether module-owned `.sig` files
  (`Module::signatures`, generated by a test) should become the rule.

## Reviews

- [ ] **Licences of the math font setups' files (SPEC §6.5, mathfonts round).** The core
      data tree now takes the newtx files acmart's math reads (`dist/licenses.tsv` row:
      tlpdb `lppl1.3` and the README cover the TeX support files; the outlines carry their
      sources' notices: LibertineMath* "Libertine font Copyright Philip Poll" (GPL/OFL),
      tx* "Version 3.x, GPL", stxscr STIX (OFL)) and txfonts' `txsyc` (GPL). Two packages
      wait for you, listed in `dist/pending-licence.txt` (`dist check` skips the documents
      that need them; delete the line when decided): **newtx's NewTX\* fonts** ("Derived
      from TX fonts and GNUFreeFont, GNU 3.0": GPL-3, not on the allow-list; acmart's
      virtual math fonts read their metrics, so from the data tree alone acmart's math
      falls back to Computer Modern with a warning) and **rsfs** (tlpdb `other-free`, no
      licence text; mathptmx's virtual math fonts read `rsfs10.tfm`). Either add the
      licence (allow-list entry or licence text + row, then the files in
      `dist/selection.txt`) or leave them to the data packs.

- [ ] **Licence.** `crates/folio-doc/src/microtype.rs`, the font-expansion code in
      `crates/folio-layout/src/font.rs` and `vf.rs` are derived from pdfTeX (GPL). Fine under
      the current GPL-2.0-or-later; they block any future relicence unless rewritten.
- [ ] **Visual check of the private papers.** Side-by-side PNGs of folio vs pdflatex are
      produced by `cargo xtask conform --visual --sbs DIR`; the NeurIPS/ICML/ICLR ones live
      only in the session scratchpad (never in the repo). Look at ICLR p29+ (breakable
      tcolorbox) and ICML pp 3–7, 17–23 (page breaks), the largest remaining differences.
- [ ] **Corpus licences.** `tests/corpus-sets/*.toml` records each document's licence and
      where it was verified (`licence_source`). Only metadata is committed, never sources;
      spot-check a few entries before making the repository more widely known. New sets
      (2026-11-06): `journals` (13 TL 2023 doc-archive templates: IEEEtran, acmart,
      elsarticle, AMS, REVTeX; LPPL, llncs CC-BY-4.0) and `templates` (8: moderncv, europecv,
      exam, tikzposter, newlfm, cleanthesis from TL 2023; the MIT `kks32/phd-thesis-template`).
- [ ] **Decide: `--fallback=auto` on unsupported classes** (SPEC §9.3, W0114). A document
      whose class folio has no module for (moderncv, exam, tikzposter, ...) or whose class
      code ran only in part now goes to pdflatex under `auto`. Keep, or make it a warning
      only?
- [ ] **Your archived paper copies are stale** (papers agent, 2026-11-06): six of the
      archived paper variants no longer compile with pdflatex against the current shared
      body (packages the body now uses are not loaded, a duplicate definition, an old path),
      and one copy needs its project root next to it. Fix them if you still want them as
      references; folio was measured on the seven papers that build.
- [ ] **Decide: a native ACL style module?** `acl.sty` runs in the class-author subset
      now with its title box, abstract, captions and bibliography right; its `\And` author
      separator (a box split across macros, D-050) and the review-mode line numbers
      (`lineno`) are not. A native module (like ICML's) would fix both; worth it for *ACL papers?
- [ ] **Link clicking in a real viewer** (pdf.js / Okular / Evince) on one of your papers:
      the tests check link targets with mutool, not a click in a browser.

- [ ] **beamer themes: review the look** (ADR-0014). folio ships beamer's themes as its own
      theme files (`crates/folio-doc/src/packages/beamer/themes/`, data read off TeX Live's
      beamer; LPPL/GPL dual-licensed source). Check that shipping these statements is fine
      licence-wise, and look at a few side-by-sides (`target/corpus/sbs/beamer/`): shadings
      are flat strips and navigation symbols are not drawn — acceptable?


## Machine

- [ ] **Disk.** /home was full (746 MB free) during the 2026-11-05 runs; three stale
      `~/folio/target-*` build trees were deleted. `~/folio/target` is ~23 GB and the
      session scratchpad (~31 GB, on /tmp) can be deleted once the session ends.
      `cargo clean` is always safe.
