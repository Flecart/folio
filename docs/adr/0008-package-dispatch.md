# ADR-0008: Package dispatch through a module registry
Status: accepted (2026-11-06), implemented. Supersedes the 2026-11-05 proposal.
Extended by ADR-0016 (a package-author API over this registry; natbib's and cleveref's
commands left the kernel match).

**Context (the baseline, measured at e9fb7ea).** folio-doc interpreted package commands in
one `Builder::command` match of about 112 arms (1,400 lines of `build.rs`), preceded by a
hand-ordered chain of `if self.boxes_command(..) || self.color_command(..) || ...`, and an
`environment` match built the same way. `\usepackage` options went through a `Package` trait
for six packages (`packages.rs`, boxed `dyn` values rebuilt for every `Builder`, including
the sub-builder of every list label) and an `if name == ".."` chain in
`Builder::load_package` for the rest. Per-package state was a field of `Builder`, initialised
in three struct literals. Counting the edit sites for a package with commands, an
environment, options, state and a layout node:

| | before | after |
|---|---|---|
| manifest row + `.sig` (folio-syntax) | 2 | 2 |
| `Package` impl + registry entry (`packages.rs`) | 2 | — |
| `load_package` branch, dispatch chain or match arms, environment arms (`build.rs`) | 3 | — |
| state field + 3 constructors (`build.rs`) | 4 | 1 (`packages::State`) |
| `build/<pkg>.rs` + `mod` line | 2 | 1 (`packages/<pkg>.rs` or `packages/<pkg>/`) |
| `typeset/<pkg>.rs` + `mod` line | 2 | 1 (`packages/<pkg>/typeset.rs` + its `#[path]` mount) |
| tree node + its typesetter arm | 2 | 2 |
| `MODULES` entry + `mod` line | — | 1 |
| golden document | 1 | 1 |
| **total** | **18 sites, ~10 files, 2 crates** | **9 sites; a package without state or a new tree node: 5 (manifest, `.sig`, module file, `MODULES` line, golden doc)** |

The three representative modules, by files that mention them: `listings` 11 files (manifest,
`.sig`, `build.rs` dispatch + field + 3 constructors + the `lstlisting` arm inside the
verbatim arm, `build/listings.rs`, `typeset/listings.rs`, `typeset/mod.rs`, `typeset/blocks.rs`,
`tree.rs`, `inputs.rs`, `codes.rs`); `tcolorbox` 10; ICML's style 4 files but 300 lines
inline in `build.rs` (13 match arms, an environment arm, a `load_package` branch, a field).
After: `packages/listings/` (`mod.rs` declaration, `build.rs`, `typeset.rs`),
`packages/boxes/`, `packages/icml.rs`, plus the manifest, the tree node and the shared
`\lstinputlisting` splice.

**Decision.**
1. **Identity stays in the manifest** (`folio_syntax::manifest`, unchanged): name, kind, `.sig`,
   `requires`, `module`, loader policy. The parser needs it before folio-doc exists, so it
   cannot live in a folio-doc module without inverting the crate layering.
2. **Behaviour is one `Module` value per package or family** in
   `crates/folio-doc/src/packages/` — a file, or a directory with `mod.rs` (the declaration),
   `build.rs` and `typeset.rs`:
   ```rust
   pub(crate) const MODULE: Module = Module {
       packages: &["listings"],                  // manifest entries it implements
       load: Some(load),                         // \usepackage options
       commands: &[(&["lstset", "lstinline"], command)],
       environments: &[(&["lstlisting"], lstlisting)],
       ..Module::EMPTY                           // any_command, any_environment, defined_environment
   };
   ```
   Handlers are plain `fn(&mut Builder, &Call, &mut Vec<Node>) -> bool` pointers (`false`
   declines and passes the command on). `packages::MODULES` is the explicit, ordered list of
   modules — no global constructors, no `inventory`/linker tricks, no `unsafe`, no new
   dependency. The name → handler maps are built once (`std::sync::LazyLock`) from it.
3. **Context.** A handler sees `Builder` (its `pub(crate)` methods: `conv_arg`, `arg_text`,
   `refstep`, `bind_label`, `warn_once`, `list`, ...) and its own typed state in
   `packages::State` (`b.pkg.lst`, `b.pkg.boxes`, `b.pkg.icml`, `b.pkg.beamer`). A narrower
   `BuildCx` facade is not worth its indirection yet.
4. **Kernel commands stay in the kernel match** of `build.rs` (sectioning, references,
   floats, tabular, math, spacing). Module commands are dispatched before the kernel's name
   tests; a test checks that no module claims a kernel font, accent, symbol or spacing name.
5. **Layout hooks are typed tree nodes** (`Node::Listing`, `Node::TcBox`, `Node::Beamer`):
   the module's `typeset.rs` lowers them to layout primitives, mounted into the typesetter
   with `#[path]` so it keeps the typesetter's private helpers. The tree and IR matches stay
   exhaustive; the IR stays package-free (ADR-0006).
6. **Catch-all hooks** (`any_command`, `any_environment`) exist for modules whose dispatch is
   not by name — beamer's overlay specifications on any command; `defined_environment` for
   environments the document defines through a package (`\newtcolorbox`, `\newlist`). Keep
   them rare: they run on every command or environment.
7. **Lenient gating, no warning yet.** A module's commands work whether or not the package was
   loaded (as before). Warning on undeclared use would change diagnostics on the corpus; it is
   left for the maintainer (HUMAN.md).
8. **Consistency tests** (`packages::tests`): every module lists only manifest entries with
   `module: true`, each at most once; a module's tables name each command once; modules do not
   shadow the kernel's name tests. A manifest `module: true` entry that no module lists is a
   built-in (loading it records its options only).

**Migrated** (behaviour-preserving: golden snapshots, conformance grades and corpus output
unchanged): beamer (+ `beamerarticle`), tcolorbox/adjustbox/wrapfig/comment/nicefrac/caption,
xcolor/color/colortbl, listings, memoir/KOMA-Script/amsbook commands, ICML's style,
algorithmic, the conference class title blocks (IEEEtran, acmart, llncs, elsarticle, revtex),
fontenc/lmodern/PSNFSS, fancyhdr, hyperref/url, geometry/fullpage/parskip, babel,
graphicx, enumitem, array/multirow/makecell, todonotes, siunitx, pifont, microtype's
`\textls`, multicol, placeins, makeidx/imakeidx. The `Package` trait and `PackageRegistry`
are gone.

**Remaining in the kernel match** (entangled with kernel commands; migrate when touched):
natbib's citation commands (the `\cite` arm), cleveref's `\cref` (the `\ref` arm), amsmath's
display environments and `subequations`, amsthm's `proof`, subcaption's `\subref` and the
`subfigure` environments, booktabs/longtable rules (the silent table-command arm),
tabularx/longtable (the `tabular` arm), tikz pictures. Beamer's 62 commands are still one
`beamer_command` behind its catch-all hook; splitting them into name tables is possible but
not needed for dispatch. Class *layout data* (`classes.rs` `ClassModule`s) is a separate
table keyed by class name, applied by `document_class`; folding it into `Module` is the
next step if more classes arrive.

**Migration rule.** Move a family's arms out of `build.rs` into its module when you touch it;
no big-bang rewrite.

**Rejected.**
- Moving the manifest into folio-doc and injecting it into the parser: every `parse`/`expand`
  call site would take a manifest parameter, for no behavioural gain.
- Deriving the manifest from `.sig` headers with a build script: compile-time cost and a
  second format.
- `dyn Package` objects with state (the previous design): rebuilt per builder, and state
  behind `Any` downcasts. Plain `fn` pointers plus typed `State` keep dispatch static.
- Registration by global constructors (`inventory`, `ctor`, `linkme`): link-order magic,
  `unsafe` underneath, and the order of `MODULES` is the precedence.
- A visitor or pass pipeline: building is one pass that depends on order.
