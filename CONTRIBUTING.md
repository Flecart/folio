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
`pdflatex` (plus `bibtex`, `biber`, `makeindex` for some corpus docs). `cargo xtask ci` needs
TeX Live with cm-super, the recommended/extra font and LaTeX collections, and the
`bbm10` PK file (see "Writing tests"); the Forgejo workflow lists the Debian packages.

## slimtex dependency (ADR-0004)

`slimtex-kpse`, `slimtex-fonts` and `slimtex-images` are git dependencies pinned by
`rev` in the root `Cargo.toml`, and `Cargo.lock` records the commit. To bump slimtex,
change the `rev` on all three lines and run `cargo update -p slimtex-kpse -p
slimtex-fonts -p slimtex-images`; commit `Cargo.toml` and `Cargo.lock` together.

**Co-developing folio and slimtex.** To build against your local `../slimtex` working
tree instead, append this to the root `Cargo.toml` and **do not commit it** (nor the
`Cargo.lock` change it causes):

```toml
[patch."https://github.com/Flecart/slimtex"]
slimtex-kpse = { path = "../slimtex/crates/kpse" }
slimtex-fonts = { path = "../slimtex/crates/fonts" }
slimtex-images = { path = "../slimtex/crates/images" }
```

The `[patch."<url>"]` key must match the `git = "<url>"` in `[workspace.dependencies]`
exactly. `fuzz/` is a separate workspace: patch `fuzz/Cargo.toml` the same way if you
need it there. Once the slimtex change is committed, drop the patch and bump `rev`.
While the patch is active, `cargo xtask conform` records `"slimtex":"path:<sha>"`
(and the folio tree is dirty, so `--record` needs `--allow-dirty`).

Never run `cargo fmt --all` or a bare `cargo fmt` with the patch active: it reformats
path dependencies, i.e. the slimtex tree. `cargo xtask ci` formats only workspace
members; use `rustfmt <file>` on files you change.

## Commands

| command | what it checks | when |
|---|---|---|
| `cargo xtask ci` | `cargo fmt --check` (plus rustfmt on `fuzz/`), `clippy --workspace --all-targets -D warnings`, `test --workspace` with `FOLIO_REQUIRE_TEXLIVE=1`, `doc --no-deps` with `RUSTDOCFLAGS=-D warnings`, `check` of `fuzz/`, spec-coverage `--fail-under 93%`, `cargo xtask deny`. Runs every gate even after a failure and prints a summary | before pushing; CI runs exactly this |
| `cargo xtask deny` | cargo-deny licences (GPL-2.0-or-later compatible allowlist, ADR-0003), bans, sources (`deny.toml`); skipped with a notice if cargo-deny is not installed (`cargo install --locked cargo-deny@0.18.3`, the last release for rustc 1.86) | part of ci |
| `.githooks/pre-commit` → `cargo xtask pre-commit` | fmt check, clippy `-D warnings`, and fast tests (`--lib --bins --tests`, no doctests) on the crates that own staged files. Root `Cargo.toml`/`Cargo.lock`/toolchain changes check the whole workspace | every commit (`--no-verify` to bypass once) |
| `cargo xtask spec-coverage [-v] [--fail-under 80%]` | which SPEC sections have tests (see `tests/spec/README.md`) | when adding spec tests |
| `cargo xtask conform [docs..]` | SPEC §9.2 levels A/B/C/F on `tests/corpus` vs the oracle, appended to `tests/conformance/history.jsonl` with the folio and slimtex revs (see `tests/conformance/README.md`). Recording needs a clean tree (`--allow-dirty` records a line flagged `"dirty":true`) | after behaviour changes; commit the history line |
| `cargo xtask conform --self-test` | harness sanity check (oracle vs itself: all A) | after changing the harness |
| `cargo xtask fuzz <lex\|parse\|pipeline> [--time S]` | cargo-fuzz on nightly (see `fuzz/README.md`) | periodically; every crash becomes a test |
| `cargo xtask dist [--formats tar,deb] [--tiers core,extra]` | builds the release binary, assembles the data trees from `dist/manifest.tsv` (copying from the local TeX Live; fails on content drift) and writes `target/dist/folio-<v>-<arch>-linux.tar.zst`, `folio_<v>_<arch>.deb` and the `folio-fonts-extra` packages (ADR-0010). Needs TeX Live (with `mf`, `gftopk`), `dpkg-deb`, binutils | releases |
| `cargo xtask dist check [--doc FILE].. [--strace]` | compiles `tests/corpus` + `tests/dist` from the core data tree only (empty environment, `--no-system-texmf`): fails on `W0801` (missing data file) or a fatal exit; with TeX Live installed also fails if TeX Live provided a file the tree lacks, and compares the PDFs | after changing what folio reads; CI |
| `cargo xtask dist manifest --tlpdb FILE` | regenerates `dist/manifest.tsv` from `dist/selection.txt`, `dist/licenses.tsv` and TeX Live's package database (licence allow-list) | when the selection or the TeX Live release changes |
| `cargo xtask bench [-- criterion args]` | `cargo bench --workspace`, summary in `target/xtask/bench/latest.json`, change vs the previous run | perf work |

## Writing tests

- **TeX Live inputs.** A test that needs a file from TeX Live (TFM, PK, `.bst`,
  patterns, `example-image.png`) uses `folio-testkit` (a dev-dependency) when the file
  is missing: `let Some(x) = folio_testkit::require(lookup(), "cmr10.tfm") else { return };`
  or `folio_testkit::skip("...")`. That prints a skip notice locally and fails under
  `FOLIO_REQUIRE_TEXLIVE=1` (set by `cargo xtask ci`). Never `return` silently. Inputs that
  are absent by design (private, gitignored) stay plain skips.
- **No external state (ADR-0005).** Tests never enable the font-map cache
  (`PdfOptions::font_map_cache`) or mktexpk (`KpseResolver::with_mktexpk`). PK-based tests
  use installed PK files and skip (fail in ci) when they are missing; make them once
  with `mktexpk --mfmode ljfour --bdpi 600 --mag 1 --dpi 600 bbm10`.

- Normative behaviour → a spec-traced test: `fn s2_4_blank_lines_make_parbreak()` or a
  `// SPEC §2.4` comment (`tests/spec/README.md`).
- AST, diagnostic and layout dumps use `insta` snapshots. Review them, never accept
  them blindly.
- Lexer and parser invariants are `proptest` properties; fuzz crashes become regression
  tests.

### Golden snapshots (folio-doc)

`crates/folio-doc/tests/golden.rs` snapshots every corpus document (`tests/corpus`)
and every per-package document (`crates/folio-doc/tests/golden/*.tex`): the
`Document::dump()` tree (`<name>.tree`) and a layout summary (`<name>.layout`: pages,
fixpoint, lines per page with a digest of their text and the first and last line,
diagnostic codes). Documents that go to the §9.3 fallback record only that.

- These snapshots are **deliberately brittle**. They are the safety net for refactors of
  the builder and the typesetter: a refactor must leave them unchanged.
- Regenerate them only for an **intended** behaviour change, and give the reason in the
  commit message (`snapshots: <doc> changes because …`). A failing tree snapshot stops
  its test before the layout one is compared, so review with
  `INSTA_FORCE_PASS=1 cargo test -p folio-doc --test golden` (writes every `.snap.new`)
  and then `cargo insta review`, or accept all with `INSTA_UPDATE=always`.
- A new corpus document or a new native package needs a golden document; the
  `all_documents_are_covered` and manifest tests fail until it has one.

## Commits

Small, focused, conventional-commit messages (`feat(syntax): …`). A behaviour change
updates `spec/SPEC.md` (and `spec/DEVIATIONS.md` if it departs from LaTeX) in the same
commit. Architectural decisions go in `docs/adr/`. New dependencies are justified in the
commit message. No AI co-author trailers.
