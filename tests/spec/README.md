# Spec-traced tests

Every test that checks **normative** behaviour (a MUST/SHOULD/MAY in `spec/SPEC.md`)
names the section it checks. `cargo xtask spec-coverage` reads these names and lists the
sections that have no tests (ENGINEERING.md, quality gate 4).

## Naming a section

Either of these links a test to a section. Use the name when the test checks one section,
and the comment when it checks several or the name would be unwieldy.

```rust
#[test]
fn s2_4_blank_lines_make_parbreak() { … }      // → §2.4

#[test]
fn s7_fixpoint_gives_up_after_5_iterations() { … }   // → §7 (no subsections)

// SPEC §3.3, §10
#[test]
fn unknown_command_warns_and_renders_last_arg() { … }
```

Rules applied by the scanner (`xtask/src/spec_coverage.rs`):
- **Names:** `fn s<n>_<m>_<what>` → §n.m; `fn s<n>_<what>` → §n. Any `fn`, including
  `proptest!` bodies, counts.
- **Comments:** `SPEC §n.m` (optionally `, §x.y`, `and §x.y`) counts only in test context:
  in a file under a `tests/` directory, or after `#[cfg(test)]` in a source file. Use the
  same marker freely in implementation comments; they don't count as coverage there.
- Scanned: `*.rs` under `crates/` and `tests/`. Sections are the `## §n` headings and
  `**§n.m …**` markers in SPEC.md. Coverage is over leaf sections (subsections, plus
  top-level sections that have none).
- A reference to a section that doesn't exist is reported as a warning. Renumbering the
  spec therefore shows up immediately.

```sh
cargo xtask spec-coverage                  # table + untested list
cargo xtask spec-coverage -v               # every test location per section
cargo xtask spec-coverage --fail-under 80% # gate
```

## Where tests live

- **Next to the code** (ENGINEERING.md): unit tests in `#[cfg(test)]` modules, and
  integration and snapshot tests in `crates/<crate>/tests/`. A good layout is one file
  per spec chapter, e.g. `crates/folio-syntax/tests/s2_lexical.rs`, with one `s2_*` test
  per rule.
- **This directory** (`tests/spec/`) holds shared, crate-independent **inputs** organised by
  section: `tests/spec/<n.m>/<case>.tex`, plus an expected output where one makes sense
  (`<case>.ast.snap`, `<case>.diag`, …). Crate tests load them with
  `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/spec/2.4/blank-lines.tex"))`.
  The root has no package, so `.rs` files placed here are scanned by spec-coverage but
  **not compiled**. If cross-crate spec tests are needed, add a `tests/spec` package to the
  workspace (coordinator decision).

## What counts as a spec test

- It checks observable behaviour that the spec prescribes (tokens, AST shape,
  diagnostics with code and span, layout dimensions in sp, PDF structure), not
  implementation details.
- One rule per test. Name the rule, not the function under test.
- If a test pins behaviour that deliberately departs from LaTeX, also cite the
  deviation: `// SPEC §3.4, D-003`.
- A behaviour change updates SPEC.md and the test in the same commit (ROADMAP rule 1).
- Fuzz crashes become regression tests here, named after the section they violate.
