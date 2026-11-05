# ADR-0009: Front-end representation choices
Status: accepted (2026-11-05). This records the current tradeoffs.

1. **Math stays at AST level.** The document tree stores `NodeId`s, and the typesetter borrows the `Ast`. This avoids a second math tree; the cost is that the typesetter is tied to the AST's lifetime.
2. **`\input`, `.sty` and `.bbl` are spliced at source level.** This keeps D-010 and the scoping semantics. Diagnostics must remap through a segment table (offset → file, offset) so they point at real files.
3. **Lengths and key=value lists in the tree** are unevaluated strings (`LengthExpr`). They are evaluated at layout time with the font context they need. They should carry a span for diagnostics.
4. **The fixpoint covers page references only,** and the engine is rebuilt every iteration. This is purity chosen over speed. Revisit with immutable `Resources` when performance requires it, keeping ids independent of iteration history.
5. **Layering.** folio-doc owns typesetting. Shared types it currently takes from folio-pdf (images, outlines) move into the folio-layout IR. Configuration is passed explicitly: the writer reads no environment, and `SOURCE_DATE_EPOCH` is read by the CLI.
