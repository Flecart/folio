# ADR-0018: Deferred content in the layout IR
Status: accepted (2026-11-13)

**Context.** The §7 fixpoint lays a document out again whenever a layout read a page
value of the previous one. A table of contents reads the page of every heading, so a
document with a contents list was laid out twice even when nothing else depends on
pages, although its page numbers sit in boxes of a fixed width (`\@pnumwidth`) and so
cannot move anything. hyperref's `\ref` link targets had the same shape and were
already chosen after layout (`Resolved::link_dests`).

**Decision.**
- Material that is known to change no geometry may be *deferred*: the document layer
  puts a `Whatsit::Marker` (ADR-0006: an instruction of the stage to itself) in place of
  the material, inside a box whose width is fixed or which takes no room, and records
  what the material is (`PageMarker::Deferred` → `Engine::deferred`: the anchor whose
  page decides it, and what is needed to set it, e.g. the typesetting state).
- After pagination, before the layout is handed on, `Engine::fill_deferred` finds each
  marker on the pages, sets the material with the page values that layout found in
  place of the marker and packs the box again (a contents number's box to its width).
  The box keeps its shift; the lines around it were built with it and are not touched.
- A deferred value is not a page-value read (`Engine::page_of`), so it does not make
  the fixpoint run again. The output is that of the converged two-pass layout: in a
  converged fixpoint the previous values and the layout's own agree.
- Two kinds are deferred (`Deferred`): the contents-line page number
  (`\hbox to\@pnumwidth{\hfil #5}`, all three contents builders), and the side of a
  margin note in a two-sided document when its text is the same on both sides (the
  note is a box of no size after its line; the side is the kern before it).
  `\pageref`, `LastPage` and the index print their values in running text, where the
  width matters, and a `\marginpar[left]{right}` changes its text with the side: they
  stay reads.

**Consequences.** A document whose only page reads are its contents (most books and
theses) is laid out once. Layout and the PDF writer see no new IR variant: the marker is
gone when the pages leave the document layer. A line whose only tall material is the
page number gets the interline glue of its height without it; baselines are the same
(`\baselineskip` fixes them) unless `\lineskiplimit` applies, which no contents line
reaches.

**Rejected.** Typesetting the number in the PDF writer (as the link targets are
chosen there): it would need ligature, kerning, font and colour state that only the
document layer has.
