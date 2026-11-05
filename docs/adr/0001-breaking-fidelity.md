# ADR-0001: Line/page breaking fidelity
Status: accepted (2026-11-05)

**Context.** We had to choose between matching pdflatex's line and page breaks exactly
and being "TeX-quality" with freedom to differ.

**Decision.** Use TeX's algorithms and default parameters: Knuth–Plass, the page-cost
formula, Liang hyphenation with the same pattern files, and the class parameter values
(`\tolerance`, `\parskip`, the size tables, etc.). We do **not** promise identical breaks.
Whenever folio's output diverges from the oracle, we look at the divergence. It is either
a bug, or it becomes a DEVIATIONS.md entry.

**Consequence.** Visual conformance (SPEC §9.2) is expected to be high, and differences
can be explained. We stay free to fix TeX misfeatures in page building.
