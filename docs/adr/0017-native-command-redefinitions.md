# ADR-0017: One rule for redefinitions of natively implemented commands
Status: **accepted** (2026-11-07). Implemented in `crates/folio-doc/src/build/redefs.rs`;
SPEC §5.8 "Redefinitions of native commands", D-140, warning `W0313`.

**Context.** folio implements many kernel and class commands in Rust: footnotes and
their rule, headings and their number format, the contents lines, the bibliography
list, item labels, captions, page styles, theorems. Classes and styles redefine exactly
these. In the 2026-11-06/07 fidelity rounds about half of the bugs found against
pdflatex were one pattern: a style redefined such a command, and folio's native version
silently won. Each was fixed by its own patch (acl.sty's `\thebibliography` size,
`\normalsize` without `\let\@listi\@listI`, `\paragraph` at another `\@startsection`
level, `\@setsize`, caption fonts, title blocks). Nothing told the next agent which
redefinitions were still ignored, so each new one cost a page-by-page diagnosis.

**Decision.** Every redefinition (a definition or a `\let`) of a tracked name — the
table in `build/redefs.rs::family`, grouped into command families — is handled by one
rule, in this order:
1. **Expanded.** When the document itself calls the command (`\maketitle`, `abstract`,
   `\tableofcontents`, size commands with any body, lists and quotes), the expander runs
   the new definition and the builder lowers the result to tree nodes. Nothing new is
   needed; such a redefinition counts as followed unless its body calls internals the
   builder has no meaning for (a sectioning command over `\@sect`/`\secdef`).
2. **Read.** When native code is what "calls" it (LaTeX's own internals: `\@makefntext`
   from `\footnote`, `\@seccntformat` from `\@startsection`, `\l@section` from the
   contents), a reader, one per family, extracts the parameters the definition sets
   (rule width, mark box and indent, number suffix and space, dotted-line indents, label
   text, caption size and separator, label font) into `tree::KernelRedefs` or the
   existing length/name channels. The native implementation consults them. A reader
   accepts the kernel's shape and its common variants and refuses anything else (a body
   that tests or defines, an unknown shape).
3. **Warned.** When neither applies, folio keeps its own definition and emits **one**
   `W0313` "redefinition of `\x` by <file> is not followed" per command and file, where
   <file> is the executed package or class whose spliced region holds the definition (the
   expander exports the regions in `ParseStats::package_regions`), or the document.
   Only the last redefinition of a name counts (a later style may restore it).

**Consequences.**
- The corpus report ranks every ignored redefinition by documents (`grep W0313
  run/*/folio.out`), so the next family to read is chosen by data, not by diagnosis.
- Per-style patches are no longer the way to fix such a difference: add or extend the
  family's reader (generic over styles), or make the command expandable.
- A redefinition identical to the kernel's (a `.cls` that restates `article.cls`) is
  read like any other: readers return the kernel's parameters for it. Families without a
  reader warn for it too; that is accepted noise, since it marks commands folio would
  not follow if they differed.
- Page styles (`\ps@..`, `\@oddhead`..) stay warned: their native implementation is the
  page composer (`typeset/pages.rs`), changed only together with the float work.
- Rejected: executing LaTeX's internals (`\@makecaption` called from a native
  `\caption`) through the expander. The tree would then depend on token-level details of
  every style (`\sbox\@tempboxa`, `\ifdim\wd`), which is what folio does not emulate
  (ROADMAP working rule 3).
