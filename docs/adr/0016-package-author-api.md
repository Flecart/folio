# ADR-0016: A package-author API over the module registry
Status: **proposed** (2026-11-06). The facade, the scaffold, the test helper and the
module-owned signatures are implemented (additive); the migration of the existing
modules is planned for later ("maintenance mode") and described below, not done.
Extends ADR-0008; does not change it.

**Context.** ADR-0008 made a package one `Module` plus a manifest row, a `.sig` file, a
`MODULES` line and a golden document. Writing two new packages and moving two kernel
families out (at faef9d9) showed where the remaining cost is:

1. Handlers reach into the builder: `b.conv_arg(call.cmd.args.get(i))`,
   `matches!(a.map(|a| &a.value), Some(ArgValue::Bool(true)))` for a star,
   `b.pkg.<field>` (a central `State` field per stateful module, a shared-file edit),
   `b.list_depth`, `b.ast.kind(..)`. An author has to read `build.rs` (4000 lines) to
   know which of its `pub(crate)` items are meant for modules.
2. Five places in three directories and two crates, each with its own format (manifest
   row, `.sig`, `mod` line + `MODULES`, golden doc + its `tests/golden.rs` line).
3. Nothing checks that a command a module claims has a signature: without one the
   parser takes its arguments greedily (§3.3) and the handler sees the wrong ones. The
   new check found two: the boxes module's pgf key commands (harmless) and
   `\begin{algorithm*}` (its `[h]` is not an argument).
4. Testing a package meant copying a 20-line parse/expand/build/fixpoint helper into each
   test file (four copies existed).
5. Tree types grow (`Item::indent` arrived in parallel work), breaking every module that
   builds them with struct literals.

**Decision.**
1. **A facade, not a new core**: `crates/folio-doc/src/packages/api.rs`, imported as
   `use super::api::prelude::*;`. Inherent methods on `Call`/`EnvCall` for arguments by
   signature position (`star`, `given`, `text`, `source`, `content`, `length`, `number`,
   `keys`, `keyval`, `color`, `last_required`, `EnvCall::body`, `EnvCall::commands`), on
   `Load` for options (`has`, `value`); free constructors of existing nodes (`words`,
   `text`, `styled`, `text_font`, `group`, `mbox`, `hspace`, `vspace`, `kern`,
   `footnote`, `reference`, `cite`, `label`, `list`, `item`, `capitalize`); counters
   (`new_counter`, `refstep`, `the`); diagnostics (`warn_unsupported`, `warn`); typed
   state `state::<T>(b)` (a `Vec<(TypeId, Box<dyn Any>)>` in one new `State::ext`
   field: no central edit per module); whole-document scans (`find_commands`,
   `call_of`). Every item is an inlined wrapper over what the builder already does; the
   builder stays reachable (the escape hatch). Three kernel arms became builder methods
   the facade calls (`label_node`, `footnote_node`, `cite_node`), output unchanged.
2. **TeX layer**: the `Module::preludes` field (introduced in parallel for algorithmicx)
   is the API's way to define plain macros; the guide documents it. No second field.
3. **Signatures owned by the module, checked, generated**: `Module::signatures` holds
   the text of `packages[0]`'s `.sig`; the test `s5_8_module_signatures_are_generated`
   fails when the file differs and rewrites it under `FOLIO_REGEN_SIGS=1`. The manifest
   and the parser are unchanged (the file is still `include_str!`'d), so this is
   backward-compatible; modules without the field keep hand-written files. The test
   `s5_8_module_commands_have_signatures` checks every module's command names (allow-list
   `KNOWN_UNDECLARED`).
4. **Scaffold**: `cargo xtask new-package <name>` writes the module file (header,
   `MODULE`, `SIGNATURES`, an example handler, a spec test), its `mod` line and
   `MODULES` entry, the manifest row (in a marked section), the `.sig`, a golden document
   and its test line; for a name already in the manifest it keeps the row and starts
   from its `.sig`. `cargo xtask package-check <name>` compiles the golden document with
   folio and pdflatex (two runs) and prints pages and the `conform` word similarity.
5. **Test helper**: `folio_doc::testing::{compile, compile_body}` → `Compiled` with
   `tree()`, `plain()`, `codes()`, `text()`/`lines()`/`pages()` (layout on demand,
   `None` without the TeX fonts, a failure under `FOLIO_REQUIRE_TEXLIVE=1`). It runs the
   §5.8 splice (`SpliceMode::None`: preludes yes, TeX Live packages no).

**Proof.** natbib's `\citet`..`\citenum` and cleveref's `\cref`.. moved from the kernel
match to `packages/natbib.rs` and `packages/cleveref.rs` (golden snapshots unchanged;
corpus PDFs md5-identical on the documents listed in the session log). New with the API
only: `dirtytalk` (the guide's example; `cargo xtask package-check dirtytalk`: word
similarity 1.000 against pdflatex). An `acronym` module written the same way (definition
table, whole-document scan, options, description list, footnotes; 1.000 on its golden
document) was dropped at the merge with main, which brought acronym inside
`glossaries.rs`; it took one module file (~330 lines with tests) plus the golden
document, and needed three facade additions found while writing it (`mbox`,
`capitalize`, `EnvCall::commands`) and a lifetime fix to `call_of`. A new package now touches 1 file by hand (the module) plus its golden
document; the scaffold writes the other 4 places.

**Later (the full migration, not done).**
- Move the remaining kernel families when touched (ADR-0008's list: subcaption's
  `\subref`/`subfigure` — whose width argument is lost today, see below —,
  booktabs/longtable rule names, tabularx/longtable environments, amsthm's `proof`);
  port the existing modules' `b.arg_text(call.cmd.args.get(i))` patterns to the accessors
  and their `State` fields to `state::<T>`, one module per change, golden-identical.
- Make `Call`/`EnvCall` carry the AST so text accessors need no `b` (a breaking change to
  how handlers are called: one ADR, one mechanical change of every module).
- Unify identity: generate the manifest row from the module too (a `manifest` table in
  `Module`, written into a generated section of `manifest.rs` by the same regen test), or
  move the manifest into a crate both folio-syntax and folio-doc depend on. Today the row
  is one line the scaffold writes, so this waits until rows need maintenance.
- Generate the golden test list (`tests/golden.rs`) from the directory (insta's `glob!`),
  removing a shared-file edit for every package.
- Class modules (`classes.rs` `ClassModule`) on the same facade.

**Known issue found while migrating.** The kernel's `subfigure`/`subtable` read the
width from `e.args.get(2).or(e.args.last())`; argument 2 is the (absent) inner position,
so the width is always empty (`Box Par { width: LengthExpr("") }` in
`pkg_floats.tree.snap`). Left as is (a fidelity change with snapshot updates); listed in
HUMAN.md.

**Rejected.** A context object (`Cx { b, call, out }`) replacing the handler signature:
breaking for every module and for the parallel work, for ergonomics the inherent methods
already give. A `HashMap<TypeId, ..>` state store: slower than a scan at the sizes seen
(≤ a few stateful packages per document). Deriving `.sig` files with a build script
(ADR-0008's rejection still holds: the regen test is the generator).
