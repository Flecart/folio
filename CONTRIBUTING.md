# Contributing to folio

Read `ENGINEERING.md` (binding rules) and `spec/SPEC.md` (normative) first. All
automation is `cargo xtask <cmd>`: plain Rust, no make or just needed.

## One-time setup

```sh
cargo xtask install-hooks     # git config core.hooksPath .githooks
```

The toolchain is pinned by `rust-toolchain.toml` (1.86.0 + rustfmt + clippy), so rustup
installs it automatically. The conformance suite also needs `pdftotext` (poppler-utils),
`mutool` (mupdf-tools), and either `../slimtex/target/release/slimtex` or a TeX Live
`pdflatex` (plus `bibtex`, `biber`, `makeindex` for some corpus docs).

## Commands

| command | what it checks | when |
|---|---|---|
| `cargo xtask ci` | `cargo fmt --check` (plus rustfmt on `fuzz/`), `clippy --workspace --all-targets -D warnings`, `test --workspace`, `doc --no-deps` with `RUSTDOCFLAGS=-D warnings`, spec-coverage (report only). Runs every gate even after a failure and prints a summary | before pushing; CI runs exactly this |
| `.githooks/pre-commit` → `cargo xtask pre-commit` | fmt check, clippy `-D warnings`, and fast tests (`--lib --bins --tests`, no doctests) on the crates that own staged files. Root `Cargo.toml`/`Cargo.lock`/toolchain changes check the whole workspace | every commit (`--no-verify` to bypass once) |
| `cargo xtask spec-coverage [-v] [--fail-under 80%]` | which SPEC sections have tests (see `tests/spec/README.md`) | when adding spec tests |
| `cargo xtask conform [docs..]` | SPEC §9.2 levels A/B/C/F on `tests/corpus` vs the oracle, appended to `tests/conformance/history.jsonl` (see `tests/conformance/README.md`) | after behaviour changes; commit the history line |
| `cargo xtask conform --self-test` | harness sanity check (oracle vs itself: all A) | after changing the harness |
| `cargo xtask fuzz <lex\|parse\|pipeline> [--time S]` | cargo-fuzz on nightly (see `fuzz/README.md`) | periodically; every crash becomes a test |
| `cargo xtask bench [-- criterion args]` | `cargo bench --workspace`, summary in `target/xtask/bench/latest.json`, change vs the previous run | perf work |

## Writing tests

- Normative behaviour → a spec-traced test: `fn s2_4_blank_lines_make_parbreak()` or a
  `// SPEC §2.4` comment (`tests/spec/README.md`).
- AST, diagnostic and layout dumps use `insta` snapshots. Review them, never accept
  them blindly.
- Lexer and parser invariants are `proptest` properties; fuzz crashes become regression
  tests.

## Commits

Small, focused, conventional-commit messages (`feat(syntax): …`). A behaviour change
updates `spec/SPEC.md` (and `spec/DEVIATIONS.md` if it departs from LaTeX) in the same
commit. Architectural decisions go in `docs/adr/`. New dependencies are justified in the
commit message. No AI co-author trailers.
