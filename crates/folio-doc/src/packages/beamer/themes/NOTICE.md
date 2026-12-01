# beamer theme files: origin and licence

The `*.sty` files in this directory are derived from the theme files of the
**beamer** LaTeX class (`beamertheme*.sty`, `beamercolortheme*.sty`,
`beamerfonttheme*.sty`, `beamerouterthemes*.sty`), as distributed in TeX Live 2023.
folio keeps the parts its native beamer module builds (SPEC §5.10, ADR-0014):
the `\use..theme` combinations, `\setbeamercolor`, `\setbeamerfont` and
`\defbeamertemplate` definitions. The rest of each file is dropped.

beamer is

    Copyright 2003--2007 by Till Tantau
    Copyright 2010 by Vedran Miletić
    Copyright 2011--2013,2015 by Vedran Miletić, Joseph Wright
    Copyright 2015-- by Joseph Wright and the beamer contributors

and may be distributed and/or modified under the LaTeX Project Public License
and/or the GNU General Public License (beamer's `LICENSE.md`). folio uses these
files under the **LaTeX Project Public License, version 1.3c or later**
(`dist/licenses/LPPL-1.3c+.txt`; <https://www.latex-project.org/lppl/>). They are
modified works in the sense of LPPL clause 6: the files have other names than
beamer's `beamer*theme*.sty`, this notice records that and how they were changed,
and the unmodified originals are available from the source below.
They are not under folio's own licence (MIT OR Apache-2.0, `NOTICE.md` at the root).

beamer's source: <https://github.com/josephwright/beamer>, and on CTAN at
<https://ctan.org/pkg/beamer>.
