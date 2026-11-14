# ADR-0019: Incremental re-layout of the §7 fixpoint
Status: accepted (2026-11-14)

**Context.** A document that prints a page value in running text (`\pageref`, varioref,
glossary page lists, the index) is laid out at least twice by the §7 fixpoint: the first
iteration has no page values, the second prints them. ADR-0018 took the contents lists
out of the fixpoint, but these values change the text, so they cannot be deferred. Each
iteration set the whole body again although only a few nodes read a page value: books
with an index (hott, realanal, the exam class manual), varioref books (diffyqs: four
iterations) and short papers with one `\pageref` spent half or more of their layout on
iterations that repeat the previous one almost everywhere.

**Decision.**
- The layout is deterministic and reads page values only through `Engine::page_of`,
  which now also records the body node (`Document::body` index) that read each value.
  Up to the first node whose read value changed an iteration repeats the previous one;
  after it, once the engine's state equals the previous iteration's at the same
  boundary, it repeats the previous one up to the next changed node.
- An iteration records *checkpoints* at body-node boundaries (`typeset/relayout.rs`):
  a copy of the engine's state (`Snapshot`: fonts, images, the group stack, the contexts
  without the main vertical list, the scalar fields), the main list's *tail* from its
  last line, the lengths of the append-only tables (diagnostics, markers, deferred
  material, overlays, floats, links, reads) and a 128-bit fingerprint (two SipHashes) of
  the state, the tail and the table lengths the material refers to by index. Caches
  (font and image lookups, NFSS, hyphenation patterns, math fonts) are not compared: they
  remember results. Every engine field is named in the fingerprint, so a new field must
  be classified there.
- It keeps its main list and tables as the body ends (`History`, handed to the next
  iteration through `Laid::history`). The next iteration restores the last checkpoint
  before its first changed node, then, after setting a changed node, compares
  fingerprints at the previous checkpoints and on agreement takes the previous items and
  table entries up to the last checkpoint before the next changed node ("landing"). Its
  own checkpoints include the previous ones it skipped over, shifted. Pagination always
  runs on the whole list.
- The main list is only changed at its end: material is appended, and `\addvspace`,
  `\addpenalty`, `\unskip` and the leaders of a contents line reach back at most to the
  last line (an hlist), which is never removed. So the list before a checkpoint's last
  line is final, and the tail is part of the state.
- An incremental iteration keeps no history when its pagination cannot change the
  values it read (`Plan::converges`: the parts it set itself match the previous ones
  item by item in what the page builder sees, up to a first difference after which no
  read anchor, float with one or `LastPage` read comes): the copy of the list is then
  not made. A wrong prediction costs the next iteration a full layout, never output.
- Checkpoints are recorded only when the body prints a page value (`Settings::page_reads`,
  set by the builder for `\pageref`, `\cpageref`, varioref, page lists, `\printindex`
  and `\marginpar[left]`) or the iteration has a history.
- The PDF writer writes the page content streams on worker threads (the other G6 lever):
  a serial pass marks every font's characters in page order (object numbers follow
  first use as before) and carries the colour stack; each page is then written alone.

**Consequences.** Second and later iterations of the documents above set a few hundred
to a few thousand body nodes instead of all of them (hott 4 038 of 189 277, exam 229 of
39 761, realanal 123 of 48 379); the output is unchanged (all corpus PDFs equal after
`mutool clean -d`). `FOLIO_DBG_NO_RELAYOUT=1` turns it off, `FOLIO_DBG_RELAYOUT=1`
prints per iteration the nodes set, landings and checkpoints, and
`FOLIO_DBG_RELAYOUT_CHECK=1` lays every incremental iteration out a second time from the
start and reports whether they agree. A first iteration with page reads spends about
1/64 of the body's nodes' worth of state copies on checkpoints, and an iteration with a
history keeps a copy of its main list until the next one starts. `FontStore` shares its
fonts (`Arc<Font>`) and its lookup maps, `ImageStore` its tables and the engine its
image lookup cache (copy on write), so that a checkpoint copies little; the font lookup
caches are not copied at all (a miss finds the same font in the restored store). Peak
RSS still grows by about one copy of the main list (hott 228 → 289 MB) and, for a
document with hundreds of page reads, by its checkpoints (diffyqs 155 → 236 MB).

**Amendment (g6e).** The layout IR's boxes are shared copy-on-write (`Node::HList` and
`Node::VList` hold an `Arc<BoxNode>`, changed through `Arc::make_mut`), so the history's
copy of the main list, the checkpoint tails and the restored lists copy no box: the
history and the pages share one list. Code that walks pages mutably makes unique only
the boxes it changes (`fill_deferred` first looks for a deferred marker). hott: the two
list copies 57 + 50 ms → 5 + 13 ms, peak RSS 277 → 241 MB (230 MB with the incremental
re-layout off).

**Rejected.** Memoising line breaking per paragraph across iterations: it would save
the line breaking but not the walk, the hlist building and the rest of the state, and a
paragraph's inputs (state, fonts loaded so far) are hard to key. Restarting only from
the first changed node without landing: a `\pageref` early in a paper or a book (hott,
apssamp) would set most of the body again. Fingerprints by `Debug` text: the tails'
glyph lists made a checkpoint cost 0.3 ms; the layout nodes now derive `Hash`.
