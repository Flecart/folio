# Security policy

## Reporting a vulnerability

Please report security problems privately, through GitHub's
[private vulnerability reporting](https://github.com/Flecart/folio/security/advisories/new)
("Report a vulnerability" on the repository's Security tab), not in a public issue.
Include the folio version (`folio --version`), the input that triggers the problem
(a minimal `.tex`, `.bib`, image or PDF), and what happens.

You should get an answer within a week. Once a fix is released, the advisory is
published with credit to you unless you ask otherwise.

## Supported versions

folio is in alpha: only the latest release (and `main`) receives fixes.

## Scope

folio compiles documents that may come from untrusted sources, so these count as
vulnerabilities:

- memory exhaustion, unbounded loops or crashes from a crafted `.tex`, `.sty`, `.bib`,
  `.bst`, font, image or PDF input, despite the expansion limits (SPEC §4) and error
  containment (SPEC §10);
- reading files other than the document's own inputs and the data trees, or writing
  any file other than the CLI's outputs (the PDF and its companions: `\openout` is
  kept in memory);
- running an external program the user did not opt into (ADR-0005: only the CLI runs
  `pdflatex`, `bibtex`, `biber` and the index tools, and only for the §9.3 fallback);
- accepting a data pack or pack index whose signature or SHA-256 does not verify
  against the pinned key (ADR-0013).

Problems in TeX Live programs that the fallback runs (`pdflatex`, `bibtex`, ...) belong
to their own projects. The lexer, parser and whole pipeline have fuzz targets
(`fuzz/`, `cargo xtask fuzz`); a crash they find is welcome as a report too.
