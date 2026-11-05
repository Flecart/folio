# Folio roadmap

Folio is a spec-first LaTeX-*document* compiler written in Rust. It is best-effort
compatible with the LaTeX authoring language, has its own consistent semantics, and is
written from scratch. It was started on 2026-11-05 after the user decided that LaTeX's
macro-level design is not worth reproducing exactly.

- The spec is `spec/SPEC.md` (normative). Deliberate departures from LaTeX are logged in
  `spec/DEVIATIONS.md`.
- The sibling project is **slimtex** (`~/slimtex`): a byte-identical pdflatex 1.40.25 port in
  Rust, finished as far as that strategy goes (28/28 corpus byte-identical, 1.32x faster).
  Folio uses it as:
  1. the **oracle** for visual and text conformance (§9.2);
  2. the **fallback** engine for out-of-spec documents (§9.3);
  3. a source of **reusable backend crates**: `slimtex-kpse` (file lookup), `slimtex-fonts`
     (TFM-metric fonts, Type1/TTF/PK embedding), and `slimtex-images` (PNG/JPG/PDF
     inclusion, zlib-exact deflate). These are pure libraries with no TeX macro design in them.

## Working rules
1. Change the spec first, then the code. Any behaviour change updates `SPEC.md` (and
   `DEVIATIONS.md` if it departs from LaTeX) in the same commit.
2. Each spec section has tests in `tests/spec/<section>/`. Conformance is measured on
   `tests/corpus` (copied from slimtex) and later on arXiv samples.
3. Never add token-level TeX emulation to the core. If something needs it, it is a §9.3
   fallback case.

## Phases

| Phase | Deliverable | Done when |
|---|---|---|
| P0 | Spec v0.1, repo set up | ✅ 2026-11-05 |
| P1 | Lexer, parser and AST with spans; diagnostics; macro expander (§2–4) | Parses 100% of the corpus without panics; spec tests pass |
| P2 | Box/glue model, TFM fonts, Knuth–Plass, hyphenation, simple page builder, PDF writer | A plain article with sections renders, and its text matches pdflatex |
| P3 | Document model: article/report/book, counters, refs, TOC, fixpoint (§7), lists, footnotes, floats | Level B on ≥ 60% of the corpus |
| P4 | Math layout (App. G) + amsmath; tables (tabular, booktabs, tabularx, longtable) | Level A on the math and table corpus docs |
| P5 | Phase-1 packages (§9.1), bibliography (BibTeX styles), hyperref, graphicx | Level A on ≥ 70% of the corpus |
| P6 | Phase-2 packages (microtype, listings, beamer, fontspec/OpenType); fallback mode | Measured on an arXiv sample |
| P7 | tikz subset | |

## Open questions (decide as we go; record decisions here)
- Q1 (decided, ADR-0001): Should line and page breaking match pdflatex exactly, which needs TeX's
  exact parameters and algorithms (tempting, because the visual check then becomes nearly
  exact), or just be "TeX-quality"? Current answer: use TeX's algorithms and parameters,
  but don't promise identity.
- Q2 (decided, ADR-0002): Should native package modules be Rust code only, or should there also be a small
  declarative layer (signature + template), so that simple `.sty` files can be described
  without Rust?

## Session log
- **2026-11-05:** ADRs 0001–0003, ENGINEERING.md (quality gates), and the workspace scaffold. Agents launched for P1 (syntax), P2 (layout+pdf) and infra (xtask, CI, conformance harness).
- **2026-11-05:** Spec v0.1 and the deviations log (D-001..D-007) written; repo created.
