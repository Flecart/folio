# ADR-0015: a stroked-path primitive in the layout IR
Status: accepted (2026-11-06)

**Context.** TikZ pictures (SPEC §5.11) are mostly lines: edges, arrows, frames, grids,
curves, dashed and dotted borders of every width. The IR has one vector primitive,
`Whatsit::Fill` (ADR-0006; tcolorbox frames): a filled path of lines and Béziers. A stroke
could be lowered to a filled outline in folio-doc, but an outline of a curve with joins,
caps and a dash pattern is a geometric offsetting problem (approximations of offset
Béziers, miter limits, dash splitting) that PDF already solves with one operator; doing
it in the document layer would be large, slow and visibly worse at every zoom level.

**Decision.**
1. `Whatsit::Stroke(Box<StrokePath>)` is a layout *primitive*, not a TikZ node: a path of
   the existing `PathSeg`s, relative to the current point (x right, y up, as `Fill`),
   stroked in its own colour with a line width, a cap (`LineCap`: butt/round/square), a
   join (`LineJoin`: miter/round/bevel) and a dash pattern with phase. It is what pgf's
   `\pgfusepath{stroke}` writes through `\pdfliteral`, and any package that draws lines
   (TikZ now; pgfplots axes, `\cline`-like decorations or todonotes later) can use it.
2. Layout treats it like every whatsit: zero size, not a breakpoint, kept at breaks. The
   document layer reserves the room (the picture's bounding box).
3. The PDF writer emits `q`, the colour's stroke and fill operators, `w`, `J`/`j` when not
   the defaults, `[..] phase d` when dashed, the path, `S`, `Q`: the colour stack and the
   graphics state are unchanged afterwards, as for `Fill`.
4. The IR contract test (`crates/folio-pdf/tests/pdf.rs`) runs it through hpack, line
   breaking, page building and both output paths and checks the operators; beamer's cover
   pass removes or fades it like a fill.

**Rejected.**
- Strokes as filled outlines (no IR change): see the context; also every dash would
  become its own subpath.
- A general "paint" whatsit replacing `Fill` (fill and/or stroke, clip, opacity): a larger
  change of a primitive tcolorbox already relies on, for no current need. Clipping and
  transparency (ExtGState) stay out until a document needs them (D-043).

**Consequences.** Two vector primitives, `Fill` and `Stroke`, share `PathSeg` and the
path writer. Fill-and-stroke is two whatsits (pgf writes `B`; the pixels are the same).
