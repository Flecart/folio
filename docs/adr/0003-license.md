# ADR-0003: License
Status: accepted (2026-11-05); amended 2026-12-02 (relicence to MIT OR Apache-2.0)

folio is **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE.md`). The files
that follow GPL sources are the exception: they stay **GPL-2.0-or-later** (`COPYING`).

## History

Until 0.1.0-alpha.1 folio had to be GPL-2.0-or-later: it linked `slimtex-fonts` and
`slimtex-images`, ports of GPL pdfTeX code. Since ADR-0011 folio has no slimtex
dependency; lookup, fonts and images are clean-room code written from specifications.
The 2026-11-05 provenance audit found that some folio code still follows GPL sources,
so the licence stayed GPL-2.0-or-later.

## Decision (2026-12-02)

The maintainer, the author of folio's code, relicenses it under **MIT OR Apache-2.0**,
the usual Rust dual licence. The GPL-derived files are not relicensed: they keep
GPL-2.0-or-later and say so in their `//!` headers:

- `folio-layout/src/microtype.rs`: a port of pdftex.web's protrusion and expansion
  routines;
- `folio-layout/src/font.rs`: its font-expansion helpers (`auto_expand_font`,
  `get_expand_font`) follow pdftex.web; the whole file stays GPL until they are rewritten;
- `folio-layout/src/linebreak.rs`: its protrusion and expansion parts (`total_pw`, margin
  kerns, `hpack` with `subst_ex_font`) follow pdftex.web; the rest follows tex.web;
- `folio-layout/src/vf.rs` and `folio-pdf/src/content.rs`: pdfTeX's `do_vf`;
- `folio-bib/src/names.rs`: follows web2c's `bibtex.ch`, whose terms are not settled;
  treated as GPL until they are.

So `folio-layout`, `folio-pdf` and `folio-bib` declare
`(MIT OR Apache-2.0) AND GPL-2.0-or-later`. The `folio` binary links them, so as a whole
it is distributed under GPL-2.0-or-later; its Debian copyright file says
`(Expat or Apache-2.0) and GPL-2+`. It also links Apache-2.0 code (`ring`, through the
pack fetcher), which is compatible with GPLv3 only, so in effect the binary is
distributable under GPLv3 or later. The other crates are MIT OR Apache-2.0 and can be
used alone under those terms.

Code that follows tex.web or bibtex.web is under Knuth's and Patashnik's terms
(redistribution and modification allowed, a modified program must not be called
TeX/BibTeX). Those terms allow a permissive licence with attribution (`NOTICE.md`).

The beamer theme files (`folio-doc/src/packages/beamer/themes/`) are derived from
beamer, which is LPPL or GPL at the user's choice. folio now uses them under
LPPL-1.3c-or-later instead of the GPL (their `NOTICE.md`).

## Consequences

- New code is MIT OR Apache-2.0. Don't port GPL code (ADR-0007, ADR-0012: clean-room
  from specifications). A GPL-derived file must be listed in `NOTICE.md` and here.
- `deny.toml` allows only permissive licences for dependencies, with folio's three
  mixed crates as exceptions. A GPL or LGPL dependency would make all of folio GPL
  again, so it is not allowed.
- To make the `folio` binary entirely permissive, rewrite the six files above from
  documentation (`vftype.web`, the pdfTeX manual, bibtex.web) and settle `bibtex.ch`.
  Then drop the exceptions: here, in `NOTICE.md`, in the three crates' `Cargo.toml`, in
  `deny.toml`, and the GPL part of the binary's Debian copyright entry
  (`xtask/src/dist/release.rs`).
