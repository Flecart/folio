# Deliberate deviations from LaTeX

Each entry records the LaTeX behaviour, the Folio behaviour, why we changed it, and the
compatibility impact. Add an entry whenever the spec picks a consistent rule over LaTeX's
actual behaviour. Number entries sequentially and never reuse an ID.

| ID | LaTeX behaviour | Folio behaviour | Rationale | Impact |
|---|---|---|---|---|
| D-001 | Catcodes can change anywhere, so a file's meaning depends on runtime state | Character classes are fixed (§2.2), except for `\makeatletter` and verbatim, both decided lexically | Lets a parse be done without executing anything; makes tooling and error messages possible | Packages and documents that play catcode tricks are unsupported (§9.3) and go to fallback |
| D-002 | In `\newenvironment`, `#1` can't be used in the *end* code; users work around it by saving to a macro | Arguments are available in both the begin and end code | Removes a common workaround; a superset of LaTeX's behaviour | None (only accepts more documents) |
| D-003 | Whether spaces are skipped before arguments varies with the command: optional args after spaces are sometimes taken, sometimes not (e.g. `\\ [1pt]`) | Whitespace is never skipped before an optional `[..]`; it is always skipped before a mandatory `{..}` | One predictable rule | Rare: `\\ [x]` now yields the text "[x]" (same as amsmath's fix in LaTeX) |
| D-004 | `\label` binds to `\@currentlabel`, which is whatever was last refstepped. That gives surprising results, e.g. a label in a figure *before* the `\caption` refers to the section | Same rule, but `\label` before `\caption` in a float binds to the float, and folio warns | Fixes the most common real bug; the warning keeps it visible | Documents that relied on the buggy behaviour get a different number (and a warning) |
| D-005 | The `.aux` from the previous run drives refs, so results depend on how many runs you did and on stale aux files | Internal fixpoint (§7); the aux is never read | Deterministic, single-invocation output | `\nofiles` tricks and aux-reading hacks are meaningless |
| D-006 | `$$..$$` is plain TeX display math, with spacing that differs from `\[..\]` and with `fleqn` problems | Treated as `\[..\]`, with a warning | One display-math semantics | Tiny vertical-spacing differences |
| D-007 | An undefined command is a hard error and LaTeX stops (interactively) | Warning plus greedy rendering (§3.3) | Best-effort output; you see every problem at once | Output exists where LaTeX would have none |
