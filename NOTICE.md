# folio: licence notice

folio is licensed under either of

- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)), or
- the MIT licence ([LICENSE-MIT](LICENSE-MIT)),

at your option, **except for the files listed below**. Unless you state otherwise, a
contribution you submit for inclusion in folio is dual-licensed as above, with no
additional terms or conditions.

## Files under the GNU General Public License, version 2 or later

These files follow GPL sources (the 2026-11-05 provenance audit, ADR-0003) and stay
under **GPL-2.0-or-later** ([COPYING](COPYING)) until they are rewritten from
documentation. Each says so in its `//!` header.

| file | follows |
|---|---|
| `crates/folio-layout/src/microtype.rs` | pdftex.web: character protrusion and font expansion |
| `crates/folio-layout/src/font.rs` | pdftex.web: the font-expansion helpers (`auto_expand_font`, `get_expand_font`) |
| `crates/folio-layout/src/linebreak.rs` | pdftex.web: the protrusion and expansion parts of line breaking (`total_pw`, margin kerns, `hpack` with `subst_ex_font`); the rest follows tex.web |
| `crates/folio-layout/src/vf.rs` | pdftex.web: `do_vf` |
| `crates/folio-pdf/src/content.rs` | pdftex.web: `do_vf` (virtual-font packets in the page content) |
| `crates/folio-bib/src/names.rs` | web2c's `bibtex.ch` (status not settled; treated as GPL until it is) |

So the crates `folio-layout`, `folio-pdf` and `folio-bib`, and any binary that links
them (the `folio` command), are distributed under
`(MIT OR Apache-2.0) AND GPL-2.0-or-later`: as a whole, under the GPL.

## Other third-party material

- Code that follows tex.web and bibtex.web is used under Knuth's and Patashnik's terms
  (copying and modification permitted; a modified program must not be called TeX or
  BibTeX). folio is neither.
- The beamer theme files in `crates/folio-doc/src/packages/beamer/themes/` are derived
  from beamer's and are under the LaTeX Project Public License 1.3c or later (see the
  `NOTICE.md` there).
- The TeX data files of the release packages and data packs are unmodified TeX Live
  files under their own licences (`dist/manifest.tsv`, `dist/licenses.tsv`).
