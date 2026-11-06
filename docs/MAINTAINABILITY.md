# Maintainability plan

This plan comes from a two-part review done on 2026-11-05: frontend/doc, and backend/infra. Items are ordered by **when**, not only by severity. "Before growth" means it should be done before the package count grows: the cost of each item rises with every package added.

Rules for every refactor here:

- **Safety net first.** Land the golden snapshots (R1) before any folio-doc refactor.
- **No big-bang rewrites.** Migrate one family as the template, then migrate the rest as you touch them.
- **Write the decision down.** Each tradeoff gets an ADR in `docs/adr/`.

## Wave 1: right after the current feature agents land (cheap, high leverage)

| # | Item | Evidence | Change | Tradeoff |
|---|---|---|---|---|
| R1 | folio-doc is weakly guarded (9 integration tests for 19k lines; `tests/spec/` is empty) | `crates/folio-doc/tests/` | Add golden `Document::dump()` snapshots for every corpus doc, plus small per-package docs | Deliberately brittle: regenerate only for intended changes |
| R2 | Each package's identity is defined in 5 places that disagree | `sigtable.rs` `SIG_FILES`, `packages.rs` registry / `NEVER_EXECUTE` / `is_native` | Put everything in one package manifest (name, sig, requires, module, execute policy) and add a consistency test | None worth noting |
| R3 | The IR consumers have wildcard arms, so new whatsits are dropped silently | `folio-pdf/src/content.rs` `_ => {}`; `vlist_out` | Exhaustive matches, plus an IR-contract test that runs every variant through every stage (ADR-0006) | Each new whatsit must touch 3–4 files, on purpose |
| R4 | Builds are not reproducible because of path dependencies on the slimtex working tree | `Cargo.toml` `../slimtex` | Pin slimtex to a git `rev`; use a local `[patch]` for co-development; record the slimtex SHA in conformance history (ADR-0004) | One extra step when changing both repos |
| R5 | Gates are weaker than documented | `xtask/src/ci.rs` coverage gate is report-only; TeX-dependent tests `return` early | Set `FOLIO_REQUIRE_TEXLIVE=1` in ci so skips become failures; turn on `--fail-under`; add a remote CI with TeX Live; add cargo-deny for licences | CI image size |
| R6 | Control characters are used as in-band markers (`\u{1}` has 3 meanings) | `build.rs`, `typeset/{pages,inline,blocks}.rs` | Typed values instead: `Node::Logo`, `PageVar`, `Ref{sub}`, `Whatsit::Marker` | None worth noting |
| R7 | Duplicated parsers | `build::parse_kv` vs `keyval::parse`; `strip_braces` twice; 4 glue/dimen parsers; 3 unit tables | One key=value parser (keyval.rs). Unit conversion only through `folio_layout::Unit`. Keep the token-level and string-level dimension parsers but share the unit table and rounding | — |
| R8 | Diagnostic code registries drift apart | `folio-bib/src/message.rs` vs `folio-diag/src/codes.rs`; `doc/src/bib.rs` `continue` on unknown codes | Add a test that every bib code resolves; emit an internal error instead of dropping the message | — |
| R9 | Math command names and `.sig` arities drift apart | `folio-math/src/build.rs` `match name` | Add a test that every handled name has a `.sig` entry with a matching arity | — |
| R10 | Tests reach outside the repo | mktexpk is enabled in `KpseResolver::new`; the font map cache defaults on (`$HOME/.cache/slimtex`) | Libraries default both off and the CLI opts in (ADR-0005) | The first CLI run is slower without the cache |

## Wave 2: before roughly 20 more native packages (the architecture)

| # | Item | Change | Tradeoff |
|---|---|---|---|
| A1 | **Done (2026-11-06, ADR-0008):** `packages::MODULES` registry; remaining kernel-entangled arms listed in the ADR. Was: package logic lives outside packages: one 112-arm command match, plus per-package `Settings` fields and `Node` variants | Packages register handlers, using `Package::commands()` and `environments()` which return `&'static [(&str, fn(&mut BuildCx, …))]`, into a `Sym` → handler map when the package is loaded. `BuildCx` is a narrow API (`conv_arg`, `refstep`, `bind_label`, `warn_unsupported`, typed per-package state). Kernel commands stay in one match. ADR-0002 declarative templates compile down to the same registry. Migrate `boxes` first as the template | More indirection. Gating changes output for undeclared use such as `\cref` without cleveref, so decide lenient vs strict (ADR-0008) |
| A2 | Source splicing loses track of which file text came from (`\input`, `.sty`, `.bbl`) | Splice functions return a segment table, and `SourceMap` remaps through it | AST-level splicing would be cleaner but costs far more |
| A3 | Pipeline orchestration (splice retry, bib re-run) lives only in folio-cli | Move it into `folio_doc::compile(input, opts) -> Output`, which tests and fuzzers can then call | — |
| A4 | God structs: `Builder` has 34 fields, `Engine` 35, build.rs is 3.7k lines | Split by package state as a consequence of A1, not by line count | — |
| A5 | IR gaps: bare `usize` image ids, `String` link targets, raw 16.16 `i32` / `u32` colours, `Debug`-format dumps | `ImageId`, `LinkTarget::{Uri,Dest}` (do this now, while hyperref is in flight), `Fixed16`, an explicit dump format, and a module doc stating the IR contract | — |
| A6 | Layering: folio-doc depends on folio-pdf types, and `write_pdf` reads `SOURCE_DATE_EPOCH` | Move shared types into the layout IR and pass the date in explicitly. Update the ENGINEERING.md diagram: the typesetter is in folio-doc; math and bib are missing from it | — |

## Wave 3: later, only when a real need appears

- **Engine resources.** The fixpoint rebuilds `FontStore`, `Hyphenator` and `ImageStore` on every iteration. Split immutable `Resources` from per-iteration state. Ids must stay independent of iteration history: key them by name and sort when writing. (Profiled 2026-11-06: under 1% of a book's compile; not a performance item.)
- **Overflow semantics of `Scaled`.** `+` wraps while `mul`/`from_unit` saturate. Add a debug-assert or a diagnostic; this belongs with D-008.
- **Narrow the public surface.** folio-layout has about 234 public items. Narrow it only when crates are published, and add `#[non_exhaustive]` on public *error* enums at the same time.
- **Move `\@makecol` composition** from folio-layout `output.rs` to folio-doc when a second class layout needs it.
- **Streaming layout (memory on long books).** After the 2026-11-06 performance pass (ROADMAP session log) a book's peak RSS is still ~0.2–0.35 MB/page: the expanded AST (math in every layout iteration refers to it), the document tree, and the whole document's layout, because `Engine::run` typesets the body into one main list, then `paginate` builds all columns, then `compose` all pages, then the PDF writer runs. Flat RSS needs push-based `paginate`/`compose` stages fed while typesetting and pages handed to an incremental PDF writer (speculatively in each fixpoint iteration: a ref that differs from the previous iteration's ends it). Blocker for byte-identical output: `paginate`/`compose` read engine registers (`parskip`, `@footnoterule`, the footnote skip) at the end of the document; streaming reads them earlier. Needs an ADR deciding that semantics.
- **Allocation.** Stop cloning every command; build.rs:800 clones commands and turns names into `String`. Handlers in A1 should key on `Sym`.
- **Builder scoping.** `\newcolumntype`, `\theoremstyle` and `\captionsetup` are global; record this as a DEVIATIONS entry.
- **Provenance.** Stamp generator versions into oracle data and vendor the `.bst` files the oracle uses.
- **Port citations.** Use them on new port code (`// bibtex.web §NNN`, `// amsmath.sty v2.17 \genfrac`). Retrofit older code only when touching it.

## Explicitly rejected

- **`#[non_exhaustive]` on `Node`/`Whatsit`.** It would force the wildcard arms that caused R3.
- **Versioning the IR.** It is not serialised and has no consumers outside the tree, so the compiler already checks it.
- **A visitor/pass pipeline for building.** Building is one pass that depends on order (counters, labels), and visitors do not fix dispatch.
- **Publishing slimtex crates.** Their API is shaped like C ports and is not ready for semver.
- **CI benchmark tracking.** Runner noise would make it flaky. `xtask bench` against the previous local run is enough.
