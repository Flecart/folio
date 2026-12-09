<p align="center">
  <img src="docs/assets/folio-logo.svg" width="96" height="96" alt="folio logo">
</p>

<h1 align="center">folio</h1>

<p align="center">
  <a href="https://github.com/Flecart/folio/actions/workflows/ci.yml"><img src="https://github.com/Flecart/folio/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/Flecart/folio-apt/releases"><img src="https://img.shields.io/github/v/release/Flecart/folio-apt?include_prereleases&label=release" alt="Latest release"></a>
  <a href="https://github.com/Flecart/folio-apt"><img src="https://img.shields.io/badge/apt-Debian%2012%2B%20%7C%20Ubuntu%2022.04%2B-a81d33" alt="APT: Debian 12+, Ubuntu 22.04+"></a>
  <a href="https://pypi.org/project/folio-tex/"><img src="https://img.shields.io/pypi/v/folio-tex?include_prereleases&label=pypi%20folio-tex&color=3775a9" alt="PyPI: folio-tex"></a>
  <a href="NOTICE.md"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="Licence: MIT OR Apache-2.0"></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.86-orange" alt="Rust 1.86"></a>
</p>

folio is a LaTeX-document compiler written in Rust. It reads the LaTeX you already
write and produces the PDF in **one run**: cross-references, citations, the BibTeX
bibliography, the index and glossaries are resolved inside a single invocation, with
no `.aux` round-trips. It ships its own fonts and data, so it needs no TeX Live.

> **Alpha.** folio already compiles most real papers, theses and slides, but expect
> rough edges and breaking changes between alpha releases. Please report documents it
> gets wrong.

## Speed

Measured on 2026-11-30 with 0.1.0-alpha.2, minimum of 3 warm runs per engine, on an
Intel i7-1280P (method: [docs/GOAL.md](docs/GOAL.md)).

| | folio | pdflatex |
|---|---|---|
| Six conference papers (33–49 pages), one run | 0.6–0.9 s | 10.6–12.9 s (**16.5×** slower, geometric mean) |
| 49-page paper, final references | 0.70 s, one run | 42 s: three runs plus BibTeX (**~60×**) |
| 99-document corpus (papers, books, theses, slides) | **9.6×** faster, geometric mean | |
| Parallel throughput, complete builds of the six papers (14 cores) | **~190 papers/min** at 4 jobs, ~350 MB in all | ~9–11/min at 12 jobs, ~1.2 GB (3 runs each, BibTeX not counted) |
| Peak memory, corpus geometric mean | **0.52×** pdflatex's | long books use more |
| Install size | 56 MB, fonts and data included | TeX Live: several GB |

## Install

Debian 12+ and Ubuntu 22.04+, amd64:

```sh
curl -fsSL https://flecart.github.io/folio-apt/folio-archive-keyring.gpg | sudo tee /etc/apt/keyrings/folio.gpg >/dev/null
echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/folio.gpg] https://flecart.github.io/folio-apt alpha main" | sudo tee /etc/apt/sources.list.d/folio.list
sudo apt update && sudo apt install folio
```

Signing key fingerprint: `B894 610B F670 F51C 24A6 45CB 5480 C671 27C8 74E8`.

Or from PyPI, on any x86-64 Linux with glibc 2.35+. The wheel carries the binary and
its data and pulls in the extra fonts (`folio-tex-fonts-extra`); `pip install --no-deps
folio-tex` skips them; from 0.1.0-alpha.3 the files a document needs are then fetched
on demand (earlier releases need TeX Live for them):

```sh
pipx install --pip-args=--pre folio-tex      # or: uv tool install --prerelease=allow folio-tex
```

Other Linux distributions, the source tarball and signed checksums are on the
[releases page](https://github.com/Flecart/folio-apt/releases). More in the
[APT repository's README](https://github.com/Flecart/folio-apt).

## Use

```sh
folio paper.tex      # writes paper.pdf
folio doctor         # shows the fonts and data trees folio uses
```

If TeX Live is also installed, folio uses it for files missing from its bundle, and
`--fallback=auto` hands documents folio cannot handle (for example, a class it has no
module for) to pdflatex.

## Compatibility

folio uses TeX's own algorithms and parameters (Knuth–Plass line breaking, TeX's math
layout, the same fonts and hyphenation patterns), so its pages are close to
pdflatex's but not bit-identical:

- the six test papers have pdflatex's page count, and 97.6–99.2% of their paragraphs
  break at the same words;
- 79 of the 81 compared corpus documents are within one page of pdflatex;
- generated test documents (floats, spacing, chapters, paragraphs, math) mismatch in at
  most 2% of cases.

folio is not a TeX emulator: it accepts the LaTeX authoring language with a few
consistent rules of its own, listed in [spec/DEVIATIONS.md](spec/DEVIATIONS.md). Not
supported yet: pgfplots and forest, XeLaTeX/LuaLaTeX documents (fontspec, OpenType),
running biber (an existing `.bbl` is read), `filecontents`, `\qedhere`.

## Building and contributing

```sh
cargo build --release            # Rust 1.86 (rust-toolchain.toml)
cargo xtask ci                   # the quality gates, as CI runs them
```

Start with [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) (orientation,
hard rules, where code lives). The behaviour is specified in
[spec/SPEC.md](spec/SPEC.md); decisions are in [docs/adr/](docs/adr/); writing a
package module is described in [docs/PACKAGES.md](docs/PACKAGES.md); releases in
[RELEASING.md](RELEASING.md).

Report bugs and package requests with the issue templates; report security problems
privately, as [SECURITY.md](SECURITY.md) describes.

## Licence

folio is licensed under either of the **MIT licence** ([LICENSE-MIT](LICENSE-MIT)) or
the **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
A few files still follow GPL sources (pdfTeX's microtype and virtual-font code, web2c's
`bibtex.ch`) and stay under the GNU General Public License, version 2 or later
([COPYING](COPYING)) until they are rewritten, so the `folio` binary as a whole is
distributed under the GPL; [NOTICE.md](NOTICE.md) lists them. The TeX data files bundled
in the release packages are unmodified TeX Live 2023 files under their own licences
(LPPL, GPL, OFL, GUST, Knuth and others), listed in `dist/manifest.tsv` and
`dist/licenses.tsv`. The beamer theme files in
`crates/folio-doc/src/packages/beamer/themes/` are derived from beamer's and are under
the LPPL (see the `NOTICE.md` there).

Unless you state otherwise, a contribution you submit for inclusion in folio is
dual-licensed as above, with no additional terms or conditions.
