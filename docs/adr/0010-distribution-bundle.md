# ADR-0010: A self-contained distribution with its own data tree
Status: accepted (2026-11-05)

**Context.** Users want to install folio as a `.deb` or a tarball without TeX Live,
which is bloated: this machine has 3.2 GB in `/usr/share/texlive`, 387 MB in
`/usr/share/texmf` and 287 MB in `/var/lib/texmf`. Even the smallest comparable set of
Debian packages is about 230 MiB installed (texlive-base, -binaries, -latex-base,
-latex-recommended, -fonts-recommended, cm-super, lmodern). Folio does not run TeX
macros, so it needs only a small part of TeX Live's *data*: fonts, metrics, `.fd`
files, patterns and BibTeX styles. Until now every lookup went through the system's
kpathsea configuration.

## Evidence: what folio reads
`folio --trace-files` logs every lookup: format, name, tree and path
(`folio_data::Search`). That covers the layout `FileResolver`, the font backend's
`FontFiles`, the bibliography `Locator`, the `\IfFileExists` oracle and the package
loader. A trace was taken of three sets: all 28 corpus documents; 17 common-paper
documents in `tests/dist`; and the user's NeurIPS paper. The common-paper documents
cover article, report and book; OT1 and T1; lmodern; times, helvetic, courier and
mathptmx; amsmath, amssymb and amsthm; graphicx; hyperref; booktabs; xcolor;
tcolorbox; geometry; natbib with 11 standard `.bst` files; and babel with
english/german/french/italian.

The traces hit **275 distinct files, 7.6 MB in total**, not counting TeX Live's 5.4 MB
`pdftex.map`:
- 137 TFM and 15 VF files: CM, AMS, EC, LM, Adobe/URW Times/Helvetica/Courier/Dingbats, bbm;
- 78 Type 1 outlines;
- 5 encodings;
- `pdftex.map`;
- 19 `.fd` files;
- 4 pattern files;
- 11 `.bst` files;
- `glyphtounicode.tex`, `microtype.cfg` and `mt-ptm.cfg`;
- 2 bbm PK fonts.

**No TeX Live `.sty` or `.cls` is executed.** Every package these documents use is
either native or listed `Execute::Never` in the manifest (§5.8). Only the paper's local
`neurips_2026.sty` runs in the class-author subset. So the data tree ships no
`.sty`/`.cls` files, and the long tail of executed packages is left to the system tree.

## Decision

### 1. Tiers
Tiers are defined by `dist/selection.txt`: rules, first match wins.
`cargo xtask dist manifest` turns the rules into `dist/manifest.tsv`. For every file it
records the tier, the TeX-Live-relative path, the size, an FNV-64 hash, the TL package,
the Debian licence and the tlpdb catalogue licence. Each tier picks complete families,
not only the traced files, so that the next document with `\Large` text or a bold-italic
heading does not miss a size.

| tier | package | contents | files | size |
|---|---|---|---|---|
| core | `folio` (`/usr/share/folio/texmf`) | see below | 2455 | 36.4 MiB |
| extra | `folio-fonts-extra` (`/usr/share/folio/texmf-extra`) | see below | 1120 | 45.5 MiB |

**Core contents:**
- CM TFMs and AMS (OFL) outlines and metrics;
- the complete EC distribution;
- the cm-super subset;
- LM: T1, TS1 and OT1 metrics, math metrics, all outlines;
- URW Times, Helvetica, Courier, Dingbats and Symbol, with PSNFSS metrics and VFs;
- `8r.enc`;
- `.fd` files;
- bbm TFMs and 13 generated PK fonts;
- 12 languages of patterns;
- the standard and natbib `.bst` files;
- `glyphtounicode.tex`;
- microtype `.cfg` files;
- a generated `pdftex.map`.

**Extra contents:**
- the rest of cm-super (all shapes and sizes);
- every LM encoding;
- Palatino, New Century Schoolbook, Bookman, Avant Garde and Zapf Chancery.

The largest core items are:
- cm-super: 17.2 MB, 119 outlines;
- LM: 10.9 MB;
- the AMS outlines: 3.9 MB;
- EC: 2.7 MB, 1241 files;
- the German patterns: 0.5 MB.

**cm-super is the hard choice.** The whole of it is 58 MB, and T1 without lmodern
needs it. The core holds the ten common shapes (rm, bx, ti, sl, cc, tt, ss, sx, si, bi)
at the twelve standard sizes (5pt to 24.88pt): 17 MB. The rest, 41 MB, would more than
double the package for rare shapes such as `sfxc` or `sfvi`, so it goes to
`folio-fonts-extra`. If a document uses one of those shapes without the extra package,
the result is warning `W0801`, which names the missing outline. It never produces
silently different output.

**Package sizes (x86_64):**
- `folio_0.1.0_amd64.deb`: 30.5 MiB, 41 MiB installed. The stripped binary is 4.9 MB.
- `folio-0.1.0-x86_64-linux.tar.zst`: 30.5 MiB.
- `folio-fonts-extra`: 41 MiB.

Type 1 outlines are encrypted, so zstd barely compresses them.

### 2. Lookup policy (SPEC §8.1)
Trees are searched in this order:
1. the folio data tree, then its add-on trees;
2. the system TeX Live, unless `--no-system-texmf` or `FOLIO_SYSTEM_TEXMF=never`.

If neither has the file, warning `W0801` names the missing fonts, encodings, maps, PK
fonts and styles, and says how to get them (`folio-fonts-extra`, TeX Live packages,
`--data-dir`).

The data tree is discovered in this order:
1. `--data-dir`;
2. `$FOLIO_DATA`;
3. `<exe>/../share/folio/texmf`;
4. `/usr/share/folio/texmf`.

`folio --version` and `folio doctor` show the trees in use.

**Map files add up.** The first `pdftex.map` is read. When a font has no entry in it, the
later trees' maps are merged in with `\pdfmapfile{+..}` semantics, so a system-tree font
still gets its map entry.

**No `texmf.cnf` is needed.** A data tree's configuration is built in
(`folio_data::bundle_cnf_lines`) and read by folio's own kpathsea-compatible resolver
(SPEC §8.1, ADR-0011): no `texmf.cnf` is looked for and no `PATH` is probed for it, and
the tree's `ls-R` (2.5k entries) is indexed in memory.

`folio_data::bundle_cnf_lines` sets every path variable to `.:!!<tree>/...`, so lookups
use the shipped `ls-R` and never scan the disk. Under strace, a bundle-only run of the
whole corpus opens nothing outside the tree, the document's directory and the C
runtime. It does not even probe for a file elsewhere.

### 3. The fallback engine
The §9.3 fallback is an installed `pdflatex` (ADR-0011; until alpha.1 it was slimtex,
which needed `pdflatex.fmt` and a TeX Live as well). Without one it is unavailable. Folio then reports `W0802` with the reason and compiles natively, as with
`--fallback=never`. It never crashes and never exits early.

### 4. Licences
Only files under these licences are bundled, all redistributable:
- LPPL 1.3c+;
- GUST Font License (LPPL-based);
- GPL-2+;
- OFL 1.1;
- the Knuth-style "unmodified copies" terms (CM, `hyphen.tex`, the standard `.bst` files);
- MIT/Expat and BSD-3 (patterns);
- the free bbm and EC notices.

The licences are checked in `xtask/src/dist/manifest.rs`: every TL package needs a row
in `dist/licenses.tsv`, which was checked against the file headers and not just the
tlpdb catalogue. `cargo xtask dist` writes `/usr/share/doc/<package>/copyright` in
Debian's machine-readable format, using `dist/licenses/*.txt` for the licence texts.

Findings:
- **EC** (`ec`, catalogue "other-free"). `copyrite.txt` allows redistributing unchanged
  files *only together with every file listed in `00files.txt`*. The core therefore
  ships the complete EC distribution: METAFONT sources and documentation, not only the
  TFMs (+1.2 MB).
- **LPPL and GFL works shipped in part** (lm, psnfss, latex, natbib, microtype). A
  partial copy is a Derived Work under LPPL clause 2. Condition 6d is met by the
  copyright file, which says where the complete work is (CTAN, TeX Live 2023). No file
  is modified.
- **`8r.enc`** is catalogued under dvips as "other-free". Its header declares it part
  of the PSNFSS bundle, so it is treated as LPPL.
- **The generated `pdftex.map`** contains lines from TL's updmap output for the bundled
  fonts, which come from GPL, LPPL, OFL and GFL packages. Its copyright entry lists all
  four licences.
- **Excluded:** every `.bst` outside base and natbib, because the 16 MB of styles have
  mixed and sometimes unclear terms. The long tail comes from TeX Live. Nothing that
  folio reads for the traced documents had to be excluded.

### 5. Provenance and refresh
- The manifest records the source: TeX Live 2023, tlpdb revision 70616. The
  `FOLIO-DATA` marker in each tree carries the same.
- Debian does not install `texlive.tlpdb`. Use the frozen one for the release:
  `https://ftp.math.utah.edu/pub/tex/historic/systems/texlive/2023/tlnet-final/tlpkg/texlive.tlpdb.xz`.
- `cargo xtask dist` copies from the local TeX Live, Debian's split trees included.
  Debian's gzipped documentation is decompressed, so each tree file is byte-identical to
  TeX Live's. The build fails if any file's size or hash differs from the manifest,
  unless `--allow-drift` is given.
- PK fonts are generated with `mf` and `gftopk` at `SOURCE_DATE_EPOCH`, so they are
  reproducible.

**To refresh to a new TeX Live release:**
1. install it;
2. fetch its `texlive.tlpdb`;
3. run `cargo xtask dist manifest --tlpdb <file>`;
4. review the `manifest.tsv` diff (new files, new licences);
5. run `cargo xtask dist check`;
6. commit the manifest.

### 6. Build and validation
- `cargo xtask dist` builds the release binary. It then assembles the trees, writing
  `ls-R`, the marker, the cut `pdftex.map` and the PK fonts, and writes
  `target/dist/folio-<v>-<arch>-linux.tar.zst` (`.tar.gz` without zstd) and
  `folio_<v>_<arch>.deb`, plus the same two for `folio-fonts-extra`.
- The `.deb` is built with `dpkg-deb --build` from a generated `DEBIAN/control`; there
  is no cargo-deb.
- `Depends` is computed from `readelf -d` and `objdump -T`: `libc6`, `libgcc-s1`.
- `Suggests: texlive-latex-base` (and `folio-fonts-extra`). There is no TeX Live
  dependency.
- Formats are modules behind the `formats::Format` trait, so rpm or a Homebrew tarball
  is one more module.
- `cargo xtask dist check` is the CI gate. It compiles `tests/corpus`, `tests/dist` and
  any `--doc` from the core tree only, with an empty environment, a temporary `HOME`
  and `--no-system-texmf`. It fails on `W0801` or a fatal exit.
- When TeX Live is installed, `dist check` also compiles each document with TeX Live.
  It fails if a file that TeX Live provided was missing from the tree. That is how it
  caught `microtype.cfg`, which a concurrent change started reading. It also reports
  the documents whose PDFs differ.
- **Result on 2026-11-05.** All 46 documents (the corpus, `tests/dist` and the paper)
  were compiled from the `.deb` in a rootless `ubuntu:24.04` podman container with no
  TeX Live and `--network=none`. Every PDF is byte-identical to the one the
  TeX-Live-backed folio makes on the host.

## Consequences
- The binary is built on Ubuntu 24.04, so the package needs glibc ≥ 2.39 (Debian trixie,
  Ubuntu 24.04). Building in an older container would widen this; that is not done yet.
- A new kind of lookup, or a new native module that reads a data file, must be added to
  `selection.txt`. The gate fails until it is.
- The bundle Kpse honours `TEXINPUTS` and the other path variables from the environment,
  as kpathsea does.

## Rejected
- **cm-super whole in core:** +41 MB for rare shapes. It is in the extra package instead.
- **Only the traced files:** the result is too brittle (one new size and the font is
  missing).
- **A folio-specific index format:** `ls-R` is what kpathsea reads; folio-data indexes
  it without disk scans.
- **Depending on Debian's `texlive-*` packages:** that is the bloat this ADR removes.
- **Shipping TeX Live `.sty` files "just in case":** the trace shows none are executed.
  The ones that would be executed are exactly the ones folio cannot promise to handle.

## Possible improvement (not needed)
An option to ignore the process environment for fully hermetic trees. Today `TEXINPUTS`
and similar variables still apply to the bundle tree, as in kpathsea.

## Amendment (2026-11-05): the system tree is lazy
With slimtex's mmapped `ls-R` and map caches gone (ADR-0011), a default install with TeX
Live present read and indexed TeX Live's 5 MB `ls-R` and 5.4 MB `pdftex.map` on every
run, even when the data tree had every file: the empty article went from 7.5 MB peak RSS
(data tree only) to 17 MB. Now (SPEC §8.1):
- a tree is initialised at the first lookup that reaches it; the system tree is reached
  only by a lookup the data trees miss;
- the later trees' `pdftex.map` are looked up only when a font misses the first map, and
  not for a font a data tree ships as PK bitmaps (bbm);
- a VF (and microtype's `mt-<family>.cfg`) is looked up in the data trees only when its
  TFM (`microtype.cfg`) came from one, so the VF probe of every non-virtual font does not
  reach TeX Live;
- `ls-R` and `.map` files are indexed in one pass through a 64 KiB buffer, keeping only
  name hashes, interned directories and line offsets (TeX Live's `ls-R`: about 2.7 MB of
  index instead of 11 MB; its map: 0.8 MB instead of 7 MB).
- Indexing on several threads was tried and rejected: the first thread a process spawns
  takes glibc's allocator off its single-threaded fast path for the rest of the run,
  which cost a long document (`99_stress`) 8% more than the parallel index saved.
- No on-disk cache was added (ADR-0005). A TeX-Live-only run of the empty article stays
  about 10 ms slower than alpha.1 with slimtex's mmapped caches (parsing 10 MB of text),
  at the same peak RSS; on real documents the difference is within noise.
