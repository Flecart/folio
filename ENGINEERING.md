# Engineering practices (binding for all contributors and agents)

## Architecture
- The pipeline stages from SPEC §1 are separate crates with one-way dependencies:
  `folio-diag` ← `folio-syntax` (lexer, parser, AST, expander) ← `folio-doc` (P3: document
  model and resolver) ← `folio-layout` ← `folio-pdf` ← `folio-cli`.
  `folio-layout` and `folio-pdf` don't depend on syntax. They consume a layout IR
  (boxes and glue) defined in `folio-layout`.
- Each stage is a **pure function** of its inputs plus explicit config. There is no global
  mutable state, no `static mut`, and no thread-locals in library code. This keeps stages
  testable, and makes caching and incremental compilation possible later.
- The core uses only safe Rust (`unsafe_code = "forbid"` at workspace level). A crate that
  truly needs `unsafe` (for example mmap) asks for an ADR.
- Library code doesn't panic on user input. Malformed documents produce diagnostics
  (`folio-diag`); `unwrap`/`expect` are reserved for true invariants and carry a comment
  saying why.
- Use interned strings and arenas or indices for trees (e.g. `Vec<Node>` + `NodeId`),
  not `Rc<RefCell<..>>` graphs.

## Quality gates (run by `cargo xtask ci` and the pre-commit hook)
1. `cargo fmt --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`, in ci with `FOLIO_REQUIRE_TEXLIVE=1`: a test whose TeX Live
   input is missing fails instead of skipping (`folio-testkit`).
4. Spec traceability: every test that checks normative behaviour names its section, e.g.
   `#[test] fn s2_4_blank_lines_make_parbreak()` or a `// SPEC §2.4` comment.
   `cargo xtask spec-coverage` lists the spec sections that have no tests; ci fails
   below the threshold recorded in the ROADMAP decisions log.
   Also in ci: `cargo xtask deny` (permissive dependency licences only, ADR-0003, `deny.toml`).
   Also in ci: the `comments` gate, the comment rule below (`cargo xtask lint --no-clippy`).
5. Conformance (slower, not in pre-commit): `cargo xtask conform` runs the corpus
   against the oracle and reports the A/B/C levels from SPEC §9.2. Results are stored
   in `tests/conformance/history.jsonl`, so regressions show up as diffs.

## Tests and lint
```sh
cargo test --workspace                 # unit, golden and CLI tests (ci adds FOLIO_REQUIRE_TEXLIVE=1)
cargo xtask lint                       # clippy tiers + comment rule; non-zero on a mandatory finding
cargo xtask lint --fix-comments        # delete refused comments (only when syn sees identical code)
cargo xtask lint --list-comments       # every plain comment with its verdict
```
- **Mandatory** in the core crates (every `crates/*` except `folio-testkit`): clippy with
  `-D warnings` over the workspace lints, pedantic included, and the comment rule.
- **Warnings only** in `folio-testkit`, `xtask` and `fuzz/` (the ci clippy gate still holds the
  whole workspace to `-D warnings`).
- **Comment rule:** plain `//` and `/* */` comments are refused; explanations belong in doc
  comments (`///`, `//!`), which always stay. Also allowed: any comment mentioning `SPEC §x.y` (read by
  spec-coverage), `// SAFETY:`, `// TODO(name):`, SPDX/licence headers, `// @generated`, and
  `// keep:` for a load-bearing comment: a security reason, a non-obvious invariant, an
  attribution, or a constraint from an external system (TeX, a package, the PDF format). In a
  block of consecutive `//` lines, the marker on the first line covers the block.

## Testing
- **Unit and spec tests** go next to the code, with snapshot tests (`insta`) for ASTs,
  diagnostics and layout dumps. Snapshots are reviewed in code review, never blindly
  accepted.
- **Property tests** (`proptest`): the lexer never panics on any byte input; spans are
  always in bounds; parse → pretty-print → parse round-trips; line breaking respects
  `hsize` up to the overfull rules; glue arithmetic is associative where the spec says so.
- **Fuzzing** (`cargo fuzz`, nightly-only, in `fuzz/`) targets the lexer, parser,
  expander and the full pipeline. Every crash becomes a regression test.
- **Differential tests** compare against TeX Live's pdflatex (the oracle, ADR-0011) via
  `tests/conformance`.
- **Benchmarks:** `criterion` micro-benchmarks for the lexer, parser, line breaker and PDF
  writer, plus end-to-end timings in the conformance run.

## Process
- Spec-first: a behaviour change updates `spec/SPEC.md`, and `spec/DEVIATIONS.md` if it
  departs from LaTeX, in the same commit.
- Architectural decisions go in `docs/adr/NNNN-*.md`.
- Commits are small and focused, with messages in conventional-commit style
  (`feat(syntax): …`, `fix(layout): …`). Don't add AI co-author trailers to commits.
- Dependencies need to earn their place: prefer small, well-maintained crates, and
  justify each new one in the commit message.
- Public APIs have rustdoc. `cargo doc` must produce no warnings.
