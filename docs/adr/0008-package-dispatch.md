# ADR-0008: Package dispatch through a handler registry
Status: proposed (2026-11-05). Implement in maintainability wave 2.

**Context.** Today folio-doc interprets package commands in a single match of about 112 arms in `build.rs`. Package state lives in flat `Settings` fields, and some `Node` variants exist for a single package. Each package's identity is spread across 5 tables. Adding a package takes 6–8 edits in two crates.

**Decision.**
1. **One package manifest:** name, `.sig` file, requires, native module and execute policy, checked by a consistency test.
2. **Handlers.** `Package::commands()` and `environments()` return `&'static [(&str, Handler)]`, where `Handler = fn(&mut BuildCx, &Command, &mut Vec<Node>)`. On `\usepackage` these are inserted into a `Sym` → handler map. Load order defines what overrides what.
3. **`BuildCx` is the only API a handler sees:** argument conversion, `refstep`, `bind_label`, `warn_unsupported(pkg, construct)`, plus typed per-package state.
4. **Kernel commands stay in one kernel match.**
5. **ADR-0002 declarative templates** compile down to the same handler kind.
6. **Lenient gating by default.** Package commands still work without `\usepackage`, but produce a warning ("`\cref` used without cleveref"). This preserves today's output and keeps the problem visible.

**Migration.** Migrate `boxes` first, as the template, then each family when it is next touched. No big-bang rewrite. Golden `Document::dump()` snapshots must exist first.

**Rejected.**
- A visitor or pass pipeline: building is one pass that depends on order, so extra passes do not fix dispatch.
- `dyn` objects with state: plain `fn` pointers plus typed state in `BuildCx` are simpler and keep dispatch static.
