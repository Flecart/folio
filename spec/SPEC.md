# Folio Language & Engine Specification — v0.1 (draft, 2026-11-05)

Folio compiles LaTeX *documents* to PDF. It aims for **best-effort compatibility with
the LaTeX authoring language** and it **defines its own semantics**. Where LaTeX is
inconsistent, this spec picks one consistent rule and records it in `DEVIATIONS.md`.

This document is normative. Where the code and the spec disagree, the code is wrong,
unless we change the spec deliberately, in a reviewed commit that also updates its tests.

Conventions: **MUST**/**SHOULD**/**MAY** have their RFC 2119 meanings. `§n` refers to sections here.

---

## §0 Goals and non-goals

**Goals**
1. Typical documents compile and look like their pdflatex output. Typical means articles,
   theses, books, beamer, using the top packages. Compatibility targets are in §9.
2. Clear semantics: the parse doesn't depend on runtime state the reader can't see.
3. One invocation produces the final output. References, citations and the TOC converge
   internally (§7). There are no "run it 3 times" rules.
4. Errors point at a source span and say what's expected.
5. Fast: no format files, no macro-level emulation of the kernel. Built-in features are native code.

**Non-goals**
- Emulating TeX's token-level machinery: catcode changes, `\expandafter` puzzles,
  `\csname` tricks, the output routine. Packages that need it are out of scope (§9.3).
  For those documents the `fallback` mode MAY delegate to a pdflatex-compatible engine
  (slimtex).
- Byte-identical output to pdflatex. The target is visual equivalence (§9.2).

---

## §1 Pipeline

```
source files ─▶ Lexer (§2) ─▶ Parser (§3) ─▶ AST ─▶ Expander (§4) ─▶ Document tree (§5)
     ─▶ Resolver (§7: counters, refs, cites, TOC, fixpoint) ─▶ Layout (§6) ─▶ PDF writer (§8)
```

Each stage is a pure function of its input plus explicit configuration. There is no
global mutable "catcode state".

---

## §2 Lexical structure

**§2.1 Encoding.** Source is UTF-8. On invalid UTF-8 the lexer MUST raise an error with the
byte offset. `\usepackage[utf8]{inputenc}` is accepted and ignored. Any other inputenc
encoding is transcoded once at load time.

**§2.2 Fixed character classes.** These never change at runtime:

| Char | Class | Meaning |
|---|---|---|
| `\` | escape | starts a command |
| `{` `}` | group | grouping / argument delimiters; MUST balance within a file |
| `$` | math shift | `$..$` inline; `$$..$$` is deprecated display (§5.6) |
| `&` | align tab | column separator, only inside alignment environments |
| `#` | parameter | only valid inside macro bodies (§4) |
| `^` `_` | sup/sub | only valid in math |
| `~` | active | non-breaking space |
| `%` | comment | to end of line; also eats the newline and the leading whitespace of the next line |
| space, tab, newline | whitespace | see §2.4 |
| everything else | letter/other | literal text |

**§2.3 Commands.** `\` followed by one or more ASCII letters `[A-Za-z]` is a *control word*.
Letters include `@` only inside `.sty`/`.cls` files or between `\makeatletter`/`\makeatother`.
That is the one supported catcode switch, and it is handled lexically. `\` followed by any
other single character is a *control symbol* (`\\`, `\,`, `\%`, `\&`, ...).

**§2.4 Whitespace.** After a control word, whitespace is skipped. One newline counts as
whitespace; one or more blank lines produce a `ParBreak` token. Runs of whitespace collapse
to a single `Space` token.

**§2.5 Verbatim.** `\verb<d>...<d>`, the `verbatim`/`lstlisting`/`minted`/`comment`
environments, and any environment registered as verbatim by a package module are lexed
raw up to their terminator. This is the only other lexer-mode change, and it is decided
lexically from the command name.

**§2.6 Positions.** Every token carries `(file, byte_start, byte_end)`. The positions
are carried into AST and layout nodes and used for diagnostics and (later) SyncTeX-like mapping.

---

## §3 Syntax

**§3.1 Grammar (informal).**
```
document  := preamble '\begin{document}' body '\end{document}' trailing?
body      := item*
item      := Text | Space | ParBreak | Command | Environment | Group | Math | Comment
Command   := '\' name args       -- args parsed by the command's signature (§3.2)
Environment := '\begin{' name '}' args body '\end{' name '}'
Group     := '{' item* '}'
Math      := '$' mathitem* '$' | '\(' .. '\)' | '\[' .. '\]' | math environments
```
`\begin`/`\end` names MUST match; a mismatch is an error that cites both spans.

**§3.2 Signatures.** Every known command has a signature in xparse notation:
`m` (mandatory `{}`), `o` (optional `[]`), `O{default}`, `s` (star), `t<c>` (token flag),
`r<>` (required delimited), `d<>` (optional delimited), `e{^_}` (embellishments),
`v` (verbatim). Signatures are *static*: they are declared by built-ins, by package
modules (§5.8), or by user definitions (§4). The parser looks a signature up in the
*definition scope* that is active at that point in the source (§4.3).

**§3.3 Unknown commands.** If a command has no known signature, the parser MUST:
1. emit a warning (`unknown command \foo`);
2. parse it greedily: any immediately following `[..]` and `{..}` groups become its arguments;
3. render it as its last mandatory argument. If it has none, render nothing.

This keeps unknown formatting commands readable rather than fatal.

**§3.4 Argument grammar.** An `m` argument is either a braced group or a single token
(`\frac12` → `\frac{1}{2}`). Whitespace is skipped before `m` arguments and is never
skipped before `o` arguments (D-003). `]` inside an optional argument is only allowed
inside braces.

---

## §4 Macros

User macros are **AST-level, hygienic-by-position templates**, not token-list rewriting.

**§4.1 Supported definition forms**
| Form | Semantics |
|---|---|
| `\newcommand{\x}[n][default]{body}` | error if `\x` is defined |
| `\renewcommand` | error if `\x` is *not* defined |
| `\providecommand` | define only if undefined |
| `\DeclareRobustCommand` | same as `\newcommand` without the error (robustness is meaningless here) |
| `\NewDocumentCommand{\x}{sig}{body}` (+ Renew/Provide/Declare) | full xparse signatures |
| `\newenvironment{e}[n][d]{begin}{end}` (+ renew, NewDocumentEnvironment) | `#1..` are usable in *begin*; in *end* they are also available (D-002) |
| `\def\x#1#2{body}` | undelimited parameters only; equivalent to `\newcommand` without the existence check. Delimited parameter text (`\def\x#1.{}`) is §9.3 (unsupported, warning, fallback) |
| `\let\a\b` | `\a` becomes an alias of `\b`'s *current* definition (a snapshot) |
| `\DeclareMathOperator{\op}{text}` (+ `*`) | math operator |
| `\newtheorem`, `\newcounter`, `\setcounter`, `\addtocounter`, `\stepcounter`, `\value`, `\arabic`/`\roman`/`\alph`/... | native (§5.4) |

**§4.2 Expansion.** A macro call is replaced by its body AST. Each `#n` is substituted
by argument *n*'s AST. The body is parsed **once, at definition time**, using the
signatures in scope at the definition. Recursion depth is limited to 1000 (an error with
the call chain shown).

**§4.3 Scope.** Definitions are scoped to the enclosing group or environment, as in
LaTeX. `\global` or `\gdef` makes a definition document-wide. A definition is visible
from its source position onward; a use earlier in the source never sees a later definition.

**§4.4 Conditionals (supported subset).** `\ifthenelse` (from ifthen) with
`\equal`, `\isodd`, `\value` comparisons, `\boolean`, `\newboolean`/`\setboolean`;
`\IfBooleanTF` and `\IfValueTF`/`\IfNoValueTF` inside NewDocumentCommand bodies;
`\newif\ifx` + `\xtrue`/`\xfalse` + `\ifx...\else...\fi` where the condition is a *declared
boolean*. Primitive token comparisons (`\ifx\a\b` on arbitrary tokens, `\if`, `\ifcat`)
are §9.3.

**§4.5 Lengths and counters** are typed values, not registers. `\newlength`,
`\setlength`, `\addtolength`, `\settowidth` (measured by layout and fed back through §7),
and `\the\x` are supported. The dimension units are pt, bp, mm, cm, in, pc, dd, cc, sp, em,
ex, plus glue `plus/minus` and fil orders. Expressions like `0.5\textwidth` and
`\dimexpr`/`\numexpr`/`calc` infix syntax are supported.

---

## §5 Document model

The expander produces a typed tree. The main node kinds:

**§5.1 Block:** Paragraph, Heading{level, starred, short_title, title, label}, List{kind,
items, options}, Float{kind, placement, content, caption, label}, Table/Tabular{colspec,
rows}, DisplayMath{env, rows, numbering}, Verbatim, Quote, Center/Flush, Minipage,
TitleBlock, Abstract, Bibliography, Toc/Lof/Lot, PageBreak/ClearPage, Raw (escape hatch).

**§5.2 Inline:** Text, Space(kind), Emph/Font{family, series, shape, size}, Math, Ref,
Cite, Footnote, Link, Image, Box{kind, width}, Kern/HSpace, LineBreak, Color.

**§5.3 Fonts.** NFSS semantics: the axes family/series/shape/size/encoding. `\textbf`,
`\bfseries`, `\emph` (toggles italic/upright), and the size commands `\tiny..\Huge`, which
use the class's size table. Declarations (`\bfseries`) last until the end of the group.

**§5.4 Counters.** These are native, with LaTeX's reset hierarchy (`\newcounter{x}[parent]`,
`\counterwithin`, `\numberwithin`) and `\thex` formatting macros. Users MAY redefine them.

**§5.5 Labels and refs.** `\label` binds to the most recent *refstepped* counter in scope
(LaTeX semantics, made explicit: D-004). `\ref`, `\pageref`, `\eqref`, `\autoref`,
`\cref`/`\Cref`, `\nameref`.

**§5.6 Math.** The math AST has atoms with TeX's classes (ord, op, bin, rel, open, close,
punct, inner). It covers fractions, radicals, scripts, `\left..\right`, `\middle`,
accents, operators with limits, matrices, `cases`, and the amsmath display environments
(`equation`, `align`, `gather`, `multline`, `split`, `aligned`, the `*` variants),
`\tag`, `\notag`, `\intertext`. `$$..$$` is accepted as `\[..\]` and gives a warning.

**§5.7 Classes.** `article`, `report`, `book`, `amsart`, `beamer` (phase 3), and `memoir`
(best effort) are *native class modules*. They provide the size tables, the sectioning
hierarchy, the page geometry defaults and the title and abstract layout. Class options:
`10pt/11pt/12pt`, `a4paper/letterpaper`, `twocolumn`, `twoside`, `draft`, `titlepage`.

**§5.8 Packages.** `\usepackage[opts]{name}` loads a **native package module**: Rust code
that registers signatures, environments, counters and layout hooks. There is no `.sty`
interpretation. Unknown packages produce a warning and are ignored. The command-level
fallback in §3.3 keeps the rest of the document compiling. The v0 module list is in §9.1.

---

## §6 Layout

The parts of TeX that are well designed are kept as specified algorithms.

**§6.1 Boxes and glue.** Same model as TeX: hbox/vbox, glue with stretch/shrink orders,
kerns, penalties, rules. Arithmetic is in **fixed-point scaled points (1/65536 pt)**, so
results are deterministic across platforms.

**§6.2 Line breaking.** Knuth–Plass total-fit, with TeX's badness, demerits, `\tolerance`,
`\pretolerance`, `\emergencystretch`, looseness, and Liang hyphenation using the TeX
pattern files (hyph-*.tex) for the active babel language. microtype-style protrusion and
expansion are a phase-2 feature (§9.1).

**§6.3 Page building.** Specified *independently* of TeX's output routine:
1. Main-column material is broken with TeX's page-cost formula
   (badness + penalty + insert costs).
2. Floats use LaTeX's placement rules, made explicit and deterministic:
   the `htbp!H` specifiers, `\topfraction`, `\bottomfraction`, `\textfraction`,
   `\floatpagefraction`, the counters `topnumber`, `bottomnumber` and `totalnumber`, and
   float order preserved per kind. The algorithm is spelled out in `spec/floats.md` (TODO);
   until then the behaviour is whatever the reference implementation does, plus tests.
3. Footnotes are inserts with `\skip\footins` and the rule, split across pages as TeX does.
4. Marks give running heads (fancyhdr semantics: first, last and top marks per page).
5. Two-column mode and `multicols` balancing.

**§6.4 Fonts.** Phase 1 uses TFM metrics with Type 1 embedding (CM, Latin Modern,
cm-super, the standard 35 via the PSNFSS map entries). The existing kpse and fonts crates
do this. Phase 2 adds OpenType via `fontspec`.

**§6.5 Math layout** follows TeX's Appendix G rules (TeXbook ch. 17–18 and App. G), using
the font parameters (`\fontdimen` of the symbol and extension fonts). This is a
specification we adopt verbatim, because it is well defined.

---

## §7 Resolution (multi-pass, internal)

Cross-references, citations, TOC, LOF/LOT, `\pageref`, `lastpage` and `\settowidth`
depend on layout. Folio iterates *expand → layout* until all resolved values are stable.
If there is no fixpoint after **5 iterations**, it emits a warning naming the
oscillating labels and keeps the last iteration. It MAY write a `.aux` for tool
compatibility, but it never reads one to decide its output, so stale-aux bugs can't
happen (D-005).

Bibliography: `\bibliography{}` plus `.bst` style via a built-in BibTeX-compatible
formatter for the standard styles (plain, unsrt, alpha, abbrv, and natbib's plainnat
family). biblatex uses the `.bbl` biber produces, if present (phase 2: native).

---

## §8 Output

PDF 1.5+ with object streams, compressed. It includes fonts (subset), images
(PNG/JPEG/PDF via the images crate), links and bookmarks (hyperref), document info, and
PDF/A later. Output is deterministic: `SOURCE_DATE_EPOCH` is honoured, and there are no
timestamps unless requested.

---

## §9 Compatibility

**§9.1 Package modules: target list by phase**

| Phase | Modules |
|---|---|
| 1 | article/report/book classes, amsmath, amssymb, amsthm, graphicx, hyperref (links, bookmarks, metadata), geometry, xcolor (named and model colours), inputenc/fontenc (T1, OT1), lmodern, babel (english, german, french, italian, spanish) |
| 1 | enumitem (common keys), booktabs, array, tabularx, multirow, longtable, caption/subcaption, float, url, footmisc (basic), fancyhdr, titlesec (basic), parskip, setspace, natbib, cleveref, siunitx (`\SI`, `\si`, `\num`, `S` columns) |
| 2 | microtype, listings, xparse-full, beamer, biblatex (bbl reading), multicol, wrapfig, mathtools, physics, tcolorbox (basic), fontspec + OpenType |
| 3 | tikz (a native subset: paths, nodes, `\draw`/`\fill`/`\node`, basic libraries), pgfplots (likely fallback) |

**§9.2 Conformance measurement.** The corpus is `tests/corpus`. For each document:
- `compiles`: no errors;
- `text`: word-level diff of `pdftotext` output against pdflatex (or slimtex), within a threshold;
- `layout`: page count equal, with per-page line counts within ±1;
- `visual`: per-page image similarity, SSIM ≥ 0.95 at 72 dpi;
- `structure`: headings, TOC entries, refs and cites resolve to the same strings.

A document is **Level A** if all five checks pass, **Level B** if it compiles and passes
text and structure, and **Level C** if it compiles. We track the percentage at each level
on the corpus and on a sample of real arXiv sources.

**§9.3 Unsupported (with explicit diagnostics).** These are recognised and reported with a
specific message:
- catcode changes other than `\makeatletter` and verbatim;
- `\expandafter`, `\csname`, `\edef`, `\noexpand`;
- delimited `\def`;
- primitive `\if*` on tokens;
- `\output`;
- low-level `\vsplit` and `\lastbox`;
- `\loop...\repeat`.

In `--fallback=auto` mode, if any of these is hit the whole document is compiled with
slimtex instead, and folio says so.

---

## §10 Diagnostics

Every message has: severity, code (`E0001`...), source span with a snippet, explanation,
and a fix-it when one is known. Errors don't stop compilation unless they're fatal;
folio recovers at the next paragraph or environment boundary and reports all errors at
the end. Exit status is 0 (ok), 1 (errors), or 2 (fatal).
