# folio-doc progress (P3)

Tracked with `cargo xtask conform` (SPEC §9.2). Grades: A all checks, B compiles + text
+ structure, C compiles, F otherwise. `fb` = compiled by the §9.3 slimtex fallback
(`--fallback=auto`, the CLI default); those docs are not native results.

## Grade history

| step | A | ≥B | ≥C | F | notes |
|---|---|---|---|---|---|
| start (empty crate) | 0 | 0 | 0 | 28 | |
| first pipeline (tree, NFSS, paragraphs, lists, tables, floats, pages) | 2 | 5 | 22 | 6 | |
| same TFM at several sizes = one PDF font (folio-pdf fix) | 5 | 9 | 28 | 0 | |
| pdfTeX A4 media box, `\@arrayparboxrestore`'s `\sloppy`, page-number markers | 8 | 10 | 28 | 0 | |
| folio-math wired in (inline, displays, `align` rows) | 8 | 10 | 28 | 0 | 04 structure ok |
| footnote marks (`sup2` + `\scriptspace`), book page styles, native index | 10 | 13 | 28 | 0 | 05 A, 22/23 B |
| fancyhdr strut, `\newgeometry` keeps head sizes | 10 | 13 | 28 | 0 | 15 A |

## Per-document status (latest run)

| doc | grade | blocking issue |
|---|---|---|
| 01_plain_hello, 02_plain_tables_math | A (fb) | plain TeX: fallback by design (SPEC §0) |
| 03_article_minimal | A | |
| 04_amsmath | C | text order: pdftotext reading order of displays differs (vertical spacing details) |
| 05_hyperref | A | |
| 06_graphicx | C | `\rotatebox`/`\scalebox`/`angle=` not transformed; subfigure layout |
| 07_fonts_t1_utf8, 08_babel | A | |
| 09_xcolor | B | no colour in the IR (visual check) |
| 10_tikz, 11_pgfplots | C | TikZ not supported (phase 3); empty output |
| 12_tables | C | longtable: no head/foot repetition at page breaks; `\multirow` |
| 13_listings | C | listings formatting (keyword fonts, column spacing, line numbers) |
| 14_enumitem, 15_fancyhdr_geometry | A | |
| 16_natbib_bibtex, 17_biblatex_biber, 26_kitchen_sink | C | no bibliography (P5 / folio-bib) |
| 18_microtype | C (0.961) | no protrusion/expansion → different line breaks; `\textls` word split |
| 19_siunitx | C (0.911) | S-column alignment and reading order |
| 20_cleveref | A | |
| 21_multicol_footnotes | C | `multicols` and `\twocolumn` set in one column; `\marginpar` |
| 22_report_toc, 23_book_index | B | visual only |
| 24_beamer | C | no beamer class |
| 25_expl3 | A (fb) | expl3 is §9.3 |
| 27_errors | C | expect_fail: TeX's error recovery (math mode after `^`) not emulated |
| 99_stress | C (0.966) | float placement and display layout differ; pdflatex's 2-run TOC is unconverged |

## Next steps, by number of docs unblocked

1. Bibliography (natbib/bibtex, biblatex `.bbl`): 16, 17, 26.
2. Two-column output and `multicols` balancing: 21 (and arXiv papers).
3. Display spacing/reading order (folio-math displays + `\abovedisplayskip` logic): 04, 99, 26.
4. Box transformations (rotate/scale via PDF matrices) and colour in the IR: 06, 09 (A).
5. longtable page-break heads/feet: 12. listings: 13. microtype: 18.

## P5e: boxes, floats, tables, bibliography wiring (NeurIPS paper target)

Paper: `main.tex` (pdflatex reference 49 pages, 12.4 s, 100 MB). `proxy.tex` is the same
paper with `neurips_2026.sty` replaced by its geometry/parskip/float settings, to measure
P5e independently of the `.sty` work (P5c). Similarity = word-sequence ratio vs
`ref.pdf` (pdftotext, words ≥ 3 letters).

| step | main pages | main sim | proxy pages | proxy sim | notes |
|---|---|---|---|---|---|
| start | 65 | – | 53 | 0.791 | main-text floats waited for `\clearpage` (pages 11–13), appendix floats after the checklist |
| float params from preamble + `\@resethfps` (h → ht) | – | – | 51 | 0.805 | main text now aligned with ref pages 1–10 |
| tabular: blank lines before rules; keyval; tcolorbox; adjustbox; wrapfig; captionsetup; transforms IR | – | – | 52 | 0.826 | |
| folio-bib wired (natbib author–year, `[Author, Year]`) | 57 | 0.918 | 59 | 0.903 | 66 `[?]` gone; 6 reference pages |
| `\arraystretch` scoped, subcaption fixes, multirow, url breaks | 51 | 0.924 | 57 | 0.925 | main includes P5b/P5c/P5d progress |

Remaining gaps on the paper (by owner): Times metrics are close but the text is still
~2 pages longer (fonts/expander); `framing-effects.pdf` with `trim=` overflows its
wrapfigure (graphicx trim, P5d); the side-by-side minipages of Figure 4/5 stack in
`main.tex` only (not with the proxy preamble: neurips `.sty` interplay, P5c); `\hline`
and `|` in math `array` (folio-math); the checklist macros (`\answerYes`, P5c).

Corpus after P5e: A 12, ≥B 14 (16_natbib_bibtex C → A; 12_tables text 0.834 → 0.943,
26_kitchen_sink 0.884 → 0.938, 06_graphicx < 0.80 → 0.805). No regressions.
