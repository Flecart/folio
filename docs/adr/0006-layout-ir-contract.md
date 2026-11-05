# ADR-0006: The layout IR contract
Status: accepted (2026-11-05)

**Decision.**
- `folio_layout::Node` and `Whatsit` form the closed contract between doc, layout and pdf.
- Every consumer matches them **exhaustively**, with no `_ =>` arms. Adding a variant is therefore a compile error at every stage that must decide what to do with it.
- An IR-contract test runs every variant through hpack, line breaking, page building and both hlist and vlist output. It checks that pairs balance: colour push/pop, Save/Restore, LinkStart/LinkEnd.
- New variants must be layout *primitives*: no package-specific nodes. A package lowers its constructs to primitives in folio-doc.
- `node.rs` keeps a module doc: which stage creates or consumes each variant, plus the invariants.
- Ids are newtypes (`FontId`, `ImageId`). Fixed-point values are newtypes (`Scaled`, `Fixed16`).

**Rejected.**
- `#[non_exhaustive]`: across crates it forces the wildcard arms that silently dropped whatsits.
- IR versioning: the IR is never serialised and has no consumers outside the tree, so the compiler already checks it.

**Revisit** if the layout crates are ever published.
