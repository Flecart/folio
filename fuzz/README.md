# Fuzzing

Targets (in `fuzz_targets/`), all asserting "never panics on any input":

| target | stage | expected entry point |
|---|---|---|
| `lex` | SPEC §2 lexer | `folio_syntax::lex(&str)` |
| `parse` | SPEC §3 parser | `folio_syntax::parse(&str)` |
| `pipeline` | SPEC §1 whole pipeline | `parse`, then expand/resolve/layout/pdf as they land |

```sh
cargo xtask fuzz lex                 # runs until stopped
cargo xtask fuzz parse --time 60     # 60 s (libFuzzer -max_total_time)
cargo xtask fuzz pipeline -max_len=4096
```

The corpus lives in `fuzz/corpus/<target>/` (git-ignored) and is seeded from
`tests/corpus/*.tex`. Crashes land in `fuzz/artifacts/<target>/`. **Every crash becomes
a regression test** in the owning crate, named after the spec section it violates
(see `tests/spec/README.md`), before it is fixed.

## Requirements

Fuzzing needs nightly and cargo-fuzz; nothing else in the repo does. Install per user:

```sh
rustup toolchain install nightly --profile minimal
cargo +nightly install cargo-fuzz --locked
```

`cargo xtask fuzz` checks for both and prints these instructions if either is missing.

## Wiring status

Wired (P1): `lex` feeds bytes through `folio_syntax::load_source` (UTF-8 validation,
SPEC §2.1) and `folio_syntax::lex`, checking token spans (§2.6); `parse` uses
`folio_syntax::parse_str` and checks spans plus the print → parse round-trip for inputs
without errors; `pipeline` runs `load_source` → `parse` → `expand`.

Remaining clean-up (xtask is owned by the infra work):
1. The `wired` feature in `Cargo.toml` is now empty and gates nothing. Remove it together
   with `--features wired` in `xtask/src/fuzz.rs`.
2. Add `cargo check --manifest-path fuzz/Cargo.toml --bins` to `cargo xtask ci`, so the
   targets keep compiling.

`fuzz/` is its own workspace (cargo-fuzz requirement) and is not a member of the root
workspace, so stable `cargo xtask ci` never needs libfuzzer-sys. `cargo xtask ci` still
checks its formatting with `rustfmt`.
