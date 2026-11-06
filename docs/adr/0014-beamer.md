# ADR-0014: beamer as a native class: frames expand at build time, themes are data
Status: accepted (2026-11-05)

**Context.** A beamer talk compiled as an article: no `frame`, no overlays, 1–14 article
pages for 5–64 slides (corpus set `beamer`, median word similarity 0.600). beamer.cls and
its themes are pgf-heavy TeX programs far outside the class-author subset (§5.8), so
folio cannot execute them; a talk needs a native module, like the conference classes
(SPEC §5.7). beamer's own model is simple at the level that matters: a frame is typeset
once per overlay slide, while a later slide is still needed, and every slide is one page
of a fixed layout (headline, frame title, body, footline, sidebars) drawn by templates
whose colours come from a small inheritance model (`\setbeamercolor{x}{fg=,bg=,parent=,use=}`).

**Decision.**
1. **Native class.** `beamer` is a class module (manifest kind `Class`, `module: true`,
   `signatures/beamer.sig`, requires hyperref/xcolor/graphicx/amsmath/amsthm) and is never
   executed. Its code lives in `folio-doc/src/packages/beamer/` (the doc-level data: overlay
   specifications, the colour model, theme tables), `build.rs` there (builder handlers,
   typed `BeamerState`, as ADR-0008 asks) and `typeset.rs` (slide composition).
   `beamerarticle` (article mode) is a package module: frames unwrap into the article.
2. **Frames expand at build time.** The builder walks a frame body once per slide: slide
   1, then while a larger slide number was seen in an overlay specification (beamer's own
   loop). The overlay state (current slide, `beamerpauses`, mode `beamer`/`handout`/
   `article`) evaluates each specification. `\only`/`\alt`/`\temporal`/`\onslide*` choose
   material; `\uncover`/`\visible`/`\invisible`/`\onslide`/`\pause`/`\item<..>` emit
   *cover marks* around material that keeps its space. Counters are restored before each
   slide; only the first pass reports diagnostics. Each slide is one tree node
   `Node::Beamer(BNode::Slide)` that carries its body, frame title, navigation state and
   options; material outside frames is dropped (beamer does not typeset it).
3. **A slide is one page.** The typesetter sets the body at the frame's text width in a
   `\vbox to` the frame text height with beamer's `t`/`c`/`b` fill skips and composes the
   page box (headline, frame title, body, footline, sidebars, background) at paper size.
   It goes through the ordinary page builder as one full page (the geometry is the paper),
   so anchors, links, references and bookmarks work unchanged.
4. **Themes are data, not code per theme.** A presentation theme is the list of inner,
   outer, colour and font themes its `.sty` uses. Colour themes are tables of
   `\setbeamercolor` statements read off the theme files and interpreted by the same code as
   the document's own `\setbeamercolor`; font themes are tables of `\setbeamerfont`. Inner
   themes choose among a few shapes (items: triangle, circle, ball, square; blocks: plain,
   rounded with or without shadow, rectangles; title page with or without a box). Outer
   themes describe the headline and footline as rows of cells (width share, beamer colour,
   content field, alignment, height) plus the frame-title style and an optional sidebar;
   one generic renderer draws them. Gradients are approximated by strips of `Whatsit::Fill`
   rectangles. Local theme files next to the document (`beamertheme*.sty`, ...) are spliced
   like local packages and run in the class-author subset; `\setbeamertemplate{x}{code}` with
   arbitrary code is built per slide by the builder (`\insert...` resolved there).
5. **Covering without a new IR variant.** Cover marks become doc-layer markers
   (`PageMarker::Cover`, a `Whatsit::Marker`). Before a slide page is shipped, one pass
   over its box replaces covered glyphs, rules, images and fills by kerns of the same
   size (`invisible`: pgf moves such material off the page, so it is neither seen nor
   extracted), or mixes their colours with the background (`transparent`).

**Consequences.** Slide counts follow beamer's semantics exactly where specifications are
static; `\only` material that changes the size of a frame changes it per slide, as in
beamer. Themes outside the tables (third-party, TeX Live `focus`, `trigon`, ...) fall back
to the default theme with a warning. TikZ in frames is whatever folio's TikZ support is.

**Rejected.**
- Executing beamer.cls and the theme `.sty` files in the class-author subset: pgf,
  `\csname` dispatch and the output routine are outside folio's language (§9.3).
- Overlays at layout time (one tree, slides filtered by the typesetter): `\only` changes
  the tree, `+` specifications depend on document order and counters on the slide; the
  builder already walks in that order.
- A layout-IR "invisible" primitive: the doc-layer marker pass does the same with the
  existing contract (ADR-0006).
- Code per presentation theme: 30 themes are combinations of 9 outer, 5 inner and 18
  colour themes.
