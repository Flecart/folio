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
  For those documents the `fallback` mode MAY delegate to an installed `pdflatex`
  (§9.3).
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
encoding is transcoded once at load time: the CLI reads a file (main file or `\input`
file) that is not valid UTF-8 as ISO 8859-1, the `latin1` of 8-bit documents. Recovery: each invalid byte is replaced by `?`,
so all byte offsets stay those of the file; every invalid sequence is reported (`E0001`),
the first 20 individually. A leading byte-order mark is skipped.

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

A line end is `\n`, `\r\n` or `\r`; form feed is whitespace. The "only valid in ..." rules
are reported by the parser (§3), not the lexer.

**§2.3 Commands.** `\` followed by one or more ASCII letters `[A-Za-z]` is a *control word*.
Letters include `@` only inside `.sty`/`.cls` files or between `\makeatletter`/`\makeatother`.
That is the one supported catcode switch, and it is handled lexically: it takes effect at
the token `\makeatletter` and lasts until `\makeatother` or the end of the file, regardless
of groups (D-010). In a package region (§5.8) `@` is a letter throughout: a
`\makeatletter`/`\makeatother` there sits in a macro body in practice (quantumarticle's
`\@maketitle`) and takes effect only when that macro runs, so it does not change how the
file is read (D-121). `\` followed by any other single character is a *control symbol*
(`\\`, `\,`, `\%`, `\&`, ...); `\` followed by a space, tab or line end is the control
space `\ `. A `\` at the end of the input is an error.

`\ExplSyntaxOn`..`\ExplSyntaxOff` is also recognised lexically, only so that the region can
be reported: inside it `_` and `:` are letters and whitespace produces no tokens. It is a
catcode change, so it is §9.3 (unsupported, fallback).

**§2.4 Whitespace.** After a control word or the control space, whitespace is skipped. One
newline counts as whitespace; one or more blank lines produce a `ParBreak` token, also
directly after a control word. A blank line is a line containing only whitespace; the line
after a comment counts (the comment ate the previous line end). Runs of whitespace collapse
to a single `Space` token.

**§2.5 Verbatim.** `\verb<d>...<d>`, the `verbatim`/`lstlisting`/`minted`/`comment`
environments, any environment registered as verbatim by a package module, and a user
environment whose begin code calls `\verbatim` (`\newenvironment{x}{\small\verbatim}
{\endverbatim}`, also fancyvrb's `\Verbatim`/`\VerbatimEnvironment`) are lexed raw up to
their terminator; the user environment's begin and end code run around the raw text.
A user environment whose begin code calls `\verbatim@start` and `\openout` writes its
body to a file that its end code reads back (lshort's `example`, D-082): its body is kept
raw *and* parsed as material (a contained region), the begin code does not run, and in
the end code `\verbatiminput{..}` is the raw body as a `verbatim` environment and
`\input{..}` the parsed body. An `\input` of a name built from `\jobname` that is not
found stays a command (§5.8 "Document files") so such end code can read it. Any other
`\write<stream>{text}` is a §9.3 construct (`W0112`) that takes its stream and its text
as arguments, so the text is never printed. This is the only other lexer-mode change, and it is decided
lexically from the command name: the parser, which knows the name, asks the lexer for the
raw text and restarts lexing after it. Precisely:
- A `v` argument (`\verb`, `\url`, `\lstinline`, xparse `v`) starts after optional blanks
  (D-011). If it starts with `{` it extends to the matching `}` (braces nest, `\` escapes
  the next character); otherwise its first character is the delimiter, which must not be
  a letter or whitespace, and the argument ends at the next occurrence on the same line.
  A missing terminator is an error (`E0004`); the argument then ends at the line end, and
  a braced one at the next blank line (no verbatim argument spans paragraphs, §10). A `}`
  where the argument should start (`{\href }`) is a missing argument (`E0107`, not
  reported at the end of a macro body, where TeX takes the argument from the text after
  the use); the `}` is left to the group.
- A verbatim environment first parses its arguments normally (`\begin{lstlisting}[..]`),
  then its body is the raw text up to the first exact `\end{name}`. A missing terminator is
  an error (`E0005`) and the body runs to the `\begin{document}` (in the preamble) or the
  `\end{document}` (§10). The body of `comment` is discarded later. An *opaque*
  environment (signature flag `@opaque`) is discarded like `comment`, but
  `\begin{name}`/`\end{name}` nest inside it. A *foreign* environment (flag `@foreign`:
  `tikzpicture`, `scope`) is parsed, but its body is code of its own language: no §2.2
  mode errors and no unknown-command warnings inside it (its module reports what it does
  not understand), and the commands a signature file declares `@in=env` exist only
  there (TikZ's `\path`, which shadows url's `\path` in pictures; one-letter accents
  such as `\c`, `\r`, which are loop variables in pictures and take no argument there).
- The registry of verbatim environments is part of the signature table (§3.2): package
  modules and signature files add to it.

**§2.6 Positions.** Every token carries `(file, byte_start, byte_end)`. The positions
are carried into AST and layout nodes and used for diagnostics and SyncTeX (§9.4).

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
mathitem  := atom | Group | Command | atom? ('^' operand | '_' operand | "'")+ | LeftRight
operand   := Group | one item (a character, or a command with its arguments)
LeftRight := '\left' delim (mathitem* '\middle' delim)* mathitem* '\right' delim
```
`\begin`/`\end` names MUST match; a mismatch is an error that cites both spans.

Details:
- In math, each character is an atom with TeX's default class (`+-*` bin, `=<>:` rel,
  `([` open, `)]!?` close, `,;` punct, everything else ord). A zero-argument command with a
  math class in its signature (`\alpha`, `\sum`, `\leq`) is a symbol atom. Spaces and
  comments in math produce no nodes. A base takes at most one superscript and one
  subscript (`E0113`); primes `'` count as part of the superscript, so `f'^2` is legal.
  `\limits`/`\nolimits` attach to the preceding atom.
- In an alignment environment (`tabular`, `array`, `align`, `matrix`, ...: signature flag
  `@align`) the body is a list of rows; `&` separates cells and the row terminators `\\`,
  `\tabularnewline` and `\cr` (with their own arguments, e.g. `\\[2pt]`) end a row; outside
  math, blanks before the `[` are skipped (array's `\@arraycr` looks for it with
  `\@ifnextchar`: `\\ [3pt]`), in math alignments not (amsmath's `\new@ifnextchar`). Only
  `&`/terminators at the top level of the body count; nested groups and environments have
  their own content. In a column specification `*{n}{cols}` and `*n{cols}` (an unbraced
  count) repeat `cols` n times. A command argument whose signature flag is `@alignarg` (amsmath's
  `\substack`) is read the same way: its braced content is one list of rows. Expansion
  can bring terminators and `&` into a cell (`\@author` in a title tabular): they end
  the row or cell there. A macro expanded in a cell may close the alignment and open
  another (the NeurIPS/ICLR styles' `\And` = `\end{tabular}\hfil\linebreak[0]\hfil
  \begin{tabular}[t]{c}..`): the alignment ends at that closer, the material after it
  follows the environment, and the reopened alignment takes the later rows and cells.
- Inline math ends at a paragraph break (an error, `E0109`). A blank line inside display
  math or a math environment is an error (`E0124`) and is ignored.
- Recovery: braces and `\end` are trusted most. A construct that is not closed when an
  enclosing `}` or a matching outer `\end{..}` arrives is reported as unclosed and the
  enclosing construct takes the terminator. A `\end{x}` that matches no open environment
  closes the innermost one with a mismatch error (typo assumption), unless that
  environment's own `\end` follows later in the file: then the `\end{x}` is stray and is
  reported (`E0104`) and ignored, so that it cannot close a `figure` (and the next
  `\end{figure}` the document) around it. One with nothing open is reported and ignored,
  as is an unmatched `}`. Recovery never discards the document: see §10 *Error
  containment*.
- Nesting of groups, environments, math and arguments is limited to 96 levels (`E0117`);
  deeper material is kept flat, so no input can exhaust the parser's stack.

**§3.2 Signatures.** Every known command has a signature in xparse notation:
`m` (mandatory `{}`), `o` (optional `[]`), `O{default}`, `s` (star), `t<c>` (token flag),
`r<>` (required delimited), `d<>` (optional delimited), `e{^_}` (embellishments),
`v` (verbatim). Also `R<>{d}`, `D<>{d}`, `E{..}{..}`, `g`/`G{d}`, `b` (environment body),
and the prefixes `+` and `!` (accepted; `+` is informational, `!` is the default for
optional arguments, D-003); `>{..}` processors are ignored. Signatures are *static*: they
are declared by built-ins, by package modules (§5.8), or by user definitions (§4). The
parser looks a signature up in the *definition scope* that is active at that point in the
source (§4.3).

The built-in signatures are data files (`crates/folio-syntax/signatures/*.sig`): the kernel
is always loaded; `\documentclass{c}` and `\usepackage{p}` / `\RequirePackage{p}` load the
file of `c`/`p` (and what it requires) into the document-wide layer at that point. Besides
the argument specs, an entry can say: which arguments are parsed in text or math mode
(e.g. `\text{..}` is text inside math, `\label{..}` is always text), that its arguments do
not open scopes (`\AtBeginDocument`, `\ifthenelse`), that its arguments are key-value or
code strings in which the mode errors of §2.2 are not reported (`\usepackage[sort&compress]`),
that an argument names a new command or environment (`\newtheorem`, `\newcounter`,
`\newlength`), and, for environments, that the body is math, an alignment, or verbatim.
TeX's box specifications are part of the box primitives' syntax (`@boxspec`):
`\hbox to <dim>{..}`, `\vbox to <dim>{..}`, `\vtop spread <dim>{..}` (the dimension is
read up to the body's `{`), and a body delimited by `\bgroup`..`\egroup` in the same list
(`\hbox to 0pt\bgroup\hss x\hss\egroup`, as conference styles write their title boxes).
`\hbox to w` sets its content's glue to `w`; `\vbox to h` sets its list's glue to `h`;
`spread` is read and ignored (natural size). An `\hbox` met in vertical mode is appended
to the vertical list with interline glue (no paragraph, `\parskip` or indentation); in a
paragraph it is an inline box. `\leavevmode` starts a paragraph in vertical mode (its
indentation, or a pending item label: `\item[]\leavevmode\vskip 3pt` leaves a line) and
does nothing in a paragraph.

**§3.3 Unknown commands.** If a command has no known signature, the parser MUST:
1. emit a warning (`unknown command \foo`);
2. parse it greedily: any immediately following `[..]` and `{..}` groups become its arguments;
3. render it as its last mandatory argument. If it has none, render nothing.

This keeps unknown formatting commands readable rather than fatal. The warning is given
once per name, at the first use (the AST records the number of uses); a similar known name
is offered as a fix-it. Unknown environments are treated the same way (`W0002`): greedy
arguments, body in the surrounding mode. Inside the arguments of an unknown command and the
body of an unknown environment the mode errors of §2.2 (`&`, `#`, `^`, `_` out of place)
are not reported, since such material often has its own syntax (TikZ, pgfplots). A control
word that starts with `if` and has no signature is parsed as a conditional (§4.4) if a
`\fi` closes it. Otherwise it is not a conditional but a macro of a package folio does not
know (`\iftoggle{x}{..}{..}` without etoolbox): the parse is undone and it is an unknown
command as above, and so is every later use of the name (§10).

**§3.4 Argument grammar.** An `m` argument is either a braced group or a single item
(`\frac12` → `\frac{1}{2}`): one character, or a control sequence *together with its own
arguments* (`\sqrt\frac12` → `\sqrt{\frac{1}{2}}`, D-012). Whitespace (and comments) is
skipped before `m`, `r`, `R` and `v` arguments and is never skipped before the optional
kinds `o`, `O`, `d`, `D`, `s`, `t`, `e`, `g` (D-003), except that a signature with the flag
`@optspace` (`\ProvidesPackage`, `\ProvidesClass`, `\ProvidesFile`) skips blanks and one line
end before its `o` arguments, as LaTeX's `\@ifnextchar` does (`\ProvidesPackage{x}` + line
end + `[date]`); comments are skipped before every argument. `]` inside an optional argument
is only allowed inside braces. A `}` where a mandatory argument should start is a missing
argument (`E0107`), except at the end of a macro body (the argument follows the use, as
in TeX), in a lenient argument (§2.5 `@lenient`/`@larg`/`@name`: `\cmd{\label}`,
`\setsecheadstyle{\scshape\MakeUppercase}`) and in an argument of a user macro, whose
body may supply it (`\B{\c}{c}` with the body `#1{#2}`). An optional
argument that is not closed at all is re-read up to the first `]` at brace level 0 after
its `[` (comments and escaped characters skipped), which is where TeX's delimited scanning
ends, with warning `E0108` (D-033); ICML's `\twocolumn[ .. % ]` relies on it. Every argument,
braced or single, is a definition scope (§4.3) unless the command's signature says
otherwise.

---

## §4 Macros

User macros are **AST-level, hygienic-by-position templates**, not token-list rewriting.

**§4.1 Supported definition forms**
| Form | Semantics |
|---|---|
| `\newcommand{\x}[n][default]{body}` | error if `\x` is defined; the definition is then ignored |
| `\renewcommand` | error if `\x` is *not* defined; it is defined anyway (no error for `\the<counter>` and internal `@` names, which native code defines: D-043; none inside a macro body, which runs later) |
| `\providecommand` | define only if undefined |
| `\DeclareRobustCommand` | same as `\newcommand` without the error (robustness is meaningless here) |
| `\NewDocumentCommand{\x}{sig}{body}` (+ Renew/Provide/Declare) | full xparse signatures |
| `\newenvironment{e}[n][d]{begin}{end}` (+ renew, NewDocumentEnvironment) | `#1..` are usable in *begin*; in *end* they are also available (D-002) |
| environ's `\NewEnviron{e}[n][d]{code}[final]` (+ `\RenewEnviron`) | an environment whose body is `\BODY` in *code* (an `+b` argument after the `n`) |
| `\def\x#1#2{body}` | equivalent to `\newcommand` without the existence check. Delimited parameter text maps onto argument kinds where it can (below); other shapes are §9.3 (unsupported, warning, fallback) |
| `\let\a\b` | `\a` becomes an alias of `\b`'s *current* definition (a snapshot) |
| `\DeclareMathOperator{\op}{text}` (+ `*`) | math operator |
| `\newtheorem`, `\newcounter`, `\setcounter`, `\addtocounter`, `\stepcounter`, `\value`, `\arabic`/`\roman`/`\alph`/... | native (§5.4) |

**Delimited parameters** (`\def` outside package code). Each parameter of a `\def`'s
parameter text with a delimiter becomes an argument kind of the macro's signature, so its
uses are parsed by the definition's shape: `[#1]` is an optional `[..]` argument, `(#1)`
(any two different single characters around the parameter) a required delimited one, and
`#1<delimiter>` (a control word such as `\eal`, or characters such as `.` or `,`; literal
text before the first parameter is matched and skipped when present) reads the material up
to the delimiter at brace level 0, skipping comments and escaped characters, and consumes
the delimiter: `\def\bal#1\eal{\begin{align}#1\end{align}}` makes `\bal x&=1\\ y&=2
\eal` an `align`. The argument is parsed in the mode its `#n` has in the body (§4.2: an
alignment body makes it lenient). It never reaches past `\begin{document}` or
`\end{document}` (§10); a use whose delimiter does not follow is `E0107` (in a macro
body, where the delimiter may come from an argument, a §9.3 construct reported when the
body is expanded). A delimited `\def` of an already defined name inside an open
`\bgroup`/`\begingroup` stays §9.3: folio does not scope definitions by them, and the
new shape would outlive the group. Still §9.3: a
literal with no parameter (`\def\x.{}`), a lead before an undelimited parameter, `#{`,
and a parameter delimited by an end of line (meaningful only under `\obeylines`). Inside
a macro body the parameters of a nested `\def` are `##1`.. (`\def\do##1{..}`), which are
undelimited.

"Defined" means: a built-in signature or a user definition is visible at that point.
A class's signature file may mark a kernel name `@undefined` when the class does not
define it: `book` has no `abstract` environment (memoir and amsbook do), so a book may
`\newenvironment{abstract}` without `E0201`.
`\gdef` is `\def` with `\global`; `\edef`/`\xdef` are §9.3 and are treated as `\def`/`\gdef`.
A `\newcommand` in a branch of a conditional or in an argument of a test command
(`\ifthenelse`, `\ifbool`, `\@ifundefined`, ...: transparent commands named `if..`,
`If..`, `@if..`) is not an `E0201` redefinition of the same name in another branch: only one
branch runs. The parameter text of `\def` ends at a `}` or a blank line as well as at `{`:
`\def\x}` at the end of a macro body (`\def\@pnumwidth}` in titletoc) takes its body from
the text after the use, which folio does not model (an empty body, no error). The *structural*
built-ins the grammar depends on — `\begin`, `\end`, `\else`, `\or`, `\fi`, `\left`,
`\right`, `\middle`, `\global`, the definition forms, `\usepackage`, `\documentclass` and
the built-in conditionals — cannot be redefined: a `\def`, `\let`, `\newcommand` or `\newif`
of one keeps the built-in signature (it may still be executed by the expander), so no
package or preamble can change how the document is parsed (§10).
`\let\a\b` with `\b` a built-in makes `\a` an alias that expands to `\b`; with `\b`
undefined, `\a` is undefined too. `\let\oldX=\X` of a built-in environment `X`
(`thebibliography`, the lists, `figure`, ...) makes `\begin{oldX}..\end{oldX}` that
environment, so a style that renews `X` around `\begin{oldX}` (jheppub's bibliography)
keeps it. A package's fallback definition of a built-in in a branch the expander does not
take (acl.sty's `\def\href#1#2{{#2}}` when hyperref is not loaded) still gives the parser
its signature; hyperref's `\href` reads its URL and text from either form. `\newif` requires a name starting with `if`; it defines
`\if<name>`, `\<name>true` and `\<name>false` document-wide. `\DeclareMathOperator{\op}{t}`
expands to `\operatorname{t}` (`\operatorname*` for the starred form).

Environment begin code may leave environments (or `\[`) open, and the end code then closes
them, innermost first: `\newenvironment{mytab}{\begin{tabular}{ll}}{\end{tabular}}`. The
body of a use is placed inside the innermost open environment and parsed in its mode (an
alignment, math, ...). An end code that does not close exactly what the begin code left
open is an error (`E0205`). A *command* body may likewise only open environments
(`\newcommand\be{\begin{eqnarray}}`, `\def\bdm{\[}`) or only close them
(`\newcommand\ee{\end{eqnarray}}`): a use of the opener starts a region, parsed in the
mode of the innermost environment it opens (math, an alignment) and ended by the next use
of a closer at the same brace and environment depth; the expander moves the region's
material into the environment (D-002) and expands it in that mode (macros take their math
version). Material after such an opener in a user environment's begin code
(`{\begin{figure}\mybeginframe\centering}`) is inside the environment it opened. In a
definition the command form of an environment (`\wrapfigure[#1]{r}{#2}` .. `\endwrapfigure`,
an environment name with no command of that name) is its `\begin`/`\end`. A body that both opens and closes without balancing is token-level behaviour:
§9.3 (`W0111`).

**§4.2 Expansion.** A macro call is replaced by its body AST. Each `#n` is substituted
by argument *n*'s AST. The body is parsed **once, at definition time**, using the
signatures in scope at the definition. Recursion depth is limited to 1000 (an error with
the call chain shown).

Details:
- Because a body may be used in text or in math, a command body is parsed at definition
  time in both modes; a use expands the version that matches the mode of the use site.
  An argument whose `#n` occurs only in math in both versions (`\newcommand\m[1]{$#1$}`)
  is parsed in math mode at the use site, and one that occurs only in text
  (`\newcommand\t[1]{\text{#1}}`) in text mode; otherwise the argument takes the mode of
  the use site. An argument whose `#n` occurs only in label, key or code arguments
  (`\def\sec#1{Section~\ref{#1}}`, `\newcommand\figref[1]{Figure~\ref{#1}}`) is read as
  they are: `_`, `^`, `&` and `#` there are no mode errors (`E0110`). So is one whose
  `#n` occurs in an alignment body (`\newcommand\pmqty[1]{\begin{pmatrix}#1\end{pmatrix}}`):
  its `&` and `\\` are the alignment's, and after the substitution they split the cell
  and the row they land in.
- A parameterless body that is just another command with arguments, none of them given
  (`\renewcommand\cite{\citep}`, `\def\m{\mathbf}`, `\newcommand\newcite{\citet}`), makes
  the name an *alias*: a use is parsed with that command's signature and stands for it,
  as TeX would read the arguments after the expansion.
- Arguments are substituted unexpanded; the result is expanded again. Each argument keeps
  the definitions of its use site (closures), so nested definitions work: in a body nested
  `d` levels deep, `#n` written with `2^d` hashes (`#1`, `##1`, `####1`) refers to the
  enclosing definition at that level. Absent optional arguments take their default
  (expanded where the macro was defined) or, for xparse, the value `-NoValue-`.
- A use that was parsed with greedy arguments because the command was unknown at that
  point (typically inside a body written before the definition) is matched against the
  real signature at expansion: `{..}` groups fill `m` arguments, `[..]` fills `o`, and
  unconsumed groups stay in the text.
- Unknown commands that only appear inside bodies are reported (`W0001`) at their first
  expansion.
- Expansion has an output budget (default 4 million nodes, `E0204`) and a nesting limit
  for the expanded tree (300, `E0117`), so no input can exhaust memory or stack.

**§4.3 Scope.** Definitions are scoped to the enclosing group or environment, as in
LaTeX. `\global` or `\gdef` makes a definition document-wide. A definition is visible
from its source position onward; a use earlier in the source never sees a later definition
(a later definition of a command used earlier gives `W0006`).

Scopes are: groups, environments, math formulas, alignment cells, `\left..\right`, and
the arguments of commands whose signature does not mark them transparent (D-013). The
branches of conditionals are not scopes. `\global` applies to the definition (or boolean
assignment) that follows it; before anything else it is ignored. Parser and expander use
the same scope rules.

**§4.4 Conditionals (supported subset).** `\ifthenelse` (from ifthen) with
`\equal`, `\isodd`, `\value` comparisons, `\boolean`, `\newboolean`/`\setboolean`;
`\IfBooleanTF` and `\IfValueTF`/`\IfNoValueTF` inside NewDocumentCommand bodies;
`\newif\iffoo` + `\footrue`/`\foofalse` + `\iffoo...\else...\fi` where the condition is a
*declared boolean*; the constant conditionals `\iftrue`/`\iffalse` (common as block
comments); etoolbox's tests (below); and the structural definedness and meaning tests below.
Primitive-conditional parsing (`\if..` up to `\fi`) applies only to the names declared as
conditionals (the kernel's primitives, `\newif`) and to unknown `\if..` names that a `\fi`
closes (§3.3); an `\if..` name with a signature (etoolbox's `\ifbool{x}{T}{F}`, a user
`\newcommand\ifmine[2]`) is a macro with braced arguments and has no `\fi`. Other primitive
conditionals (`\ifnum`, `\ifdim`, `\if`, `\ifcat`, `\ifcase`, ...) are §9.3, except an
`\ifcase\m` whose `\m` has fixed digits as its meaning (an xkeyval choice key's index,
§5.8): its `\or` branch of that number, else the `\else` branch, is expanded.

Details:
- Conditionals are parsed structurally: `\if..` opens, `\else`/`\or` separate branches and
  `\fi` closes; branches must be balanced with respect to braces and environments (D-014).
  A stray `\else`/`\or`/`\fi` is an error (`E0119`), an unclosed conditional too
  (`E0120`). A control word starting with `if` that has no signature is parsed the same
  way and reported as unsupported, so that its `\fi` still matches. `\repeat` closes the
  `\if..` of a `\loop` (which is §9.3).
- The expander evaluates what it can decide in source order: declared booleans (local to
  groups unless `\global`), `\iftrue`/`\iffalse`, `\IfBooleanTF`/`\IfValueTF` on the
  substituted argument, and `\ifthenelse` tests built from `\equal` on literal text (an
  argument that is not plain text, such as a formula, never equals plain text:
  `\equal{#2}{}` is false for `$a,b$`),
  `\isodd` and integer comparisons of literals, `\boolean`, `\not`, `\and`, `\or`
  (`\not` binds tightest, then `\and`). Tests that depend on counters or lengths
  (`\value`, `\lengthtest`) stay in the expanded tree for the document stage (P3).
- *Class and engine booleans.* At `\documentclass` (and `\LoadClass`) the standard
  classes' layout switches are declared booleans, set from the class options and whether
  the class is a book: `\if@twocolumn` (`twocolumn`), `\if@twoside` (`twoside`, or a book
  without `oneside`), `\if@openright` (`openright`, or a book without `openany`),
  `\if@titlepage` (`titlepage`, or a class with chapters without `notitlepage`),
  `\if@mainmatter` (true) and `\if@openbib`. A native class's signature file can declare
  its own option booleans with `@if=EXPR` (IEEEtran's `\ifCLASSOPTIONcompsoc`,
  `\ifCLASSOPTIONjournal`, `\ifCLASSINFOpdf`, ...), set from the class options. Loading
  `ifpdf`, `ifxetex`, `ifluatex` or `iftex` declares their engine tests as for pdfTeX
  producing PDF (`\ifpdf`, `\ifPDFTeX`, `\ifpdftex` true; `\ifxetex`, `\ifXeTeX`,
  `\ifluatex`, `\ifLuaTeX` false).
- *Defined* (at a point of the expansion) means: a built-in signature (the kernel and the
  signature files of the classes and packages loaded so far), a user definition or `\let`
  in scope, a `\newif` boolean (`\ifx`, `\xtrue`, `\xfalse`), a user environment
  (`\x`, `\endx`), a counter (`\c@x`, `\thex`: the class's and `\newcounter`'s), or a
  register from `\newlength`/`\newdimen`/`\newcount`/... .
- `\ifdefined\cs` tests the control sequence that follows. `\ifcsname..\endcsname`
  expands the material up to `\endcsname`, which must give plain text, and tests that
  name. `\@ifundefined{name}{T}{F}` does the same with its argument, and also counts a
  name `\let` to `\relax` as undefined (as LaTeX does).
- `\ifx A B` compares the next two tokens (a `#n` stands for the first token of its
  argument): two characters by equality; control sequences by meaning, following `\let`
  aliases: both undefined → true; the same built-in → true; two macros → true if they
  are the same definition or have equal signatures and equal bodies (the same AST);
  a macro with no arguments and an empty body equals `\@empty`; a control sequence
  `\let` to a character equals that character (D-027).
- `\@ifpackageloaded{p}{T}{F}` (`\@ifclassloaded`) is true once `\usepackage`,
  `\RequirePackage` or `\documentclass` of `p` has been expanded, including packages
  executed in the class-author subset (§5.8). `\IfFileExists{f}{T}{F}` asks the file
  oracle of the expansion options (the CLI: the document directories of §5.8, then kpathsea,
  trying `f` and `f.tex`); without an oracle every file is missing.
- `\@ifnextchar c{T}{F}` looks at the next item of the expanded sequence, skipping
  spaces: T if it is text starting with `c` (or, for `[`, a left-over optional argument),
  otherwise F; nothing is consumed; `\@ifnextchar\bgroup` is always F (D-042). With a
  control sequence, `\@ifnextchar\cs{T}{F}` is T if the next item is the command `\cs`;
  the test token is never expanded.
- `\string\cs` is the text `\cs` (the command's parsed arguments, if any, follow as
  content; a macro parameter is replaced by its argument first), so `\texttt{\string#1}`
  prints a command's name instead of running it.
  `\@ifstar{T}{F}` is the same test with `*`, and consumes the star. `\bgroup` and
  `\egroup` are commands without arguments and without effect in the document.
- *Kernel switches.* Before any class sets them, the kernel's `\newif` switches have
  their LaTeX values: `\if@tempswa` false, `\if@filesw` true, `\if@compatibility`,
  `\if@twocolumn`, `\if@twoside`, `\if@reversemargin`, `\if@openright` false,
  `\if@mainmatter` true, and the list and section internals (`\if@nobreak`,
  `\if@noskipsec`, `\if@inlabel`, `\if@newlist`, `\if@afterindent`, ...). `iftex` also
  declares `\iftutex`, `\ifptex`, `\ifuptex`, `\ifluametatex` false.
- *Mode tests* (D-090). `\ifmmode` is true where the conditional is expanded in math
  (a macro body takes the mode of its use), `\ifhmode` is true in text, `\ifvmode` is
  false: folio treats text material as horizontal mode.
- *Key=value option switches* (§5.8). kvoptions' `\DeclareBoolOption[init]{key}` declares
  the switch `\if<prefix><key>` (prefix from `\SetupKeyvalOptions{family=..,prefix=..}`,
  default `<package>@`), `\DeclareComplementaryOption{a}{b}` sets `b` to the opposite,
  `\DeclareStringOption[init]{key}` the macro `\<prefix><key>`; `\ProcessKeyvalOptions`
  (`*`: with the class options) sets them from the package's `key` or `key=value`
  options. xkeyval's `\define@boolkey{fam}[mp]{key}[default]{code}` declares
  `\if<mp><key>` (default `mp` `KV@<fam>@`), set by `\ProcessOptionsX` and by
  `\setkeys[mp]{fam}{key=value,..}` in package code; `\define@choicekey*[mp]{fam}{key}
  [\val\nr]{choices}[default]{\def\m{\nr}}` (or `{\def\m{#1}}`) makes `\m` the chosen
  value's index (or the value) when those set the key.
- *`\expandafter` idioms* (outside package code) whose effect is structural: `\expandafter\ifx\csname
  x\endcsname\relax T\else F\fi` is `\ifcsname x\endcsname F\else T\fi`;
  `\expandafter\def\csname name\endcsname` (and `\gdef`, `\edef`, `\xdef`, `\let`,
  `\newcommand`, `\renewcommand`, `\providecommand`, `\DeclareRobustCommand`) defines the
  literal `name` (no commands or parameters in it); `\expandafter\def\expandafter\x
  \expandafter{\x more}` appends to `\x` (`\appto`, `\gappto` for `\gdef`). Other uses of
  `\expandafter` are §9.3.
- `\detokenize{..}` is its material as text, as written (a `#n` replaced by its
  argument first), so a long string with `_` or `#` prints as typed.
- `\ifx A B` with an argument that is empty or has several tokens compares the first two
  tokens of the test after substitution, as TeX does: `\ifx\relax#1\relax` with an empty
  `#1` compares `\relax` with the first token of the true branch (which is consumed).
- etoolbox (a signature file, executed by the expander): `\newbool`/`\providebool`
  (the boolean `\if<name>` of `\newif`), `\setbool{x}{true}`, `\booltrue`, `\boolfalse`,
  `\ifbool{x}{T}{F}`, `\notbool`; toggles `\newtoggle`, `\providetoggle`, `\settoggle`,
  `\toggletrue`, `\togglefalse`, `\iftoggle`, `\nottoggle`; `\ifdef{\cs}`, `\ifndef`,
  `\ifundef` (`\relax` counts as undefined), `\ifcsdef{name}`, `\ifcsndef`, `\ifcsundef`,
  `\ifdefempty`, `\ifcsempty`, `\ifdefvoid`, `\ifcsvoid`; `\ifstrequal{a}{b}`, `\ifstrempty`,
  `\ifblank`; `\ifnumcomp{a}{<|=|>}{b}`, `\ifnumequal`, `\ifnumgreater`, `\ifnumless`,
  `\ifnumodd` on integer literals; `\csdef`/`\csgdef`/`\csedef`/`\csxdef` (as `\@namedef`),
  `\csuse`, `\eappto`/`\xappto` (as `\appto`), `\AfterPreamble`/`\AfterEndPreamble` (as
  `\AtBeginDocument`), and `\newrobustcmd`/`\renewrobustcmd`/`\providerobustcmd` (as
  `\newcommand`). `\AtBeginEnvironment{e}{code}` and `\AtEndEnvironment{e}{code}` run
  *code* at the start (end) of every later `e` environment, inside it. Hooks and patches
  that act on token lists (`\BeforeBeginEnvironment`, `\patchcmd`, `\pretocmd`,
  `\apptocmd`, `\preto`, `\robustify`, list macros) are accepted and have no effect. A test the expander cannot decide stays in the tree (the document
  stage renders its last argument, §3.3).
- A control word that starts with `if` and has no signature is decided as a boolean if
  a `\newif` declared it by the time it is expanded (package code often uses a boolean
  before its declaration in the source order of definitions). A test the expander cannot
  decide (an unknown `\if..`, `\ifcsname` on material that is not plain text) stays in
  the tree and is reported as `W0107` when it is expanded; conditionals inside macro bodies
  that are never used are not reported.

**§4.5 Lengths and counters** are typed values, not registers. `\newlength`,
`\setlength`, `\addtolength`, `\settowidth` (measured by layout and fed back through §7),
and `\the\x` are supported. The dimension units are pt, bp, mm, cm, in, pc, dd, cc, sp, em,
ex, plus glue `plus/minus` and fil orders. Expressions like `0.5\textwidth` and
`\dimexpr`/`\numexpr`/`calc` infix syntax are supported.

The expander turns `\newlength`, `\setlength`, `\addtolength`, `\settowidth`/`height`/`depth`,
`\newcounter`, `\setcounter`, `\addtocounter`, `\stepcounter` and `\refstepcounter` into
assignment nodes holding the target, the (expanded) value, and the value parsed as a
literal glue (`1.5pt plus 1fil`, `0.5\textwidth`, factors in 1/65536) or integer when it is
one. Evaluation, including expressions, happens in the document stage (P3); an
assignment whose value folio cannot evaluate gives `W0301` and leaves the length as it
was (D-040). TeX's register
syntax is recognised by the expander for LaTeX's dimen and skip parameters (`\parindent`,
`\textheight`, `\topsep`, ... and registers from `\newlength`/`\newskip`/`\newdimen`):
`\reg [=] <glue>` is `\setlength`, `\advance\reg [by] <glue>` is `\addtolength`, where
`<glue>` is read from the following text as TeX does (`9.0 true in`, `4pt plus 1pt minus
2pt`, `0.5\textwidth`, `\leftmarginii`), unless the register follows a number or a sign
(`0.5\outdent+0.46\linewidth`: a term of an expression, not an assignment).
`\hoffset` and `\voffset` (TeX's page-origin offsets, 0pt by default) move the text block
and its margins: the left edge is 1in + `\hoffset` + `\oddsidemargin`, the top 1in +
`\voffset` + `\topmargin` (jheppub's `\hoffset -1in`). `\topskip` reads as the class
size when nothing set it.
`\vskip <glue>`/`\hskip <glue>` are `\vspace`/
`\hspace`, except that `\vskip` is preceded by `\par` (in horizontal mode it ends the
paragraph, TeX §1094) and is a plain skip: LaTeX's `\vspace` adds `\vskip\z@skip` after
its skip so that a following `\addvspace` adds to it, `\vskip` does not, so
`\addvspace` (the larger of the two) replaces it. In a paragraph `\vspace` is
`\vadjust{\vskip #1\vskip\z@skip}`: the skip goes after the line it is on and still adds
to the `\addvspace` of a heading or list that follows (`Text.\vspace{-5pt}` then
`\paragraph{..}`). After a space it is `\@bsphack`..`\@esphack`: the space stays before
the `\vadjust`, `\nobreak\hskip\z@skip` follows and the space after it is ignored, so a
line break at that space puts the skip after the *next* line. Likewise `\\[len]` in a justified paragraph is `\vadjust{\vskip len}`
after the line it ends (`\\*`: `\vadjust{\penalty10000}`); `\vadjust` material goes to
the vertical list after its line and leaves `\prevdepth` as the line set it. `\hrule [height h] [width w]` is a
rule of the line width (0.4pt high by default) in its own paragraph. The integer
paragraph parameters `\tolerance`, `\pretolerance`, `\looseness`, `\hyphenpenalty`,
`\exhyphenpenalty`, `\clubpenalty`, `\widowpenalty`, `\brokenpenalty`, `\linepenalty` and
`\interlinepenalty` assigned with `\name[=]n` are read by the line breaker (§6.2); in the
preamble (and so in executed packages) such assignments, like `\sloppy`, are the
document's defaults. `\endlinechar`, `\newlinechar` and `\escapechar` assignments are
read and have no effect (character classes are fixed, §2.2). The other integer
parameters of TeX, e-TeX and pdfTeX (`\savingvdiscards`, `\savinghyphcodes`,
`\predisplaydirection`, `\lastlinefit`, `\tracingonline`.., `\pdfadjustspacing`..) are
registers too: `\name[=]n` is an assignment that prints nothing and that folio reads
nowhere (D-120). A register value may be a kernel constant (`\tolerance\@M`,
`\savingvdiscards=\@ne`, `\parindent\z@`); an integer ends at its last digit, so the
text after it is text again (`\tolerance\@M Hello`). A register not followed by a value
is left as it is.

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
A `\begingroup..\endgroup` pair in one list (the document body, an environment's body,
one macro's expansion) is such a group, as `{..}` is: the sizes, fonts and lengths set
in it (`\begingroup\footnotesize\setlength{\parskip}{..}..\endgroup`) end with it; an
`\endgroup` elsewhere (in a macro argument, after `\let\next=\endgroup`) closes only
the counter formats and the `\let\clearpage\relax` of the group (§5.4, §5.7).
`\fontseries{b}` (any series but `m` and the light/condensed ones is bold) and
`\fontshape{it}` (`sl`, `sc`, `n`/`up`) take effect where they stand (they are followed by
`\selectfont`); `\fontsize{s}{b}\selectfont` (a bare number is in points) and LaTeX 2.09's
`\@setsize\name{b}\Npt\@Npt` select the exact size `s` (`N`) with `\baselineskip` `b`
until the end of the group; `\DeclareCaptionFont{name}{code}` makes such code a value of
caption's `font` keys. The name strings (`\abstractname`, `\refname`, `\figurename`, ...)
print their class's (or the document's `\renewcommand`ed) text where they are used.
The text font commands (`\textbf{..}`, `\textit`, `\textrm`, `\emph`, ...) run LaTeX's
`\maybe@ic` twice (an empty or blank argument has neither): `\check@icl` in the new font,
unless the argument starts with `.` or `,` (`\nocorrlist`), and `\check@icr` after the
group, in the outer font, dropped before a following `.` or `,`. Each adds, when the
font it runs in is upright (`\fontdimen1` ≤ 0), the italic correction of the last
character of the list, put before a trailing space or tie and penalty (`\sw@slant`,
`\fix@penalty`): `g \textbf{x}` has `g`'s correction (0.139pt in cmr10) before the
space, `\textbf{if}` ends with `f`'s (1.09pt in cmbx10), `\textit{x} y` gets `x`'s,
and `\textit{x}` inside italic text gets none.
`\familydefault` (`\renewcommand\familydefault{\sfdefault}`, or `\ttdefault`, or a
family name equal to either) is the family of the document's start and of
`\normalfont`.
Normative details (P3, `crates/folio-doc/src/{nfss,encoding}.rs`):
- A shape (encoding, family, series, shape, size) is resolved by reading the font
  definition file `<enc><family>.fd` through kpathsea and interpreting its
  `\DeclareFontShape` size functions natively: plain names, `gen*`, `genb*`, `sub*`/`ssub*`,
  size ranges `<a-b>`, and shape macros the file defines with `\providecommand`
  (`\EC@family`, `\EC@ttfamily`, ...). Control sequences in a size function take the
  value a package module gives them, else the file's own plain `\def\name{text}` default
  (t1zi4.fd's `\def\zifour@opt{0}`: `t1-zi4r-0`). A single size not listed takes the
  nearest listed size. `\DeclareFontFamily` code `\hyphenchar\font\m@ne` disables hyphenation (typewriter).
- Families: OT1 `cmr`/`cmss`/`cmtt`; T1 `cmr`/`cmss`/`cmtt` (EC/cm-super `ecrm1000`, ...),
  or `lmr`/`lmss`/`lmtt` with `lmodern`; TS1 (textcomp) for symbols outside the text
  encoding. `\bfseries` is `bx`; a missing `bx` shape tries `b`.
- The family of `\rmfamily`/`\sffamily`/`\ttfamily` is `\rmdefault`/`\sfdefault`/
  `\ttdefault` as defined in the preamble (`\renewcommand{\rmdefault}{ptm}`), else the
  defaults above. The PSNFSS packages set them: `times` (ptm/phv/pcr), `mathptmx` (ptm;
  its math fonts are §6.5's `mathptmx` setup), `helvet` (phv; option `scaled=f` sets the `s*[f]` scale
  of `t1phv.fd`), `courier` (pcr), `palatino` (ppl/phv/pcr), `newcent`, `bookman`,
  `charter`. So do the text-font packages `libertine` (`LinuxLibertineT-TLF`,
  `LinuxBiolinumT-TLF`, `LinuxLibertineMonoT-TLF`), `newpxtext` (`zpltlf`, with T1),
  `newtxtext` (`ntxtlf`, `qhv` at `\qhv@scale` = `helvratio` 0.94, `ntxtt`) and
  the TeX Gyre packages `tgpagella`, `tgtermes`, `tgheros`, `tgschola`, `tgbonum` (`qpl`,
  `qtm`, `qhv`, `qcs`, `qbk`, with T1); `txfonts` (txr/txss/txtt), `pxfonts`
  (pxr/pxss/pxtt) and `kpfonts` (jkp/jkpss/jkptt) also set the text families; the math
  font packages (`newtxmath`, `newpxmath`, `mathptmx`, `mathpazo`, `txfonts`, `pxfonts`,
  `libertinust1math`, `kpfonts`, and acmart's/aamas's font block) select a math font
  setup (§6.5). Size functions are read with spaces removed (`ssub * ptm/b/n`), control
  sequences in them (`\Hv@@scale`) expand to the scale `s*[f]` or to nothing, and a scale
  multiplies the requested size (`s*[0.9]`).
- Like LaTeX, math is unaffected by the text packages: `operators` (and so `\mathrm` and
  operator names) keep `cmr` unless a math package changes them (§6.5), because `\DeclareSymbolFont{operators}` is
  fixed to `OT1/cmr` by the kernel (`\rmdefault` is not consulted).
- Symbol fonts in the U encoding: pifont's `\ding{n}` is character `n` of `U/pzd/m/n`
  (Zapf Dingbats, `pzdr`) at the current size; `\mathbbm{X}` (bbm) is `U/bbm/m/n`
  (`bbm10`, a METAFONT font embedded as Type 3 from its PK file, §6.4).
- A missing shape is never fatal: NFSS substitution tries, in order, the upright shape,
  the medium series, the roman family with the same series and shape, and roman medium
  upright, with warning `W0310`; as a last resort `cmr10`. If the T1 fonts themselves
  (`ecrm1000`, or `ec-lmr10` with `lmodern`) are not found, the document is set in OT1
  with a warning.
- Text is Unicode until layout. Each character is encoded for the current font: ASCII as
  its code (so TeX's TFM ligatures make the double quotes, `--` and `---`, and TeX's OT1
  quirks such as `<` → `¡` are reproduced), Latin letters precomposed in T1 or built with
  TeX's `\accent` (§1123–§1125) otherwise, symbols from TS1 or the math symbol fonts
  (`\textbullet` in OT1 is cmsy 15). The LICR commands whose OT1 glyph differs from the
  ASCII one (`\textless`, `\{`, `\_`, ...) are distinguished from the raw characters.
  A character without a glyph is warning `W0307`.
- `\char<number>` (decimal, `'`octal, `"`hex, or `` ` `` and a character or a
  one-character command, then one optional space) and `\symbol{n}` set slot `n` of the
  current font, whatever its encoding (`\texttt{\char`\\}` is cmtt's backslash).
- `\linespread{f}` in the preamble is `\renewcommand\baselinestretch{f}`: every
  `\baselineskip` of the size table is scaled by `f`. The stretch is one value for the
  whole document: a `\renewcommand\baselinestretch` inside a group (a title block's
  `{\renewcommand\baselinestretch{.9}\textsc{Abstract:}}`) ends with the group instead of
  leaking into the rest of the document (D-100). setspace's `\setstretch{f}` in the
  preamble or in package code is the same (`\onehalfspacing`/`\doublespacing` are not
  read; footnotes and floats are not set back to single spacing).
- G3 hott/cleanthesis round, also generic (each with a spec test in
  `packages/titlesec.rs` or `packages/aliascnt.rs`): aliascnt's `\newaliascnt{a}{c}`
  makes `a` a name of counter `c` (value, resets, `\the`), so `\newtheorem{lem}[lem]`
  after it shares the theorem counter; `\csname X\endcsname`/`\csname endX\endcsname`
  with a literal environment name `X` (known, or amsmath's, also before amsmath is
  loaded) are `\begin{X}`/`\end{X}` (§4.4); a `titlepage` is a group; package code's
  `\begingroup..\endgroup` ends the `\let`s and definitions made inside it (§5.8);
  xkeyval's `\define@boolkey[prefix]{fam}{key}` is the switch `\ifprefix@fam@key`; a
  `\tag{..}` holding formulas or commands prints their characters (`\mathsf{loop}` gives
  `loop`), not their source; tocloft's `\listoflistings` is listings' list of listings;
  with titlesec loaded the `ex` of the heading skips is Computer Modern's at the normal
  size (titlesec turns them into lengths in the preamble's font).
- A size or font declaration used as an environment (`\begin{small}`..`\end{small}`,
  `\begin{bfseries}`) applies the declaration to its body, which is a group, as LaTeX's
  `\begin` runs `\small` (G3 drift round).

**§5.4 Counters.** These are native, with LaTeX's reset hierarchy (`\newcounter{x}[parent]`,
`\counterwithin`, `\numberwithin` with or without amsmath's optional format; `\counterwithin*`
and `\@addtoreset{x}{parent}` reset `x` with `parent` and leave `\thex` as it is) and `\thex`
formatting macros. Users MAY redefine them.
Counters are evaluated by the document builder in source order; their values never
depend on layout, so every number is final before layout (only page numbers are left to
§7). `\stepcounter` resets all descendants. A `\renewcommand\thex{..}` body is read as a
template of literal text, `\arabic{c}`-style formats and `\thec` references; like any
definition it is local to the enclosing `{..}` or `\begingroup..\endgroup` (values set
by `\setcounter`/`\stepcounter` are global). The classes
add LaTeX's counters (`report`/`book`: sections, figures, tables and equations within
chapters; `footnote` reset per chapter but printed arabic). Theorems from `\newtheorem`
(shared and `within` counters), enumerate items (enumitem `label=` templates with
`\arabic*` etc., `start=`; `after=code` runs at the end of the last item, in its paragraph,
as enumitem's `\enit@after` before `\endlist`; `\setlist[name,level]{keys}` and the older
`\setitemize[level]{keys}`, `\setenumerate`, `\setdescription` set a list's defaults; with the `enumerate` package, or enumitem's `shortlabels`, an
optional argument that is no key is a short label: its first `1`, `a`, `A`, `i` or `I`
is the number, `[(i)]` is `label=(\roman*)`), equations (per row in `align`/`gather`, `\tag`, `\notag`,
`subequations` as `10a`, `10b`), footnotes (`mpfootnote` as `a`, `b` in minipages) and
subfigure captions (`1a`, printed `(a)` by `\subref`) are numbered this way. In running
text `\arabic{c}`, `\alph{c}`, `\Alph{c}`, `\roman{c}`, `\Roman{c}` and
`\fnsymbol{c}` print the counter's value at that point (`page` excepted: §7).

Box registers: `\setbox\r=\vbox{..}` (also `\hbox`, `\vtop`; `\r` a register name or
number) stores the box's material under `\r`, built where the `\setbox` stands (so the
counters it reads have their values then), and sets nothing there; `\box\r`,
`\unvbox\r`, `\unhbox\r` set the stored material and empty the register, `\copy\r`,
`\unvcopy\r`, `\unhcopy\r` and `\usebox{\r}` set it and keep it. A box whose material
starts with `\unvbox\r` (or `\box`, `\copy`) of its own register appends to it: the
idiom that collects the solutions of exercises and prints them at the end
(`\setbox\ans=\vbox{\unvbox\ans\medskip\par #1\par}`, then `\unvbox\ans`). The
boxes' dimensions (`\wd\r`) are not modelled (D-241). `\penalty<n>` (digits, or the kernel's
`\@M`, `\@m`, `\z@`, `\@lowpenalty`..) is a penalty: in a paragraph a line-break
penalty, and the number's text is not printed (a `.bbl`'s `51\penalty0 (3)`). `\linebreak[n]`
is `\penalty-\@getpen{n}` (0, −51, −151, −301, −10000; no `[n]`: −10000).

`\tableofcontents`, `\listoffigures` and `\listoftables` list the entries as LaTeX reads
its `.toc` at that point: those not deeper than the `tocdepth` counter at the call, under
the title macro's value then (`\contentsname`, ...), so a short contents with
`tocdepth` 0 and a full one later list different entries; the heading-time `tocdepth`
still decides whether an entry is recorded. amsart/amsbook set their contents with
`\@tocline{level}{skip}{indent}{hang}{font}{label title}{page}`: `\addpenalty\@secpenalty
\addvspace{skip}` (chapters 8pt plus 1pt, parts 12pt plus 2pt bold), `\leftskip` indent
(sections and below 1pc) + hang, the label (`Chapter 1.\quad`, `1.2.\quad`) hung by the
hang, no hyphenation and no leaders, `\rightskip\@pnumwidth plus 4em`, the page number
in a box of `\@pnumwidth` (1.6em) and `\nobreak` after the line; the hang of parts,
chapters and sections is `\r@tocindentN`, the widest label of that level in the
document in the normal font (pdflatex takes it from the previous run's `.aux`; folio
knows every heading), subsections 5pc, subsubsections 7pc. The list ends with
`\@starttoc`'s `\newpage`. `\marginpar[left]{right}` (and marginnote's
`\marginnote{..}`) is a `\parbox[t]` of `\marginparwidth` whose first baseline is that
of the line it is in (of the last line, in vertical mode), `\marginparsep` right of the
text; left of it with `\reversemarginpar` or on an even page of a two-sided document,
with `left` as its text (the page of the previous pass decides when there is a `left`
text; without one the side changes no geometry and is set after pagination from the
note's own page, ADR-0018). It is set as a box of no
size after the line, so it takes no room (in two-column output it is left out, D-030). The classes' `\marginparwidth` is size1x.clo's:
`.5` (two-sided `.6`) of `\paperwidth − \textwidth`, less `\marginparsep` and `.8in`
(`.4in`), at most 2in, in whole points; `\marginparsep` is 11pt (10pt class), 10pt (11pt,
12pt, two-column), 7pt (book). The `picture` environment (`packages/picture/`) is an
`\hbox` of `w`×`h` `\unitlength` and depth 0 whose `\put`/`\multiput` objects sit at
their reference points (less the origin `(x0,y0)`): text, `\line`/`\vector` of any slope
(extent horizontal, vertical for slope `(0,b)`), `\circle`/`\circle*`, `\oval(w,h)`,
`\makebox`/`\framebox`/`\dashbox(w,h)[pos]{..}` and `\qbezier`, drawn as filled paths of
the `\thinlines`/`\thicklines`/`\linethickness` width.

Two paragraph-level tree nodes serve class code that measures (memoir's glossary,
§5.7): `HangIndent(l)` hangs the paragraph that ends next by `l` after its first line
(`\hangindent`), and `IfNarrower{probe, max, narrow, wide}` typesets `probe` in a scratch
box and continues with `narrow` when its natural width is less than `max`, else with
`wide` (the `\sbox..\ifdim\wd..<..` idiom).

**§5.5 Labels and refs.** `\label` binds to the most recent *refstepped* counter in scope
(LaTeX semantics, made explicit: D-004). `\ref`, `\pageref`, `\eqref`, `\autoref`,
`\cref`/`\Cref`, `\nameref`.
A label records the formatted value, the counter name (for the `\autoref`/`\cref` names
`Section`, `Eq.`, `Fig.`, `Table`, plurals, cleveref's `capitalise` and ranges) and the
current title (for `\nameref`). Refs keep the key and are resolved at layout, so forward
references work in one pass. An undefined key prints `??` with warning `W0304`.
`\pageref` is resolved by §7. With hyperref a reference links to its label's target (the
label itself when the layout does not place the target; the choice is made with §7's final
page values, after layout, and is not a page value the fixpoint reads); with
several keys (`\cref{a,b}`, `\ref{a,b}`) each key has its own link, as cleveref's: the
name with the first number of each group, then every further number (separators are not
linked).

**§5.6 Math.** The math AST has atoms with TeX's classes (ord, op, bin, rel, open, close,
punct, inner). It covers fractions, radicals, scripts, `\left..\right`, `\middle`,
accents, operators with limits, matrices, `cases`, and the amsmath display environments
(`equation`, `align`, `gather`, `multline`, `split`, `aligned`, the `*` variants),
`\tag`, `\notag`, `\intertext`. `$$..$$` is accepted as `\[..\]` and gives a warning.
Normative details (implemented by `folio-math`):
- A formula is translated into TeX's noads as LaTeX's definitions would build them: the
  kernel's `fontmath.ltx` and, when loaded, `amsmath.sty`, `amsopn.sty`, `amstext.sty`,
  `amsbsy.sty`, `amsfonts.sty`/`amssymb.sty` and mathtools' colon relations. In
  particular a braced group is an ord atom whose nucleus is the group, simplified to the
  inner character when it holds a single scriptless ord (TeX §1186); `\frac` is
  `{\begingroup#1\endgroup\over#2}`; `\genfrac`, `\binom`, `\dfrac`, `\tfrac` and `\cfrac`
  follow amsmath's pdfTeX definitions; operator names are `\mathop{\kern0pt\operator@font
  ..}` with amsopn's limits conventions (`\int` has `\nolimits`, `\sum` and `\lim`
  `\displaylimits`); `\big`..`\Bigg` are amsmath's `\bBigg@` (1, 1.5, 2, 2.5 ×
  `\big@size`); `\dots` looks at the next item as amsmath's `\mdots@@` does; `\text` is
  typeset by the document layer at the size of the style (amstext's `\mathchoice`);
  `\phantom`, `\smash`, `\sqrt[n]` (one ord group, amsmath's `\root` opens a
  `\bgroup`: a line break before it keeps its kerns), nested accents, `\pmb`, `\boldsymbol`,
  `\overrightarrow`, `\xrightarrow`, `\overbrace`, `\cong`, `\notin` and `\vdots` build the
  boxes of their LaTeX definitions in the style in effect (`\mathpalette`). The old font
  switches `\rm`, `\bf`, `\it`, `\sf`, `\tt`, `\cal`, `\mit` set the family of class-7
  characters (`\fam`) for the rest of their group (`{\rm d}x` is `\mathrm{d}x`); `\bm` (bm)
  is `\boldsymbol`; `\ensuremath{x}` is `x`; the text-mode boxes `\fbox`, `\framebox`,
  `\raisebox`, `\parbox`, `\rule`, `\resizebox`, `\scalebox`, `\rotatebox`, `\colorbox`,
  `\fcolorbox` are ord atoms holding the box the document layer typesets, as `\mbox`;
  revtex's `\agt`/`\alt` are amssymb's `\gtrsim`/`\lesssim`; amsfonts' `\checkmark`,
  `\maltese`, `\yen` and `\circledR` (`\mathhexbox`, or a math font package's own
  definition) are ord symbols in a formula and, in text, a one-symbol formula;
  `\qedhere` is accepted and the QED mark stays at the end of the proof (D-041).
- Mathcodes and delcodes are the `\DeclareMathSymbol`/`\DeclareMathDelimiter`/
  `\DeclareMathAccent`/`\DeclareMathRadical` values of those files (generated tables);
  class-7 characters take the family of `\mathrm`, `\mathbf`, ... when one is active.
- Arrays (`matrix` and its delimited variants, `cases`, `array`, `smallmatrix`,
  `\substack`, `aligned`, `alignedat`, `gathered`, `split`) are `\halign`s in a
  `\vcenter`: column widths are the widest entries, LaTeX's `\@arstrut` (scaled by
  `\arraystretch`; 1.2 for `cases`) or amsmath's `\strut@` sets minimum row sizes,
  interline glue follows each environment's `\baselineskip`/`\lineskip` settings
  (`\openup\jot` for the amsmath ones). In `array`, a `|` in the preamble is array.sty's
  `\vline` (a rule of `\arrayrulewidth` and the row's height and depth, `\doublerulesep`
  between adjacent ones) and `\hline` at the start of a row is `\noalign{\hrule height
  \arrayrulewidth}` across the array (`\doublerulesep` between adjacent ones; no
  interline glue after it); a final row holding only `\hline`s is not a row.
- Displays follow TeX's `after_math` (§1199–§1206): centering, the equation number on
  the same line or (if the formula is too wide, after squeezing its shrink) on its own
  line, `\abovedisplayskip`/`\belowdisplayskip` or the short skips by
  `\predisplaysize` (only a display with a left equation number always takes the long
  skips, TeX's `l`; a class's `leqno` option alone does not: amsart's unnumbered `\[..\]`
  after a short line takes the short skips), `\predisplaypenalty`/`\postdisplaypenalty`, and baseline-skip
  glue relative to the line before. A display that starts in vertical mode starts a
  paragraph first, as TeX's `$$` does: its `\parskip`, interline glue and a line holding
  the indentation box come before the display (its `\predisplaysize` is the indent plus
  2em); only an empty paragraph (`\noindent$$`) is dropped (§1145). After a display TeX is
in the (empty) paragraph it resumes: text continues it without `\parskip` or
indentation, a `\par` ends it without a line, a list or trivlist that follows starts in
horizontal mode (no `\partopsep`), and a display right after a display drops it. The
`\belowdisplayskip` (or its short form) is a `\lastskip`: a heading's or list's
`\addvspace` takes the larger of the two. LaTeX's own `\[`
  and `displaymath` (without amsmath, which makes `\[` `equation*`) first do
  `\nointerlineskip\makebox[.6\linewidth]{}`, so that line has no interline glue and
  the long skips are used. `\vspace` inside math is dropped (D-037). `equation` holding a
  `split` is amsmath's
  `\gather@split`. `align`, `flalign`, `alignat`, `gather` and `multline` follow
  amsmath's `\measure@`/`\calc@shift@align`/`\place@tag`, `\gather@` and `\multline@`:
  column pairs `rl`, `\eqnshift@` and `\alignsep@` from the free width, tags `\llap`ped
  at the right margin or moved to their own line when they do not fit, rows with
  `\openup\jot` interline glue and `\interdisplaylinepenalty` (10000). The document layer
  supplies the equation numbers as boxes and `\intertext` paragraphs.
  The kernel's `eqnarray` is its `\halign to\displaywidth`: three fields (`\hfil$\displaystyle#$`,
  `\hskip2\arraycolsep\hfil${#}$\hfil` in text style, `\hskip2\arraycolsep$\displaystyle#$\hfil`)
  between `\@centering` tabskips, the number in a zero-width box at the right margin, a
  number per row (`\nonumber`), plain interline glue and `\jot` between rows.
  In these top-level displays `\\[len]` is `\cr\noalign{\vskip len}` (`\math@cr@@`,
  the kernel's `\@yeqncr`): glue below the row that leaves the next row's interline glue
  computed from the row's depth. A `\\` that ends the body starts one more, empty row
  (`\math@cr`/`\@@eqncr` end with `\cr`, not `\crcr`): it is set with its strut and,
  in a numbered environment, takes an equation number (`multline` puts its number there).
  Alignments inside a formula (`aligned`, `gathered`, `split`, `cases`, matrices) end with
  `\crcr`, so a final `\\` there adds nothing.

**§5.7 Classes.** `article`, `report`, `book`, `amsart`, `beamer` (§5.10), and `memoir`
(best effort) are *native class modules*. They provide the size tables, the sectioning
hierarchy, the page geometry defaults and the title and abstract layout. Class options:
`10pt/11pt/12pt`, `a4paper/letterpaper`, `twocolumn`, `twoside`, `draft`, `titlepage`.
Normative details (P3, `crates/folio-doc/src/class.rs`, `typeset/blocks.rs`):
- The standard `\@maketitle` sets each author (the parts of `\author` between `\and`s)
  as a `tabular[t]{c}`: one centred row per `\\`, each at least a strut tall (rows
  `\baselineskip` apart, `\\[len]` deepening its row), `\tabcolsep` either side, side by
  side with `\hskip 1em plus .17fil` (`\and`) between them; the `center` ends with
  `\@topsepadd` (`\topsep` + `\partopsep`). A style's `\maketitle` expanded from its own
  definition keeps its layout; in it `\and`, and `\And`/`\AND` of the NeurIPS and ICLR
  styles whose definitions are not run, end the tabular there and open the next
  (`\hfil\linebreak[0 or 4]\hfil`), which starts with the first tabular's opening
  declarations and struts (`\bf\rule{\z@}{24\p@}`).
- `\let\clearpage\relax` (or `\cleardoublepage`) up to the end of its group
  (`\begingroup`, braces): chapter heads, lists of contents and `\clearpage`s in it start
  no new page (classicthesis sets its lists and abstracts this way).
- `exam` (`packages/exam.rs`) is `article` with exam.cls's geometry (`\textwidth`
  `\paperwidth − 2in`, `\textheight` `\paperheight − 2.2in`, `\oddsidemargin` 0,
  `\topmargin −30pt`, `\headheight`/`\headsep` 15pt, `\footskip` 29pt), an empty page
  style and its lists lowered to `enumerate`: `questions` (`1.`, numbered across
  environments; `\question`, `\titledquestion{t}`, `\bonusquestion`), `parts` (`(a)`),
  `subparts` (`i.`), `subsubparts` (`α.`), `choices`/`oneparchoices` (`A.`),
  `checkboxes`/`oneparcheckboxes` (`◯`); left margins are exam.cls's
  `\settowidth{\leftmargin}{..}` (in em of the 10pt fonts) and the nested lists have
  `\topsep 0pt`. `[n]` points print `(n points)` after the label. Solutions print (framed,
  after "Solution:") only with `\printanswers` or the `answers` option, `\CorrectChoice`
  is then bold; `TheSolution` always prints its frame. Without answers a solution's
  optional `[h]` leaves `\vspace*{h}` (`solutionorbox`: an empty box). `\fillin[ans]` is
  a 1in box; `\makeemptybox{h}` and `solutionbox{h}` (always printed, the solution inside
  with answers) are a frame of `\linewidth` around `h` of space hung from the line it
  starts (`\parbox[t]`); headers, footers, grade tables and point totals are accepted
  without output.
- The size tables, `\textwidth`, `\textheight` (whole baselines plus `\topskip`), the
  margins (`\@settopoint`), list parameters (`\@listi`..), `\parindent`, `\footnotesep` and
  `\skip\footins` are those of `size10/11/12.clo` (two-column `\parindent` 1em is the em of
  the class's normal-size font: 10.00002pt, 10.95003pt, 11.74988pt; one-column 15pt, 17pt and
  1.5em = 17.62482pt). `amsart` (and `amsproc`) is laid
  out as `article` with the AMS data below (book-class families).
  With `twocolumn` the text width is at most twice the one-column maximum, the class
  sets `\sloppy` and `\flushbottom`, `\parindent` is 1em, `\maketitle` is
  `\twocolumn[\@maketitle]` (no `\@topnum` reset) and `abstract` is `\section*{Abstract}`
  plus the text.
- **Conference and journal classes** (`crates/folio-doc/src/classes.rs`,
  `typeset/titles.rs`; D-032) are native class modules, registered in the package manifest
  (kind `Class`, `module: true`, the class signature file and the packages the class
  loads as `requires`) and never executed: IEEEtran (`conference`, and `journal`, the
  default without `conference`/`technote`/`peerreview`: a 696pt text block with its own head
  and foot; 10pt Times, `ptm`/`phv`/`pcr`; `compsoc,conference` on letter paper: the
  Computer Society's bp font sizes (10bp on 11.2bp), its 7in text block with 0.25in columns
  and 1in margins, bold headings `1.`/`1.1.` in arabic one `\baselineskip` before and after
  (`\large`, `\sublargesize` set as `\large`, run-in `\normalsize` subsubsections),
  `Figure` captions, arabic tables), the IEEE variants `ieeeconf` (laid out as
  IEEEtran `conference` with ieeeconf.cls's page geometry) and `ieeecolor` (IEEEtran
  `journal` with ieeecolor.cls's head geometry), acmart (`sigconf`, `nonacm`: Linux Libertine/Biolinum through their `.fd`
  files, inconsolata `zi4`, T1, with microtype, natbib `numbers,sort&compress,square`,
  hyperref `hidelinks`, caption `labelfont=bf,textfont=bf`; the formats `acmsmall`
  (6.75in by 10in paper), `acmlarge`, `acmtog` (sigconf's sizes and columns on a
  510.295pt by 615pt block, `\parindent` 9pt), `manuscript` (sigconf's fonts on a 1.25
  line spread) and `sigplan` (10pt, two columns) have their own geometry, size table and
  display skips; the journal formats (`manuscript`, `acmsmall`, `acmlarge`, `acmtog`) have
  their own headings (skips in the `\normalsize` `\baselineskip`: `.75` before and
  `.25` after `\section`/`\subsection`, `.5` before the run-in levels; `\sffamily
  \bfseries` sections uppercased and subsections, `\sffamily\large` in acmlarge and
  acmtog), captions (`labelfont={sf,small}`, `textfont={sf,small}`, a period after the
  label, *Fig.*) and title block (below); every format's pages are filled as with
  `\flushbottom` (`\@textbottom` is `\vskip\z@\@plus 1pt`), amsart's `\@floatboxreset`
  centres float bodies, and the class is two-sided), llncs, elsarticle
  (`preprint`, 10pt/12pt) and revtex4-2 (`aps,prl,twocolumn`, laid out as a two-column
  article with revtex's parameters; `reprint` is two-column too, `preprint` one; the
  options `amsmath`, `amssymb`, `amsfonts` load those packages, manifest
  `option_requires`). Each module is data read off the class and checked
  against pdflatex's values: the size table, `\textwidth`, `\textheight`, margins, head
  and foot, `\columnsep`, `\parindent`, `\parskip`, `\topskip`, `\maxdepth`,
  `\footnotesep`, `\skip\footins` and the `\footnoterule` width, list, display and float
  parameters (fractions, counts, separators), the `\@startsection` styles (size, bold,
  italic, sans, small capitals, centred, uppercase, the number's suffix and space, an
  indented first paragraph after a positive beforeskip, unnumbered; a `\color{name}` in a
  redefined style colours the heading; a negative afterskip in em is the run-in
  space), `\the<counter>`
  formats (IEEEtran's roman sections and tables), the font families and encoding and the
  page style. At `\documentclass` the builder feeds the data into the channels a
  class-author `.cls` uses (§5.8: preamble lengths, size overrides, heading styles,
  counter formats, value macros) and loads the class's packages; a `10pt`/`11pt`/`12pt`
  option is kept. The rest is a class style the typesetter reads:
  - *title block*: IEEEtran (`\Huge` title, the author row in 11/13.4pt with
    `\IEEEauthorblockN`/`A` lines side by side; in `conference` (and ieeeconf, transmag)
    as `@IEEEauthorhalign`: `\mbox{}\hfill` block `\hfill` block .. `\hfill\mbox{}` in
    one paragraph that breaks at the `\hfill`s, each block a centred column of its natural
    width whose rows are spaced by struts alone, 70% above and 30% below the baseline of
    2.6ex in the name font (`\IEEEauthorblockN` rows), 2.75ex (`\IEEEauthorblockA` rows)
    or 2.7ex (plain author text); a block whose last row ended with `\crcr` gets one more,
    empty, row when `\and` or a `\thanks` follows; the lines of the paragraph touch (no
    `\lineskip`); then `\addvspace{0.5\baselineskip}` and, in two columns, the title
    space of `\IEEEquantizevspace`: about 1 `\baselineskip` (at least ¾; journals 2½, at
    least 2) chosen so that title + space − `\topskip` is a multiple of
    `\baselineskip` (ieeeconf's older `\@IEEEdynamictitlevspace`: `\textheight` − title −
    space − `\topskip`); the compsoc conferences' title is `\bfseries\Large` after
    2 `\baselineskip`s more, the author row 0.75 `\baselineskip` lower and the
    affiliations italic; ieeeconf's title is `\LARGE` (16/20pt) after
    `\vskip0.25in`; transmag's `\LARGE\bfseries`, with `\IEEEtitleabstractindextext`'s
    abstract (no name, `\small\bfseries`, indented 1em, `\vspace{1.34ex}` after) and
    index terms (`\vspace{1\baselineskip}`, indented) under the authors in a box of
    `\textwidth` (the compsoc journals put it there too; the other formats print it at
    `\IEEEdisplaynontitleabstractindextext`); `\IEEEauthorrefmark{n}` is a superscript
    n in transmag, else the n-th footnote symbol; after `\appendices` a `\section{title}`
    is the unnumbered head *Appendix A* with the title on its own line (*Appendix B* alone
    for an empty title), `\ref` giving the letter), acmart (`\Huge` sans bold title, authors
    in `\LARGE` with their `\affiliation`'s `\institution`/`\department` lines and the
    `\city`, `\state`, `\country` run on one line joined by `, ` in `\large`, the
    street address and postcode not printed, the `\email` on a line of its own; with
    `anonymous` the author is *Anonymous Author(s)* with *Submission Id: n* as a second
    `\LARGE` line; the abstract and `\keywords` follow in the first column under
    `ABSTRACT` and `KEYWORDS` headings in the section font, 9pt apart; in the conference
    formats the authors given before an `\affiliation` share one block (their names,
    then their emails and the affiliation in the order given), and with g blocks a row
    holds g of them up to 3 (2 for g = 4, 3 beyond), each (`\textwidth` − 1pc)/k − 1pc
    wide, 1pc apart, the rows centred and 1pc apart (`\@mkauthors@iii`); a
    `teaserfigure` (a numbered figure with its caption) follows the authors after
    `\bigskip`, then `\medskip`; `sigplan` has `\Large` names and `\normalsize`
    affiliations, `\section` in `\bfseries\Large` not uppercased (so *Abstract*,
    *Keywords*), `\subsection` and the run-in `\subsubsection` `\bfseries`, `\paragraph`
    `\bfseries\itshape`, skips in its 12pt `\baselineskip`, and captions with a bold
    label, upright text and a period). acmart's `\maketitle` ends with
    `\@afterindentfalse\@afterheading`: the next paragraph is not indented and a
    heading right after it adds no space above. acmart's sigconf
    data also has: `\frenchspacing`, no `\sloppy` although two-column (`\tolerance` 200),
    `\clubpenalty`, `\widowpenalty` and `\brokenpenalty` 10000, `\urlstyle{rm}`,
    `\headrulewidth` and `\footrulewidth` 0pt, float pages filled from the top
    (`\@fptop` 0pt, `\@fpsep` 8pt), `\section`/`\subsection` in `\bfseries\Large`
    serif, `\subsubsection` run-in `\sffamily\itshape` and `\paragraph` run-in
    `\itshape` (indented) ending with a period, footnote marks without the 1.8em box
    (`\@makefntext` is `\noindent\@makefnmark`), and the copyright block of aamas as
    manyfoot's second footnote class: after the footnotes, `\skip\footins` and a
    column-wide rule. IEEEtran and llncs also end with `\frenchspacing`. IEEEtran (and
    ieeeconf, ieeecolor) also sets `\hyphenpenalty` 750 (500 with `compsoc`), `\clubpenalty`
    and `\widowpenalty` 1000, and, unless `nofonttune`, widens the interword glue of its
    roman fonts (`\@IEEEtunefonts`, upright and italic): `\fontdimen2`/`3`/`4` are 0.35,
    0.50 − 0.35 and 0.35 − 0.23 of the font size for the medium series and 0.375,
    0.55 − 0.375, 0.375 − 0.23 for bold (compsoc journals 0.28/0.47/0.21 and
    0.305/0.52/0.21); a font dimension is global, so the font keeps the glue wherever it
    is used. llncs (`\Large` bold title, authors joined with `and`,
    `\institute` lines in `\small`), elsarticle (`frontmatter`: `\Large` title, authors,
    `\address` lines in `\footnotesize\itshape`, the abstract between two rules, the
    `pprintTitle` page style with *Preprint submitted to Elsevier* and the date), revtex
    (aps `reprint` with grouped addresses: the `\large\bfseries` title; the authors in
    groups, a group ended by an author's `\affiliation`s or by a `\collaboration`, its
    names joined by `,` and `and` with their note marks, its affiliations (several joined
    by `and`) in `\small\itshape`, the collaboration as *(name)*, all centred with
    `\@flushglue` 0pt plus .3`\hsize` so the interword spaces stretch too; with
    `superscriptaddress` all names in one paragraph, each followed by the superscript
    numbers of its affiliations (numbered in order of first use) and its note marks, then
    each affiliation once after its number; *(Dated: date)* in `\small` when a `\date`
    is given; the abstract in `\small`, `\parindent` 1em, 400pt wide, its
    `description` items run in after a bold label and a colon; `\thanks` (of the title
    when no author is given yet), `\altaffiliation[pre]{..}`, `\email[pre]{..}` and
    `\homepage[pre]{..}` are footnotes of the last author marked `*`, `†`, `‡`.. whose
    texts go to the foot of the first column;
    revtex loads graphicx and, without `\bibliographystyle`, uses `apsrev4-2`, `aipnum4-2`
    with the `aip` option, and `aip,jmp` is one column; `\onecolumngrid`/`\twocolumngrid` switch the column mode
    without a new page (ltxgrid's page grid, §6.3 item 5); `\normalsize` is 10/11.5pt in
    the APS journals other than PRL (`aps10pt4-2.rtx`), 10/12pt in PRL); elsarticle's `graphicalabstract` and `highlights` are pages of
    their own before the title page (`\Large` *Graphical Abstract*/*Highlights*, the
    title, the body; the highlights an `itemize`), its key-value `\affiliation`
    (`organization=`, `city=`, ..) prints the values joined by `, `, and `\journal{J}`
    names the footer's *Preprint submitted to J*; IEEEtran's `\IEEEmembership{..}` is
    italic, `\IEEEPARstart{T}{his}` prints *THIS* (no drop cap, D-063) and its `\thanks`
    are unmarked footnotes of the first page; in
    two columns the block is the `\@topnewpage` box. `\author` may be given once per
    author (acmart, revtex, elsarticle); acmart's metadata commands (`\ccsdesc`,
    `\settopmatter`, `\acmConference`, ..), `\email`, `\orcid` and the like are
    accepted and print nothing in the conference formats. acmart's journal formats
    (`manuscript`, `acmsmall`, `acmlarge`, `acmtog`; `typeset/acmtitle.rs`) set
    `\@mktitle@i`/`\@mkauthors@i`: a box of the title (ragged right in `\LARGE
    \sffamily\bfseries`, acmtog `\Huge\sffamily`), `\bigskip` and `\medskip`
    (`.7` and `.35` of the `\normalsize` `\baselineskip`), then one author line per
    group of authors given before an `\affiliation` with no interline glue above the
    first (`\unvbox` leaves `\prevdepth` ignored): the names in capitals in
    `\@authorfont` (`\large\sffamily` acmsmall, `\LARGE\sffamily` acmtog, else
    `\Large\sffamily`) joined by `and` (`A, B, and C`) with their author-note marks,
    `, ` and the affiliations in `\@affiliationfont` (`\small`, acmtog `\large`, else
    `\normalsize`): the institution and the country, the email, department, street,
    city, state and postcode not printed; the line's `\baselineskip` is the author
    font's, and the box ends with a `\medskip` in that font (`\large`/`\Large` reset
    `\medskipamount` to .35 of their `\baselineskip`, `\LARGE` does not); the box is a
    line of the page (in `acmtog` the `\twocolumn` top box). The first page's notes
    follow: the `\authornote`s (marked `*`, `†`, ..), the authors' addresses
    (*Authors' addresses:* each author with its email and affiliation parts joined by
    `, `, the authors by `; `, or the `\authorsaddresses{..}` text, ended by a period)
    and the copyright block (the permission text of `\setcopyright`'s mode, the
    conference line when an `\acmConference` is given (not `manuscript`), *© year owner*
    and the journal's `ACM ISSN/year/month-ARTn` and DOI, the conference's ISBN and DOI,
    or *Manuscript submitted to ACM*; dropped with `nonacm` or when the document
    redefines `\footnotetextcopyrightpermission` to drop its argument), the last two as
    manyfoot classes after the footnotes, each with `\skip\footins` and a column-wide
    rule (§6.3 item 3). Then the abstract in `\small` (its first paragraph not
    indented), *CCS Concepts:* (`\ccsdesc`: each general concept once as • **General**,
    → and its concepts, weight ≥ 500 bold and ≥ 300 italic, joined by `;`, the last
    ending with `.`) and *Additional Key Words and Phrases:*, each after `\par\medskip`
    in `\small`, the **ACM Reference Format:** block (authors, year, title, then the
    journal's short name from `\acmJournal` with volume, number, article and
    *(Month Year)*, or *In Proceedings of ..* *ACM, New York, NY, USA*, the page count and
    the DOI; `\settopmatter{printacmref=false}` or `nonacm` drop it) and `\bigskip`; no
    float goes above the first page's text (`\@topnum` 0). Running heads, review line
    numbers and the text differences of newer acmart versions are D-062;
  - *abstract*: IEEEtran's run-in `\small\bfseries` *Abstract*— paragraph, llncs's
    `\small` list narrowed by 1cm on each side after **Abstract.**, or kept for the title
    block; `IEEEkeywords` is set as *Index Terms*—;
  - *captions*: IEEEtran (figures `Fig. 1.~~text` in `\footnotesize`; tables `TABLE I`
    and the text in small capitals, centred, above), llncs (`\small`, bold `Fig. 1.`),
    elsarticle (`\footnotesize`), revtex (`\small`, `FIG. 1.`); acmart uses the caption
    package settings. Every caption starts at `\normalsize` (`\@caption`), so a size
    declared in the float body (`\footnotesize` before a `tabular`) does not reach it; the
    class's or caption package's size applies over that;
  - *bibliography* in the class's size (IEEEtran `\footnotesize`), IEEEtran's citations
    `[1], [2]`; the bibliography styles (`IEEEtran`, `ACM-Reference-Format`, `splncs04`,
    `elsarticle-num`, `apsrev4-2`) run in folio-bib (§7.1), and the `.bbl` setup lines that
    are outside folio's language (IEEEtran's `\csname url@samestyle\endcsname`,
    apsrev4-2's `\makeatletter` preamble) are replaced by definitions in it.
- **ICML's style** (`icml2026`) is a package module with class data, applied at its
  `\usepackage` (the same channels; `classes.rs` `PACKAGE_MODULES`): Times, two columns of
  234.88pt, `\parindent` 0, `\parskip` 6pt, its geometry, sizes and heading styles
  (`1. Introduction`), the caption settings (`skip=0.1in`, `\small`, italic label), the
  `fancy` page style with the running title (`\icmltitlerunning`, else the title) in
  `\small\bfseries` over a 1pt rule and the page number in the foot, and hyperref's
  `colorlinks` in `mydarkblue`. `\icmltitle` is the title between 1pt rules (`.25in`,
  `\Large\bfseries` on 18pt, `.22in`, rule, `.3in`); `icmlauthorlist` centres the
  `\icmlauthor{name}{keys}` entries, bold names with superscript affiliation numbers in
  order of first use (or the `\icmlsetsymbol` symbol); `\printAffiliationsAndNotice{t}`
  is an unmarked footnote with `t`, the numbered `\icmlaffiliation`s, *Correspondence
  to:* the `\icmlcorrespondingauthor`s and the notice (`accepted`: the proceedings
  line; `preprint`: *Preprint* and the date; otherwise *Preliminary work* and
  anonymous authors, institution and address, and the submission ruler, §6.3 item 6);
  the abstract is a centred `\large\bfseries` *Abstract* over a `quote`. `stfloats` is
  accepted (a `figure*[b]` goes to the top of a later page), and `todonotes`' `\todo`
  notes are not drawn (`W0301`).
- Headings follow an explicit `\@startsection` model: `\addpenalty{-300}` and
  `\addvspace{beforeskip}` (in ex of `\normalsize`; skipped right after another heading),
  the number box `\thesection\quad` as hanging indentation, `\interlinepenalty` 10000,
  then `\nobreak\vskip afterskip` and LaTeX's `\@afterheading` (no indentation and
  `\clubpenalty` 10000 for the next paragraph). Levels 4 and 5 are run-in (a run-in heading starts at its `\@startsection` indent, not
  the paragraph indent: `\subparagraph` at `\parindent`). `report`/`book`
  chapters clear the page (`\cleardoublepage` with `openright`), use the `plain` page
  style and allow no top floats on their first page. `\frontmatter`/`\mainmatter`/
  `\backmatter`, `\appendix` and `\part` are as in the classes: `\part`'s page is `\null
  \vfil` title `\vfil\newpage` (the `\null` box takes `\topskip` and interline glue,
  `\newpage` skips back the title's depth), followed by an empty page in two-sided
  `openright` documents (book's default; not with `openany`), and in two columns it is
  set in one column (`\onecolumn` .. `\twocolumn`); a `\cleardoublepage` blank page has the current page style
  (the `empty` style in the book families below). `book` uses `bk10/11/12.clo`: `\headsep`
  .25in/.275in/.275in and `\footskip` .35in/.38in/30pt, so its `\topmargin` differs from
  `report`'s.
- **Book-class families** (`crates/folio-doc/src/packages/bookclass/`):
  memoir, KOMA-Script (`scrbook`, `scrreprt`, `scrartcl`) and `amsbook` are native
  modules (manifest kind `Class`, never executed) laid out as the standard class of
  their family (`book`, `report`, `article`) plus their own defaults and data:
  - *memoir*: 10pt, letterpaper, `twoside`, `openright`, `headings`; the default type
    block is `1.14\lxvchars` wide (the `mem1x.clo` constant: 300pt, 324pt, 336pt; at most
    `\paperwidth`−2in), `\headheight` is the `\baselineskip`, the rest as `book`. The
    default chapter style and the `headings`/`plain` page styles are `book`'s; a
    `\cleardoublepage` blank page is empty (`cleared`). `titlingpage`, `\book`,
    `\tableofcontents*`, `\epigraph`, `\plainbreak`/`\fancybreak`, `\legend`,
    `\clearforchapter`, `\appendixpage` and the class's documentation commands (`\cmd{\x}`,
    `\cmdprint`, `\cs{x}` in typewriter type, `\meta{x}` as ⟨x⟩, `\marg`/`\oarg`/`\parg`)
    are typeset. The page-layout commands are
    applied in order (`\settypeblocksize{h}{w}{ratio}`, `\setlrmargins{spine}{edge}{ratio}`
    with the block's width fixed, `\setlrmarginsandblock` with the width following,
    `\setulmargins`, `\setulmarginsandblock`, `\setheadfoot`, `\setheaderspaces`; `*`
    leaves a value to be computed, ratios are edge/spine and lower/upper) when
    `\checkandfixthelayout` comes, which also sets `\textheight` to `\topskip` plus the
    nearest whole number of `\baselineskip`s (`\settrimmedsize` sets the paper,
    `\onelineskip` is the `\normalsize` `\baselineskip`); the even pages' left margin is the edge margin. The style commands
    (`\chapterstyle`, `\makepagestyle` and its `\make..head/foot`, `\setsecheadstyle`..)
    are accepted and have no effect (the defaults stay); their arguments are lenient (a
    font command alone in the group, `{\scshape\MakeUppercase}`, is no missing argument),
    and so is the rest of a named command's argument (`\cmd{\label}`: `@name`, §2.5).
  - *memoir glossary* (`packages/bookclass/glossary.rs`; D-080): after `\makeglossary`,
    `\glossary[file](key){term}{desc}` records an entry and labels its page; entries with
    the same key, term and description share one item with a list of pages. The key is
    `(key)`, else the term's source. `\printglossary` sets `theglossary` in the same run
    (no makeindex): an unnumbered chapter titled `\glossaryname`, in the contents unless
    `\noglossaryintoc`, justified upright text with `\parindent` 0, `\parskip` 0pt plus
    .3pt and the document's `\begintheglossaryhook`; the items sorted by key (non-letters
    first, then letters ignoring case) with `\glossaryspace` (a `\baselineskip` plus 5pt
    minus 3pt) between letter groups. An item is memoir's `\glossitem` (term, description,
    pages, `\par`), or, when the document's `\glossitem` uses `\dotfill` (the memoir
    manual's), the paragraph hung by 2em with the pages right-aligned in a 2em box after a
    fill, the description on the term's line when term, description and pages are
    narrower than 0.8`\linewidth`, else on the next line (`Node::IfNarrower`, §5.4).
    Entries made after `\printglossary` are not in it.
  - *KOMA-Script*: 11pt, A4 (`fontsize=`, `paper=`); `scrbook` is `twoside`,
    `open=right` with the `headings` style, `scrreprt`/`scrartcl` one-sided with `plain`.
    The geometry is typearea's: the paper in `DIV` stripes (default 8, 10, 12 for 10, 11,
    12pt; `DIV=n`, `BCOR=l`), the text `DIV`−3 stripes wide and, from `\topskip`, whole
    `\baselineskip`s until at least `DIV`−3 stripes high (less head/foot with
    `headinclude`/`footinclude`), the inner margin one stripe (one and a half on both
    sides one-sided), the top margin one stripe; `\headheight` 1.25, `\headsep` 1.5,
    `\footskip` 3.5 `\baselineskip`; `\parindent` 1em. Headings are `\sffamily\bfseries`
    (`\Large`, `\large`, `\normalsize`, run-in paragraphs) with the standard skips and
    `\enskip` after the number (`numbers=enddot` adds a dot); a chapter (without
    `chapterprefix`) is one hanging block `1 Title` in `\huge` with `\vspace*` of 3.3
    `\baselineskip` above and 1.725 below. Running heads are not uppercased
    (`1 Title`, `1.1 Title`) and slanted; `headings` and `plain` put the page number in
    the foot, at the outer edge (centred one-sided). `\addchap`/`\addsec`/`\addpart`
    (unnumbered, in the contents; starred: not), `\minisec`, `\dictum` are typeset;
    `\KOMAoptions`, `\setkomafont`/`\addtokomafont`, `\RedeclareSectionCommand`,
    `\deffootnote`, title-page fields (`\subtitle`, `\publishers`, ..) and the other
    layout commands are accepted without effect.
  - *amsbook*: 10pt, letterpaper, `twoside`, `openright`; a centred 30pc by 50.5pc
    block (head included: `\textheight` 584pt), `\headheight` 8pt, `\headsep` 14pt,
    `\footskip` 18pt, `\parindent` 18pt; centred bold sections, run-in bold subsections
    and italic subsubsections ending with a period and `.5em` before the text;
    `\thesection` is `\arabic{section}` (`1.`, its subsections `1.1.`), figures and tables
    are reset by chapters but numbered `\arabic` alone, equations run through the book;
    four floats per page, fractions .97/.97/.03/.9, `\floatsep` 12pt plus 6pt minus 4pt,
    `\textfloatsep` 15pt plus 8pt minus 5pt, `\intextsep` 12pt plus 6pt minus 4pt,
    `\@fptop` 0pt and `\@fpsep` 8pt without fil (amsart the same). A class's own copy that
    redefines `\section`.. with `\@startsection` keeps the period, number format and
    `\linespacing`/`\normalparindent` lengths of the AMS sections (two lengths without
    arguments, so `\normalparindent{..}` is two `\@startsection` arguments); a `\color` in
    its style colours the title, a run-in one inside its own box. Page styles (both
    classes): `plain` and `firstpage` the number centred in a `\scriptsize` foot;
    `headings` the mark centred in a `\scriptsize` head, the number left on even pages
    (`\leftmark`: `1. TITLE` of the chapter, amsart the authors) and right on odd ones
    (`\rightmark`: the section, amsart the short title). In a `multicols` body that
    starts with the chapter head (`\tableofcontents` in `multicols`), its `\topskip`
    of 7.5pc holds for both columns of the first page.
  - *amsart*, *amsproc* (`packages/amsart.rs`; they load amsmath and amsthm): amsbook's
    block with `\footskip` 12pt, one-sided, `\parindent` 12pt, the AMS size table
    (`\@typesizes`: in 11pt `\normalsize` 10.95pt on 13pt, `\large` 12/14; in 10pt
    `\large` 10.95/13; the same for amsbook), equation numbers on the
    left (`leqno` unless `reqno`); centred small-caps sections (`1. Introduction`, the next
    paragraph indented), run-in bold subsections and italic subsubsections ending with a
    period (`\@addpunct.`) and `.5em` before the text. The front matter is amsart.cls's:
    one `\author` per author; `\maketitle` sets the title bold, uppercased (not its
    formulas) and centred on a 14pt `\baselineskip` after a 30pt `\vspace*`, the authors
    in `\footnotesize` capitals joined as `A, B, and C`, the `\dedicatory` in
    `\footnotesize\itshape`, then the abstract (an `abstract` before `\maketitle` is kept
    for it): `\small`, 3pc margins, a run-in small-caps *Abstract.*; the date
    (*Date:* .., only when given), `\subjclass[ed]` (*ed Mathematics Subject
    Classification.*), `\keywords` (*Key words and phrases.*) and the `\thanks` are
    unmarked footnotes of the first page; the page style is `myheadings` with the
    uppercased authors and short title (`\title[short]`) as marks, the first page
    `plain`. The `\address`, `\curraddr` (*Current address*), `\email` (*Email
    address*, typewriter) and `\urladdr` (*URL*) are set at the end of the document in
    `\footnotesize`, each address after a `\bigskip` in small capitals with `\\` read as
    `, `. Empty arguments print nothing (`\@ifnotempty`).
  A class built on these with its own `.cls` (kaobook on `scrbook`) runs its file in
  the class-author subset on top of the module, when it is inside the subset.
  The tufte-latex classes `tufte-book` and `tufte-handout` (`packages/tufte.rs`, D-110)
  are laid out as `book`/`article` with `tufte-common.def`'s data: letter paper (or its
  `a4paper` block), a 26pc text block 1in from the left and top edges on every page
  (`asymmetric`: margin notes are on the right of every page, also in two-sided
  documents), a 12pc margin 2pc away, 44 lines of 14pt; `\normalsize` 10/14, `\small`
  9/12, `\footnotesize` 8/10 (and the rest of its size table); Palatino text
  (`mathpazo`), Helvetica sans; `\parindent` 1pc; unnumbered headings (`secnumdepth`
  -1): `\chapter` `\huge\itshape` with 50pt above and 40pt below, `\section`
  `\Large\itshape`, `\subsection` `\large\itshape`, `\paragraph` run-in italic; the
  book's contents list chapters only. Footnotes are sidenotes: `\footnote` and
  `\sidenote[num][offset]{text}` print the number in the text and the note in the
  margin beside the line, `\footnotesize` ragged right after a `\tiny` superscript
  number (in floats and minipages they stay footnotes); `\marginnote[offset]{text}` is
  an unnumbered note; `\cite` is a sidenote holding the citation as natbib sets it;
  `\newthought{text}` is `\tuftebreak` and the text in small capitals; `\allcaps` and
  `\smallcaps` change the case (no letter spacing); `\publisher`, `\thanklesstitle`,
  `\thanklessauthor`, `\thanklesspublisher`, `\plaintitle`, `\plainauthor` are the
  title data; the book's `\maketitle` is its full title page (author, title and
  publisher in upper case, sans serif, across the text block and the margin), the
  handout's an italic title block; `fullwidth` sets its body across the text block and
  the margin; `marginfigure`/`margintable` are margin notes whose captions are numbered
  as figures/tables.
- `\thanks` in the `\title` or `\author` of the standard classes is a footnote marked
  `\fnsymbol` (`*`, `†`, `‡`, ..) where it stands; the notes in the author line go to
  the foot of the page (`\@maketitle`'s `\footnotemark`/`\footnotetext`). A footnote
  text given in vertical mode (a class's `\@thanks` after the two-column title box) is an
  insertion in the vertical list: it starts no paragraph, so the column below the title
  starts at its top (its first skip is discarded there). `\markboth`
  and `\markright` marks are their arguments as plain text (`\MakeLowercase{\textit{et
  al.}}` gives `et al.`); `myheadings` keeps them (its `\sectionmark` is empty).
- `\maketitle` (a title page for report/book; without `\date` it prints `\today`, the
  build date: `SOURCE_DATE_EPOCH` under `FORCE_SOURCE_DATE=1`, else the current day), `abstract`, `\tableofcontents`,
  `\listoffigures`, `\listoftables` (`\l@section`, `\@dottedtocline` with aligned dot
  leaders), running heads from marks (`\sectionmark`/`\chaptermark` of the `headings`
  style; fancyhdr fields as `\parbox[b]{..}{..\strut}` with `\headrulewidth`/
  `\footrulewidth`), `\pagenumbering`, `\setcounter{page}`, `\pagestyle`/`\thispagestyle`
  are native.
- Every `\parbox`, `minipage`, float body, `p{}` cell and footnote is set with
  `\@arrayparboxrestore`: `\parindent` 0, `\parskip` 0 and `\sloppy` (`\tolerance` 9999,
  `\emergencystretch` 3em), as in LaTeX. Inside a `minipage` (also subcaption's
  `subfigure`/`subtable`) `\textwidth` and `\columnwidth` are the box's width
  (`\@iiiminipage`), so `\includegraphics[width=\textwidth]` fills the minipage. Before
  its first paragraph a `minipage`, and a float body (`\@floatboxreset`'s
  `\@setminipage`: a `center` at the top of a figure adds no `\topsep`), is in LaTeX's
  `\if@minipage` state: `\addvspace` and
  `\addpenalty` add nothing there (a list, `verbatim`, `center` at its top has no
  `\topsep`), and `\end{minipage}` removes a last glue (`\par\unskip`: the closing
  `\topsep` of a list that ends it).
- The primitives `\vbox{..}` and `\vtop{..}` are vertical boxes of the current `\hsize`
  whose paragraphs keep the surrounding `\parindent`, `\parskip` and alignment (no
  `\@parboxrestore`). The baseline of `\vbox` is that of its last box (depth 0 if the
  list ends in glue), that of `\vtop` its first. In vertical mode the box is appended to
  the vertical list with `\baselineskip` glue and starts no paragraph; in horizontal mode
  it is an inline box. Length assignments inside the box (`\hsize\textwidth`) are local
  to it, and only the preamble's `\setlength`s are document defaults.
- `fullpage` sets 1in margins (1.5cm with `cm`) on all four sides with the head and foot
  inside them: `\textwidth` is `\paperwidth`−2 margins, `\textheight` `\paperheight`−2
  margins−`\headheight`−`\headsep`−`\footskip`; `plain` (default) and `empty` set the
  head's room to 0 (`empty` the foot's too) and select that page style, `headings`/
  `myheadings` keep it. The preamble's own length assignments apply after it
  (`\addtolength{\textheight}{0.8in}` after `\usepackage{fullpage}` enlarges its block).
- The `geometry` package computes the layout from `paper`, `margin`, `left`/`right`/
  `top`/`bottom`, `textwidth`/`textheight`, `headheight`, `headsep`, `footskip` and
  `bindingoffset` (mirrored on even pages with `twoside`), `paperwidth`/`paperheight`/
  `papersize`, `hscale`/`vscale`/`scale` (the total body as that fraction of the paper,
  TeX's ⟨decimal⟩⟨dimen⟩ product; `includehead`/`includefoot` take their part out of the
  text height), `hmarginratio`/`vmarginratio`/`marginratio` (`a:b`: how the room the body
  leaves is shared out, after the binding offset); without layout options its default is
  a 0.7 scale, and a direction
  without options takes geometry's defaults for it (`hscale`/`vscale` 0.7, margins
  1:1 horizontally or 2:3 with `twoside`, 2:3 vertically; also when only the text size
  is given). `\setlength{\pdfpagewidth}`/`{\pdfpageheight}` set the paper and the media
  box. `\newgeometry` clears the page and keeps the paper and
  head/foot sizes; `\restoregeometry` returns to the preamble layout. As in pdfTeX's
  default configuration, the PDF media box is A4 unless `geometry`, `hyperref` or a
  package that loads the `pdftex.def` driver (graphics, graphicx, color, xcolor, colortbl,
  tikz, pgfplots, siunitx) sets it from `\paperwidth`/`\paperheight`; IEEEtran sets it
  itself (letter by default).
- **amsart/amsbook vertical spacing** (`\@adjustvertspacing`): `\bigskipamount` is
  `.7\baselineskip plus .7\baselineskip` of the normal size (the AMS size table),
  `\medskipamount` and `\smallskipamount` its half and quarter; the display skips are
  `\medskipamount` (short: 0pt above and the width of `\smallskipamount` below, both
  with `\medskipamount`'s stretch: `\advance` by `-1\abovedisplayskip` subtracts a width), `\jot` a quarter
  `\baselineskip`; `\@listI` has `\topsep` `\smallskipamount` and zero `\parsep`,
  `\itemsep`, `\partopsep`, deeper levels zero skips. amsbook's chapter head
  (`\@makechapterhead`) puts the title, centred in `\fontsize{14.4}{18}\bfseries`, on a
  baseline 7.5pc below the top of the text block (its `\global\topskip 7.5pc`), "CHAPTER n"
  in the normal size 3pc above that baseline, then `34pt − \normalbaselineskip`; the
  starred head has no number line.
- **exam**: each `questions` list restarts the question counter (`\usecounter{question}`);
  `\fillwithgrid{h}` is the space `h` like `\fillwithlines`; `\answerline[ans]` is
  `\par\nobreak\vskip 2ex`, a line with `\hfill`, the current item's label, a tie and a
  1in rule (the answer above it with `\printanswers`).

**§5.8 Packages.** `\usepackage[opts]{name}` loads a **native package module**: Rust code
that registers signatures, environments, counters and layout hooks. A package (or class)
without a native module whose file is found is **executed in the class-author subset**
(below); otherwise it produces a warning and is ignored. The option list keeps a braced
value whole (`[font={small,it}]{caption}`). A file that is a renamed copy
of a native package, recognised by that package's defining code (wrapfig's
`\def\wrapfigure{\wrapfloat{figure}}`: the lebl books' `mywrapfig`), loads the native
package instead of being executed (D-086). The command-level fallback in
§3.3 keeps the rest of the document compiling. The v0 module list is in §9.1.
Details (P3):
- **Identity and behaviour (ADR-0008).** A package's or class's *identity* is its row in
  the manifest (`crates/folio-syntax/src/manifest.rs`): name, kind, signature file
  (`crates/folio-syntax/signatures/<name>.sig`), `requires`, whether it has a module, and
  the loader policy; the parser needs it before the document is built. Its *behaviour* is
  one **module** in `crates/folio-doc/src/packages/` (a file, or a directory with
  `build.rs`/`typeset.rs` for the larger ones): a static `Module` value listing the
  manifest entries it implements, a load hook (`\usepackage` options), the commands and
  environments it handles (name → handler tables), and, rarely, catch-all hooks (beamer's
  overlay specifications on any command) and a hook for environments the document defines
  through the package (`\newtcolorbox`, `\newlist`). Every module is listed once in
  `packages::MODULES`; the builder dispatches through tables built from that list.
  Layout hooks are typed document-tree nodes (`Node::Listing`, `Node::TcBox`) lowered to
  layout primitives by the module's `typeset.rs`; the layout IR stays package-free
  (ADR-0006). A manifest entry with a module that no `Module` lists is a built-in: loading
  it records its options only.
- **Dispatch order.** For a command: the catch-all hooks, then the module handlers of its
  name in `MODULES` order (a handler may decline, passing the command on), then the
  kernel. For an environment: the catch-all hooks, the kernel lists, user theorems, the
  defined-environment hooks, the module handlers of its name, then the kernel. Module
  commands never shadow the kernel's font, accent, symbol and spacing commands (checked by
  a test). Dispatch is **lenient**: a module's commands work whether or not the document
  loaded the package (a class or another package often loads it).
- **Package-author API (ADR-0016, `docs/PACKAGES.md`).** Modules are written against a
  facade (`packages/api.rs`): argument accessors by signature position, package options,
  constructors of existing tree nodes, counters, diagnostics, per-package state keyed by
  type, and whole-document command scans. A module may own its package's signature file
  (`Module::signatures`; the `.sig` is generated from it and checked by a test), and every
  command a module handles must have a signature (kernel, its packages' files, or a
  definition in its `preludes`). Behaviour is the same whether a module uses the facade
  or the builder directly. Modules on it: natbib's citation commands, cleveref's
  references (moved out of the kernel, output unchanged), dirtytalk.
- **dirtytalk.** `\say{text}` is the text in `` ``..'' ``, in `` `..' `` when nested; the
  `left`/`right`/`leftsub`/`rightsub` options replace the quotes.
- **wallpaper.** `\ThisLLCornerWallPaper{s}{file}` (and `UL`, `LR`, `UR`, `Center`; without
  `This` on every page until `\ClearWallPaper`) puts the image, fitted to `s\paperwidth`
  by `s\paperheight` keeping its aspect ratio, behind the material of the page the command
  lands on, at that corner of the paper (above a `\pagecolor`); it takes no room. Tiled
  wallpapers are not drawn (W0301).
- **hologo, mflogo.** `\hologo{name}`/`\Hologo{name}` and `\MF`, `\MP` without executing the
  packages (D-212): the TeX-family logos are `\TeX`/`\LaTeX` with their prefixes as text.
- **blindtext.** Filler text without executing `blindtext.sty`: `\blindtext[n]` is n copies
  of the package's paragraph text in the running paragraph (each followed by a space),
  `\Blindtext[p][n]` p paragraphs of n copies (with the English paragraph starts "This is
  the second paragraph." .. in a cycle of four), `\blindlist{env}[n]`, `\blinditemize`,
  `\blindenumerate`, `\blinddescription` (capitalised: items of the whole text; the
  `..optional` forms: the number in the label) a list of n (5) items; the counters
  `blindtext` (1) and `Blindtext` (5) give the defaults. The text is the English one when
  babel or polyglossia was loaded before the package and the current language is `english`
  or `american`, else the Latin one (D-260). `\blinddocument` and `\blindlistlist` are W0301.
- **accsupp, axessibility, silence** are not executed (they change nothing visible; their
  code exceeded the package expansion limits or redefined the math environments); their
  commands take their arguments and do nothing. **beramono** sets `\ttdefault` to `fvm`
  (`scaled[=f]`: 0.9 or f).
- **biblatex.** The document commands' signatures (`\printbibliography`, `\addbibresource`,
  `\textcite`, `\parencite`, ...); the bibliography is §7.1's (D-211).
- **footnote.** `\makesavenoteenv`, `\savenotes`/`\spewnotes` are accepted and the
  `savenotes` environment is its body (footnotes in tables already reach the page).
- **parskip** (v2). At the `\usepackage`: `\parindent` 0pt and `\parskip`
  .5`\baselineskip` plus 2pt; the first three list levels have `\topsep`, `\itemsep`,
  `\partopsep` 0pt and `\parsep` = `\parskip`; the beforeskip and the display afterskip
  of `\@startsection` headings are reduced by `\parskip`. Values set earlier in the
  preamble (a style file's `\parindent 1em`, `\topsep`) are overridden, later ones win.
- **caption** options of `\usepackage[font=small,skip=3pt]{caption}` are a `\captionsetup`
  at that point (also when the package was loaded before, by a class or style); `font=`
  replaces an earlier `font=`, `font+=` adds to it.
- **titlesec**'s `\titleclass{\cmd}{class}[\upper]` is accepted: the optional argument
  is a command name, read without its arguments (`@name` on an optional argument).
  `\titleformat{\chapter}[display]{format}{label}{sep}{before}[after]` sets the chapter
  head as titlesec's `display` shape: `\vspace*{50pt}` (or `\titlespacing*{\chapter}`'s
  before), in `format` the label (`\chaptertitlename\ \thechapter`, or the number) ended
  by a `\strut` as a paragraph, `\nobreak\vspace{sep}`, the title in `format` and
  `before`, ragged right, ended by a `\strut`, then 40pt (or the `\titlespacing` after);
  a starred chapter has no label and no `sep`. Other chapter shapes are accepted and keep
  the class's head (D-290). For `\section`..`\subparagraph`,
  `\titleformat{\section}[shape]{format}{label}{sep}{before}[after]` replaces the class's
  heading font by `format` (colour and size included: the format starts from
  `\normalfont\normalsize`); every shape but `runin` ends the title with
  a `\strut` of the format's font (`\kern\z@\ttl@strut`; none with the `nostruts` option)
  and runs the `after` code in vertical mode under it, after `\nobreak` (a paragraph it
  starts has no indent and begins with that strut), where
  `\titlerule[h]` (`.4pt`) is a rule across the line with no interline glue around it;
  after a `\titlespacing` without its star the next paragraph is indented;
  it prints the number when `label` is not
  empty, `sep` after it, `before`/`after` around the title; shapes `hang` (default: the
  title hangs after the number), `block` (no hang), `display` (the number on a line of
  its own, `sep` above the title) and `leftmargin` (the number in the margin, `sep` from
  the title); `\titlespacing*{\section}{left}{before}{after}` replaces the skips and
  indents the title by `left`. `runin`, `frame` and the other shapes keep the class's
  shape with the format (D-300).
- **KOMA-Script heading formats**: `\setkomafont`/`\addtokomafont` of `section`,
  `subsection`, `subsubsection`, `paragraph`, `subparagraph` add their declarations
  (font, size, colour) after the class's heading font; a `\sectionformat` (and
  `\subsectionformat`, ..) redefinition whose number is in a zero-width right-aligned
  box (`\makebox[0pt][r]{\thesection\hspace*{10pt}}`, `\llap`) puts the number in
  the margin, that far from the title, with the box's `\color` (D-300).
- **xy-pic** (`xy`): `\xymatrix@setup{rows}` is native (the rest of xy-pic is not; D-301).
  The setup `@C=`, `@R=`, `@=`, `@+`/`@-`, `@M=`, `@!`, `@!R`, `@!C` is read before the
  body (signature flag `@atspec`); entries are formulas in `\textstyle` with the object
  margin (3pt), their reference point on the formula's math axis; `*[l]{..}`/`**[r]{..}`
  entries use xy-pic's `[l]`/`[r]` shapes. Column `j` is `W_{j-1}/2 + C + W_j/2` right
  of column `j-1` (`W` the widest entry of a column, margins included, `C` 2pc) and rows
  likewise with `R` (2pc) and the row's height plus depth. `\ar` takes a target
  `[udlr..]`, labels `^`, `_`, `|` (in `\scriptstyle`, 3pt margin except `|`) at the
  default position (half way between the entries' centres), `-` (the middle of the drawn
  arrow), `<`/`>` (its ends, 3pt further per extra sign) or `(f)`; a label touches its
  point by the side facing the arrow, offset by the direction's components over their
  maximum; styles `@{tail stem head}` (stems `-`, `=`, `.`, `--`; tips `>`, `>>`, `<`,
  `|`, hooks `^{(}`/`_{(}`), shifts `@<d>` and curves `@/^d/` (a quadratic curve whose
  middle is `d`, .5pc by default, to the side). The 2-cells `\rtwocell<n>^f_g{\alpha}`
  and friends draw two curves (unless a blank `\uppercurveobject{{ }}` precedes them in
  the formula) and the 2-cell arrow with its label. The box spans the entries and labels
  (not arrows or curves); its baseline is the first entry's reference point, in a formula
  raised to the math axis. Arrows are `Whatsit::Stroke` paths (0.4pt, Computer Modern
  style tips). `\vcenter{..}` in a formula centres its material on the axis (TeX §1167).
- An unknown package, command or environment never stops page output: an unknown
  environment's body and an unknown command's last mandatory argument are typeset in the
  surrounding mode (D-007). Constructs recognised but not yet native (pgfplots axes,
  `picture`, `\marginpar`) give warning `W0301` and are left out. `figure*`/`table*`
  are `figure`/`table` in one-column mode and double-column floats in two (§6.3 item 5);
  `multicols` inside a box is set in one column (`W0301`).
- placeins' `\FloatBarrier`: when floats wait on the bottom or deferred list it ends the
  column (`\newpage`, so they get the next column's top), and only if some still wait it
  is a `\clearpage`; then `\suppressfloats[t]` (placeins's definition, `spec/floats.md`
  §F.7).
- xspace's `\xspace` is an interword space unless the next item is punctuation
  (`` ,.'/?;:!~-) ``), a space or tie, a group, `\footnote`/`\footnotemark`, a control
  space, or the end of the enclosing argument (a closing brace).
- **Class-author subset (P5c, D-025).** A `.sty` (`.cls` for `\documentclass`) with no native
  module — no `Package` module, no signature file, not on the loader's never-execute list
  (line numbers, `environ`, expl3/pgf/key-value internals, biblatex, ...) — is looked up
  in the document directories (§5.8), then through kpathsea, and spliced into the source at its
  `\usepackage`/`\RequirePackage`/`\documentclass`, after `\input` splicing, as
  `\FolioPackage{name}{options}%` + line end + the file's text (up to a `\endinput` at
  the start of a line) + `\FolioEndPackage{name}`. Its own `\RequirePackage`s are spliced
  the same way; each package at most once; a class's `\LoadClass` becomes
  `\documentclass`; native names stay in the `\usepackage`. A file with unbalanced braces
  or expl3 code is not executed (ignored as above). A file that is found but not executed
  (that, one over the size budget, or any file when the loader retries with fewer files
  after the package code exceeded its limits) still loads the *native* packages it
  requires: the names of its `\RequirePackage`/`\usepackage`s at brace level 0 (so not
  those in option code) that have a module, found through the files it requires that have
  none, are added after its `\usepackage` (after the `\documentclass` for a class) with
  their options, each once (classicthesis's `hyperref`, `url`, `booktabs`); a native
  class's `option_requires` are added the same way. Inside a region `@` is a letter
  (lexically, restored after it, as D-010).
  The subset, executed by the expander like document code, is:
  - identification: `\NeedsTeXFormat`, `\ProvidesPackage`/`Class`/`File` (no effect);
    `\PackageWarning`/`Info`/`Error` (no output);
  - options: `\DeclareOption{o}{code}`, `\DeclareOption*{code}` (with
    `\CurrentOption`), `\ExecuteOptions{list}`, `\ProcessOptions` (declared options in
    declaration order if given to the package or to the class, then `\DeclareOption*`
    for the others; `\ProcessOptions*` in the order given), `\PassOptionsToPackage`
    (added to a later executed package's options and to a native `\usepackage`'s);
  - `\RequirePackage` (native module or recursively the subset), `\@ifpackageloaded`,
    `\@ifundefined`, `\IfFileExists`, `\ifdefined`, `\ifcsname`, `\ifx` (§4.4);
  - `\newif` with `\@xtrue`/`\@xfalse`/`\if@x`; `\newcommand`/`\renewcommand`/
    `\providecommand`/`\def`/`\gdef`/`\let` of internal `@` names (§4.1; inside a package
    `\newcommand` of a name defined by an option's code is not an error, since only one
    option runs); `\@namedef`, `\@nameuse`, `\g@addto@macro` (`\appto`); `\edef`/`\xdef`
    as `\def`/`\gdef` (§4.1);
  - lengths and counters: `\newlength`, `\setlength`, `\addtolength`, `\setcounter`, and
    TeX's register syntax (§4.5); the kernel constants `\z@`, `\p@`, `\@plus`, `\@minus`,
    `\m@ne`..`\thr@@`, `\@M` and the size macros `\@vpt`..`\@xxvpt` stand for their text
    (`7\p@` is `7pt`, `\@xpt` is `10`);
  - size commands redefined with `\@setfontsize\x{size}{skip}`, `\@setsize`, or
    `\fontsize{size}{skip}`: such a definition replaces the entry of the class size table
    (§5.7) and is not a macro; `\rmdefault`, `\sfdefault`, `\ttdefault` redefined set the
    NFSS families (§5.3);
  - sectioning commands defined as `\@startsection{name}{level}{indent}{beforeskip}
    {afterskip}{style}`: such a definition replaces the class's heading parameters (§5.7)
    and is not a macro (the command keeps its signature `s o m`; D-026);
  - `\renewcommand\maketitle`/`\@maketitle` and the title internals: `\title`,
    `\author`, `\date` also define `\@title`, `\@author`, `\@date`; a user
    `\maketitle` is expanded like any macro (user-macro layout), with `\vbox{..}`,
    `\hrule height h`, `\vskip`, `\centering`, `tabular` (a `\\` that an argument brings
    into a cell ends the row) and `\@float{type}[pos]..\end@float` (a float of that type;
    unknown types such as `noticebox` are figures without a caption);
  - `\def\@listii{..}`..`\@listvi` (and `\@listi`): their `\topsep`, `\parsep`, `\itemsep`
    and `\partopsep` assignments (`\itemsep \parsep` copies) are the parameters of lists at
    that depth, over the enclosing depth's values;
  - `\renewenvironment{figure|table}` around `\@float` keeps the native float; the begin
    code before `\@float` (`\setlength{\abovecaptionskip}..`) runs at the start of every
    such float's body;
  - `\AtBeginDocument{code}`/`\AtEndDocument{code}` (and `\AtEndPreamble`): the code is
    expanded at the start (end) of the `document` environment; inside the document it runs
    at once. A package's `\AtBeginDocument` code typesets nothing: the text that
    constructs outside the subset leave behind is dropped (LaTeX would report "Missing
    `\begin{document}`" for such text in the preamble);
  - `\@ifpackagewith{name}{options}{T}{F}` and `\@ifclasswith`: T if the package (class)
    was loaded with every one of the options;
  - the messages `\PackageWarning`, `\PackageInfo`, `\PackageError`, their `\Class..`
    and `\Generic..` forms (and `NoLine` variants) go to the log: their text is never
    typeset (a style's `\AtBeginDocument` check of the class options); nor are the
    arguments of cleveref's `\crefname`, `\Crefname`, `\crefformat`.. settings, nor of
    `\protected@write` (folio writes no `.aux` file).
  Constructs outside the subset inside a package region (catcode changes, delimited
  `\def`, `\loop`, undecidable `\if..`, ...) are skipped with warning `W0113` naming the
  construct and its line in the package file (the first three per package, then a count)
  and never make the document need the fallback (§9.3). Other parse diagnostics inside a
  region (unknown commands, mode errors) are counted in one `W0113` summary. Package code
  has tighter limits than the document, so that a package the subset cannot run fails
  fast: while a region is expanded, and while a macro or environment whose definition was
  written inside a region is expanded anywhere (its body's source position is inside a
  region), the recursion limit is 200 and the output budget is 200 000 nodes for the
  regions, and 4 nodes per byte of executed package source (at least 50 000, at most
  200 000) for the package-defined macros in the document. Every walk over package code
  is bounded (printing a definition's source stops at 400 levels), so no package makes
  folio abort. If expanding
  the spliced packages exceeds the recursion or node limits (§4.2), the document is
  re-read without the kpathsea packages, then without any, with a `W0113` note: a package
  the subset cannot run never makes a document worse than ignoring it. A reading that
  will be retried stops at its first such error (nothing of it is kept), and a retry whose
  text equals the stopped reading's up to where that one stopped (the end of the
  top-level node after the first one it did not take) is not read: it would stop at the
  same error (a class whose own code loops fails before any kpathsea package is reached).
  A region is *contained* when it is parsed (§10): the parser stops at its
  `\FolioEndPackage`, so a construct the package leaves open (an unclosed `{`, a
  conditional without `\fi`, an environment without `\end`) ends there, and terminators
  of constructs open outside it (`}`, `\end`, `\fi`) close nothing. A package with such an
  unclosed construct cannot be read: it is dropped as a whole (its definitions are undone
  and its code is not executed, as if its file were missing) with one `W0113` naming the
  construct and its line in the package file. A region executed inside the document (a
  package loaded from an `\AtBeginDocument` hook, as inconsolata loads upquote) typesets
  nothing itself: the text that constructs outside the subset leave behind is discarded.
  The lexical switches of a region (`@` a letter, `\ExplSyntaxOn`) end with it.
  A package's `\AtBeginDocument` code typesets nothing either: the text and groups that
  constructs outside the subset leave behind there (rotating's
  `\setkeys{Grot}{units=360}`) are discarded. keyval's `\setkeys{fam}{keys}` is accepted
  with no effect anywhere (its keys are not text).
  Diagnostics inside a region name the package file and its line, through the segment
  table of the splice (§10).
- **Redefinitions of native commands (ADR-0017).** folio implements many kernel and
  class commands natively; a class, a package or the preamble that redefines one of the
  names below is handled by one rule (`folio-doc/src/build/redefs.rs`), never by a
  per-style patch. The redefinition is
  (a) *expanded* when the document calls the command: the expander runs the new
  definition and its result is lowered to tree nodes (`\maketitle`, the `abstract`,
  `quote`, `itemize`.. environments, `\renewenvironment{thebibliography}`,
  `\tableofcontents`, size commands with any body, sectioning commands with a body that
  does not call LaTeX's sectioning internals); `\@starttoc{toc}` (`lof`, `lot`) is
  native: the list without its own heading, which the redefined `\tableofcontents` sets;
  (b) *read*: the parameters it sets go into the native implementation, one reader per
  command family: `\@startsection` headings, `\@setfontsize` sizes and `\@listi`..
  skips (above); `\def\thebibliography`'s size and skips (§7.1); `\the<counter>`
  templates, including the kernel's `\@fnsymbol\c@footnote` (`\@arabic`, `\@roman`..)
  forms; `\footnoterule`'s `\hrule width w` (an empty body or `\let..\relax`: no rule);
  `\@makefnmark` (superscript or on the line, text around `\@thefnmark`, no width under
  `\hbox to\z@{..\hss}`/`\rlap`); `\@makefntext` (its `\parindent`, the mark box
  `\hb@xt@w{\hss..}`/`\hbox to w`/`\makebox[w][l|r]`, flush right after `\hss`, or the
  mark at its natural width, and whether the note's mark is `\@makefnmark`'s);
  `\@seccntformat` (`\csname the#1\endcsname` followed by literal text and `\quad`,
  `\qquad`, `\enspace`, a space, or `\hskip`/`\hspace`/`\kern` in em: the number's
  suffix and space at every level); `\l@<name>` defined as
  `\@dottedtocline{level}{indent}{numwidth}` (that entry is a dotted line with those
  values, also at the top level) and `\@pnumwidth`/`\@tocrmarg` (at `\normalsize`);
  `\@biblabel` as text around `#1` (`#1.`; not under natbib); `\labelitemi`..`iv` (the
  label text) and `\labelenumi`..`iv` of the form text + `\theenumi`.. (the counter's
  value; the kernel's labels keep folio's own); or
  (c) *not followed*: no reader applies (a body that tests or defines, a shape the
  reader does not know, or a family without a reader: `\@makecaption`, `\fnum@figure`,
  `\ps@..` page styles and `\@oddhead`.., `\@startsection`, `\@sect`, `\@ssect`,
  `\@dottedtocline` itself, `\@begintheorem`.., `\@makechapterhead`, `\@xfloat`,
  `\@caption`, `\descriptionlabel`, `\@footnotetext`, `\@dotsep` other
  than 4.5, `\@maketitle` when `\maketitle` is not redefined too, and a sectioning
  command whose body calls `\@sect`, `\@ssect`, `\secdef` or `\@startsection` after
  other material). folio's definition stays, and one warning `W0313` "redefinition of
  `\x` by <file> is not followed" is given per command and file (the package or class
  whose spliced source holds the definition, or the document), at the last
  redefinition of that command only (a later one may restore it). Every definition and
  `\let` of such a name counts, also one identical to the kernel's, except `\maketitle`'s
  cleanup `\let\@maketitle\relax`. A redefinition inside a group (a class's
  `\maketitle` sets `\@makefnmark` for its `\thanks` in a `\begingroup`) ends with the
  group (§4.3); since the parameters read are the document's, such a local one does not
  change the output.
- **Local copies of native classes.** A document directory that holds its own copy of a
  class or package folio implements natively (`amsbook.cls` with red headings) is not
  executed; it is compared with the distributed file of that name (the folio data tree or
  the installed TeX tree, never the document's directory), top-level definition by
  definition (`\def`, `\newcommand`.., `\newenvironment`.., `\let`, `\@namedef`; text
  compared without comments and with runs of white space as one space;
  `packages/localcopy.rs`). The definitions that differ are spliced after the
  `\documentclass`/`\usepackage` as a package region named after the file: a tracked
  name of the rule above (a `\section` over `\@startsection` with `\color` in its style is
  read; `\@makechapterhead` warns) and a parameterless `\def\..name` text macro outside a
  top-level conditional are applied; every other differing definition (a document command
  the native class implements, a definition inside a conditional) is not followed and gets
  one `W0313` naming the file. Scratch macros (`\@temp..`) are not compared. A copy with
  more than 16 differing definitions is another version of the file (an older acmart.cls),
  not a modification: none is applied and one `W0313` names the file. Without a
  distributed file to compare with, the copy is ignored.
- **List skips.** In the standard classes (article, report, book and the ext- ones) and
  the classes with a native module, a first-level list takes `\topsep`, `\itemsep` and `\parsep` from the
  class's `\@listI` (a class module's list skips, or a `\def\@listI`), not from the
  preamble's assignments: the class's `\normalsize` ends with `\let\@listi\@listI`, so a
  style's `\itemsep 2pt` with `\def\@listi{\leftmargin\leftmargini}` (tmlr, ICML, ACL)
  does not reach its lists. A style that redefines `\normalsize` without that (neurips,
  iclr) keeps them, with its `\def\@listi`. `\partopsep` always comes from the preamble.
  Trivlists (theorems, `center`) use the current values. natbib's `\bibsep` is the
  `\@listI` one (it is computed when natbib is loaded, before a style's assignments).
  Other classes (beamer, the book families) keep the preamble's skips.
- **Lists and theorems** (`typeset/blocks.rs`). Declarations between `\begin{list}` and
  the first `\item` (`\begin{trivlist}\footnotesize\raggedright\setlength..`) hold for
  the whole list: its labels take the font and colour ones, its items all of them; other
  material there is dropped (LaTeX's "missing `\item`"). In a two-column standard class
  `\leftmargini` is 2em (`\leftmarginv`, `\leftmarginvi` .5em); `\@listiii` (and the
  levels below it) has `\partopsep` 1pt minus 1pt. `\labelsep` is the class's or the
  document's (else .5em): acmart's is 4pt in the document (its `\AtBeginDocument`), with
  `\leftmargini` 24.5pt (`\parindent` + 2`\labelsep` + 6.5pt) and the deeper levels
  8.5pt, and amsart's enumerate labels `(1)`, `(a)`, `(i)`, `(A)` (sigplan: `1.`). `quotation` sets `\parsep` to 0pt
  plus 1pt (`quote`, `verse` keep the level's). A trivlist (list, theorem, `center`) or a
  heading after a run-in heading that has no text yet (`\if@noskipsec \leavevmode`)
  puts the run-in heading on a line of its own; a heading after it still adds its
  before-skip (a run-in heading sets `\@nobreakfalse`). IEEEtran's `center`/`flushleft`/`flushright` outside
  lists take its own `\topsep` (0.5`\baselineskip` as the class sets it, without `\linespread`;
  `\partopsep` 0). IEEEtran's `itemize`,
  `enumerate` and `description` are its "IED lists" at every level: `\topsep` 2pt plus 1pt
  minus 1pt (compsoc 6pt plus 3pt minus 3pt), `\partopsep`, `\parsep`, `\itemsep` 0,
  `\labelsep` 0.6em (compsoc 1.2em), `\labelwidth` the width of the level's bullet, of
  `9)`, of `Hello` (description), `\leftmargin` `\parindent` × the level's label-indent
  factor (1, .75, then 0) + `\labelwidth` + `\labelsep`; labels are `\normalfont` in a
  box of `\labelwidth`, right-aligned (description: left-aligned, `\itemindent` 0), a
  wider label sticking out of it. revtex's `description` labels end with a colon
  (`\bfseries #1\unskip:`). IEEEtran's `journal` headings skip 3.0ex plus 1.5ex
  minus 1.5ex (`\section`) and 3.5ex plus 1.5ex minus 1.5ex (`\subsection`) before
  them (`conference`: 1.5ex plus 1.5ex minus .5ex); `\paragraph` is run in at
  2`\parindent` after 0ex plus .1ex minus .1ex, numbered `a)` (`secnumdepth` 4). Its
  `\@beginparpenalty`, `\@endparpenalty` and `\@itempenalty` are 0 (the kernel's −51
  elsewhere) and `\displaywidowpenalty` is 1000. The first `\item` of a list (and of a trivlist:
  a theorem, `center`, `quote`, verbatim) right after a
  heading (`\if@nobreak`) is LaTeX's `\@nbitem`: `\addvspace{\@outerparskip -
  \parsep}` instead of the list's top skip, so the heading's after-skip (or, after a
  `\label` there, nothing: `\lastskip` is 0) meets the item's `\parskip`. Theorems are
  trivlists with the `\topsep`/`\partopsep` in effect at their depth (a class's or
  package's list parameters): the kernel's `\newtheorem` (`\trivlist \item[\hskip
  \labelsep{\bfseries #1\ #2}]\itshape`) starts in the current mode and skips `\topsep`
  (+ `\partopsep` when it starts in vertical mode, after a blank line) above and below;
  its head is bold *Theorem 1* without a period (elsarticle and llncs: with one), the
  note in parentheses bold too, then `\labelsep` (.5em); IEEEtran's is `\topsep` 0pt,
  an indented italic *Theorem 1:* and an upright body (compsoc: bold italic *Theorem
  1.*, `\topsep` 0.2 of the normal `\baselineskip` plus 0.26 minus 0.05, the same after
  it). With amsthm both skips are `\topsep` alone (`\thm@preskip`, `\thm@postskip`;
  the `remark` style: `0.5\topsep` and a .5em head separation), and `proof` is a
  trivlist with `\topsep` = 6pt plus 6pt whose italic *Proof.* starts at the margin, followed by
  `\labelsep` (.5em; amsbook indents it); text after an amsthm theorem or proof without a
  blank line starts an indented paragraph (`\@endpefalse`). folio's anchors (a `\refstepcounter` it
  records in the vertical list or at the end of a paragraph) are not material: they do
  not stop an `\addvspace` or `\addpenalty` from reaching the last skip, and the space
  before an anchor that ends a paragraph is removed with the paragraph's last space.
  `\addpenalty{p}` after a skip `L` (`\lastskip` ≠ 0 by its natural width) is the
  kernel's `\vskip-(L+d)\penalty p\vskip d\vskip L` with `d` = `\prevdepth` (at most
  `\maxdepth`): the page builder sees the break without the skip and the last line's
  depth, and a second one right after it (two lists ending together) sees `d`; with
  `\lastskip` 0 it is a plain penalty. `\addvspace{s}` after a skip of natural width 0
  adds `s` (the kernel compares natural widths only). `\endtrivlist` of a `\list`
  (lists, `quote`, `quotation`, `verse`) that ends with a positive skip replaces it with
  that skip + `\parsep` − the outer `\parskip` before `\@endparenv`'s
  `\addvspace{\@topsepadd}`, so a nested list's end can leave `0pt minus 1pt` and the
  outer list's stretch and shrink differ from its `\topsep`'s. amsthm's `\qed` is
  `\unskip\penalty9999\hbox{}\nobreak\hfill\quad` *□*: the last word goes to the next
  line with the symbol when that is better than a break before the symbol. A blank line right after `\begin{thm}` (or `\begin{proof}`) is a `\par` in
  vertical mode before the head's paragraph has started (`\@inlabel`): the body still runs
  in after the head.
  The kernel's `\begin{list}{label}{declarations}` is a list whose items without
  `[..]` get `label`; its declarations set `\leftmargin`, `\rightmargin` (the text is
  narrowed on both sides), `\itemsep`, `\topsep` and `\labelsep` (`\setlength{\x}{v}`,
  `\setlength\x{v}` or `\x=v`); other declarations are ignored. Styles define their
  abstracts and bibliographies this way (`acl.sty`: a list 0.6cm in on both sides).
- **Contents.** `\renewcommand{\addcontentsline}[3]{}` (an empty body), or `\let` to a
  `\@gobble..` macro or `\relax`, stops headings and captions from writing contents
  entries until `\addcontentsline` is defined or `\let` to another macro again; the
  headings of `\tableofcontents`, `\listoffigures` and `\listoftables` are the final
  `\contentsname`, `\listfigurename` and `\listtablename`.
- **fancyhdr.** Loading fancyhdr runs its `\f@nch@initialise`: `\fancyhead[l]{\slshape
  \rightmark}`, `\fancyhead[r]{\slshape\leftmark}` (`[el,or]` and `[er,ol]` with
  `twoside`) and `\fancyfoot[c]{\rmfamily\thepage}`, which `\fancyhead`, `\fancyfoot`
  and `\fancyhf` then replace; a class module whose page style is `fancy` (ICML's)
  starts from its style's own `\fancyhf{}\fancyfoot[C]{\thepage}`. The old interface:
  `\lhead[even]{odd}` (and `\chead`, ..., `\rfoot`) sets the even and odd pages' fields,
  `\pagestyle{fancyplain}` is `fancy`, `\fancyplain{plain}{normal}` is its `normal` text
  (folio's `plain` pages keep LaTeX's plain style), `\nouppercase{x}` is `x`.
- **Requirements.** Loading a package first loads the manifest's `requires` that are not
  loaded yet, with their modules' load hooks, as `\RequirePackage` does: tcolorbox's
  colours exist without an explicit xcolor, bookmark loads hyperref. adjustbox, tikz and
  tcolorbox load graphicx (through trimclip and pgf), todonotes loads xcolor and tikz: a
  document that only loads adjustbox has `\includegraphics` with its keys.
- **glossaries, acronym** (`packages/glossaries.rs`; no makeglossaries). glossaries:
  `\newglossaryentry{l}{name,description,text,first,plural,firstplural,symbol,sort,type}`,
  `\newacronym[keys]{l}{short}{long}` (in the `acronym` glossary with the `acronym`
  option), `\loadglsentries{f}` (an `\input`). `\gls`/`\glspl` and their `\Gls`, `\GLS`
  forms print the first-use form the first time (`first`, else `text`, else `name`;
  an abbreviation's is `long (short)`) and then the text form (`short`), plurals with an
  `s` unless given; `\glstext`, `\glsfirst`, `\glsname`, `\glsdesc`, `\glssymbol`,
  `\acrshort`, `\acrlong`, `\acrfull` (and plurals) do not change the first-use flag;
  `\glsentry..` print without indexing; `\glsreset`/`\glsunset` (and `..all`) set it.
  `\printglossary[type,title]`, `\printacronyms` and `\printglossaries` set an
  unnumbered chapter (section in classes without chapters; a contents entry with `toc`)
  titled `\glossaryname` ("Glossary") or `\acronymname` ("Acronyms"), then a
  description list of the entries referenced anywhere in the document (all with
  `\glsaddall`), sorted by `sort` (default: the name's source, as makeindex) or in order
  of use (`sort=use`) or definition (`sort=def`): the name, the description, a full stop
  (not with `nopostdot`) and the pages of the uses (not with `nonumberlist`), each once.
  acronym: `\acro{l}[short]{long}` defines an entry and, in the `acronym` environment,
  adds its line to the environment's description list (with `printonlyused`, only if
  the document uses it); `\ac` (first use `long (short)`, then `short`), `\acf`, `\acs`,
  `\acl`, `\acp`, `\acfp`, `\acsp`, `\aclp`, `\Ac..`, `\acresetall`, `\acused`.
- **nextpage, bookmark, marginnote.** `\cleartooddpage`/`\movetooddpage` are
  `\cleardoublepage` in one- and two-sided documents; `\cleartoevenpage`/`\movetoevenpage`
  are its mirror (a blank page when the next page would be odd); their optional argument
  (material for the blank page) is dropped. A `\pagecolor`/`\nopagecolor` given before
  the clearing colours the blank page too (it runs before the blank page is shipped),
  also when another clearing comes between (`\newpage\nopagecolor\cleartooddpage`).
  `\bookmark[..]{..}` and `\bookmarksetup` are accepted (the outline comes from the
  headings). `\marginnote` is in §5.4.
- **listings** (`packages/listings/`). Keys are resolved in document
  order: the `\lstset` keys, then the listing's own; `style=s` inserts the keys of
  `\lstdefinestyle{s}` where it occurs, and `language=[d]L` clears the keywords, comments
  and strings and inserts `\lstdefinelanguage{L}`'s keys (case-insensitive), else
  folio's copy of `lstlang1.sty`'s keyword, comment and string definitions for Python,
  C, C++, Java, bash, TeX, Haskell and SQL. Supported keys: `keywords`, `morekeywords`
  (all classes, `[n]` ignored), `deletekeywords`, `ndkeywords`, `directives` (C's
  `#include` ..), `sensitive`, `comment`/`morecomment` (`[l]`, `[s]`, `[n]`),
  `string`/`morestring` (`[b]` backslash escapes, `[d]` doubled delimiters, `[s]`),
  `basicstyle`, `keywordstyle`, `commentstyle`, `stringstyle`, `identifierstyle`,
  `numberstyle` (font switches, size commands and `\color[model]{spec}`),
  `backgroundcolor`, `rulecolor`, `frame` (`none`, `single`, `lines`, `tb`, `leftline`,
  `topline`, `bottomline`, `trbl` letters), `framerule` (.4pt), `framesep` (3pt),
  `xleftmargin`, `xrightmargin`, `framexleftmargin`..`framexbottommargin`, `aboveskip`,
  `belowskip` (`\medskipamount`), `numbers=left|right|none`, `numbersep` (10pt),
  `firstnumber`, `stepnumber`, `columns=[c]fixed|flexible|fullflexible`, `basewidth`
  (0.6em), `breaklines`, `breakindent` (20pt), `showstringspaces` (true: `␣` in
  strings), `tabsize` (8), `gobble`, `firstline`/`lastline`/`linerange`,
  `escapeinside`, `escapechar`, `mathescape` (their text is LaTeX), `caption`, `label`;
  others are ignored. A line is split into pieces: a block comment or string open from
  the line before continues; then escapes, the longest comment or string delimiter, an
  identifier (letters, digits, `_`, `@`, `$`; a keyword if listed, compared
  case-insensitively unless `sensitive`), any other character. Characters are set one by
  one in the piece's style over `basicstyle`, without ligatures, a space being the font's
  interword space; with fixed columns (not in `\lstinline`) an output unit of n characters (letters
  then letters and digits, or other characters and digits) is `\hbox to
  n·w{\hss c1\hss..cn\hss}` and a space one column, w = `basewidth` in
  `basicstyle`'s font. `lstlisting` is `\penalty-50 \vskip aboveskip \penalty0`, the
  caption (`\abovecaptionskip` 0, the class caption, `\nobreak\smallskip\nobreak`), the
  lines and `\penalty-50 \vskip belowskip`, after which the paragraph is not indented.
  Each line is an `\hbox to\linewidth` with the strut of `basicstyle`'s
  `\baselineskip` (0.7, 0.3), the code from `xleftmargin`; with `breaklines` a line too
  wide for `\linewidth − xleftmargin − xrightmargin` is cut at the last fitting space or
  identifier boundary (any character if none fits), continuation lines indented by
  `breakindent` plus the line's leading spaces. Line numbers are `numberstyle` boxes
  `numbersep` left of the code (or right of the code area). Without a frame or
  background lines are stacked with `\baselineskip` glue; with one they touch
  (`\lineskip` 0 between them, breakpoints), each line drawing at its start, as filled
  rectangles over its height and depth, the background from `xleftmargin −
  framexleftmargin` to the code area's right end plus `framexrightmargin` (widened by
  `framesep` on a side that has a rule) and the side rules outside it; the top and
  bottom frame lines are boxes of `framesep + framerule` height (depth) with the
  background, the side rules and the horizontal rule, the top one 1pt below the
  previous baseline. `\lstinline[keys]|code|` sets the pieces in the paragraph.
  `\lstinputlisting[keys]{file}` is spliced, like `\input`, as an `lstlisting` with the
  file's lines.
- **P5e package modules** (`crates/folio-doc/src/{keyval.rs,packages/boxes/}`):
  - *Key–value options* are parsed with one parser (`keyval.rs`): items split at commas
    at brace depth 0, `key=value` at the first `=` at depth 0, spaces trimmed, one pair
    of braces around a whole value stripped, empty items skipped; command and group
    arguments stay whole inside their value. Unknown keys of a package give `W0301`
    once per key.
  - *tcolorbox*: `\newtcolorbox[init]{name}[n][default]{options}` defines an
    environment with `\newcommand`'s signature whose `#n` are substituted into the
    options (an omitted optional first argument is `default`); `\tcbset` options apply
    first. pgfkeys styles: `name/.style={..}` (re)defines a style, `name/.append
    style={..}` extends it, other handlers are skipped, and a style used as a key is
    replaced by its keys with `#1` its value. Keys: `colback`, `colframe`, `coltitle`,
    `colbacktitle` (sets `title filled`), `title filled`, `coltext`/`colupper`, `title`,
    `fonttitle`, `fontupper`, `before upper`, `boxrule` (all four rules and
    `titlerule`), `leftrule`/`rightrule`/`toprule`/`bottomrule`, `titlerule`, `arc`,
    `outer arc`/`auto outer arc`, `sharpish corners`, `size=normal|title|small|fbox|
    tight|minimal`, `boxsep`, `left`/`right`/`top`/`bottom` (and `*upper`, `*title`),
    `width`, `before skip`/`after skip`/`beforeafter skip` (and `balanced`),
    `nobeforeafter`, `sharp corners=..` and `rounded corners=..` (all, north, south,
    east, west, northwest, .., downhill, uphill), `halign`, `breakable` (below),
    `frame hidden` and `interior hidden` (not drawn; a frame around a hidden interior is
    the ring between them, even-odd filled), `oversize` (the box is `\linewidth` plus its
    rules, `boxsep` and `left`/`right` wide, moved left by the left ones, with the box's
    final values); other skins and drawing keys are accepted. `\tcbsubtitle[opts]{text}`
    is tcolorbox.sty's nested box: `sharp corners`, before and after skip
    `0.5\baselineskip`, `colframe` of the box, `colback` its `colbacktitle` (if `title
    filled`, else `colframe`), `colupper` its `coltitle`, `fontupper` its `fonttitle`, its
    `boxsep`, `left`, `right`, `toptitle`, `bottomtitle` and `titlerule` as `boxrule`, no
    side rules, `oversize`, then the box's `subtitle style` and `opts`. A box with plain
    `before skip`/`after skip` is `\nointerlineskip`ped on both sides (`\addvspace{skip
    − \parskip}`). Defaults are `reset@core` with `size=normal`
    (rules .5mm, boxsep 1mm, left/right 4mm, top/bottom 2mm, arc 1mm, auto outer arc,
    `beforeafter skip balanced=.5\baselineskip plus 2pt`, `colbacktitle=black!50!white`
    without `title filled`). A `breakable` box in the main vertical list is split where
    the page ends, as tcolorbox's `\vsplit`: its upper part's lines are broken
    (`vert_break`) at the room left on the page less the part's rules, separations,
    paddings and (first part) title; every part is a complete box of the standard skin
    (rounded corners, title only on the first) followed by a page break; a first part
    needs two lines of the upper part (`lines before break=2`) or the box starts on the
    next page. Elsewhere (a minipage, multicols) it is not broken. The standard skin (`\tcb@drawcolorbox`) is a box of height
    H = toprule + [boxsep + toptitle + title + bottomtitle + boxsep + titlerule] + boxsep
    + top + upper + bottom + boxsep + bottomrule and depth 0, the title and upper parts
    minipages (total height) of `width − rules − 2 boxsep − left − right`, set top-aligned
    at their places; it draws, as filled paths (§6.1 `Whatsit::Fill`): the outer
    boundary in `colframe` with the outer arc (arc + the thinnest rule unless given) at
    its rounded corners, then the interior below the title (or all of it) in `colback`
    with the arc at its rounded south (all) corners, then, if `title filled`, the title
    area in `colbacktitle` with the arc at its rounded north corners; a rounded corner is
    pgf's `\pgfsetcornersarced`: cut back by the radius on both sides and joined by a
    Bézier curve whose control points lie 0.5522847 of the way to the corner. The box is
    a `\noindent` paragraph (`\parskip` before it): balanced skips `\addvspace` the
    skip − `\parskip` (+ .3`\baselineskip` − `\prevdepth` when the depth is between 0
    and .3`\baselineskip`) before, with `\nointerlineskip` except right after a heading
    (pdflatex then sets the interline glue), and set `\prevdepth` to .3`\baselineskip`
    and `\addvspace` the skip − `\parskip` after.
  - *adjustbox*: `\adjustbox{keys}{..}` and the environment with `width`, `height`,
    `totalheight`, `max width`, `max height`, `scale`, `center`; graphicx's
    `\scalebox{h}[v]`, `\resizebox{w}{h}` (`!` keeps the ratio; `*` total height),
    `\reflectbox` and `\rotatebox{deg}` build the transformed box of §6.1. The
    environment's content is collected like collectbox does: leading spaces are
    ignored (a space after definitions that typeset nothing, such as
    `\newcolumntype{..}{..}`, is kept, since `\ignorespaces` stopped at them) and a
    trailing space is removed (`\unskip`).
  - *varioref*: `\vref{key}` is `~\ref{key}` and `\vpageref[same][other]{key}` the
    page text: on the label's own page `same` (default `\reftextcurrent`, nothing for
    `\vref`), on the next or previous page `on the next/following page`, `on the
    preceding/previous page` or, two-sided, `on the facing page` (`\reftextvario`
    alternates on the call count, odd: the first form), farther `on page N`; the pages
    are those of the label and of the call (an anchor). Its `.sty` is not executed: the
    kernel's `\labelformat` is defined (`\refstepcounter` is the kernel's).
  - *tasks*: `\begin{tasks}[options](n)` sets its `\task`s in n columns, row by row:
    each item a box of the column width with its label (`\alph*)`, left in 11pt) ending
    .3333em before the text, the text in a top-aligned box indented 2.5em; the current
    `\topsep` above and below the rows and `\itemsep` between them; `\task*` takes the
    rest of the row, `\task!` a whole row, `\task[l]` its own label; options `label`,
    `label-width`, `label-offset`, `item-indent`, `column-sep`, `start`, `style`.
  - *wrapfig*: `wrapfigure`/`wraptable` `[lines]{r|l|i|o}[overhang]{width}` set the
    figure in a box of the width and narrow the following paragraphs' lines by width +
    `\columnsep` − overhang (`\parshape`): `[n]` narrows n lines (wrapfig's counter n + 1, less the line of its
    empty `\@@par`), otherwise `(total + 2.6\baselineskip + 2\intextsep) /
    \baselineskip − 1` lines. The figure top
    is at the first wrapped baseline lowered by `\intextsep`. As wrapfig's
    `\WF@putfigmaybe`, the page is broken before the paragraph when the figure (plus
    1.5`\baselineskip` + 2`\intextsep`) does not fit in the room left and less than
    2.5`\baselineskip` is left (a page already past its goal has fired before:
    the room is that of the next page). Without `\usepackage{wrapfig}` the environments are
    undefined (W0002) and their body is ordinary text, as in LaTeX after the error.
  - *caption*: `\captionsetup[kind]{..}` keys `font` (sizes, `it`, `bf`, `sc`, `sf`,
    ...), `labelfont` (the label and its separator, `labelsep` `colon`, `period`, ..)
    and `textfont` (the text) inside `font`, each with `color=name` (the label's or the
    text's colour), `skip`, `position`; the caption's paragraph
    ends inside `textfont`, so a size there sets its lines' `\baselineskip`; a caption
    of several lines has the strut's height before its text and its depth after it
    (pdflatex `\showbox`), so its lines keep their `\baselineskip`; with `position=auto`
    a caption with no box before it in its float is at the top, and `\abovecaptionskip`
    and `\belowcaptionskip` swap; a zero rule between the caption and the float body
    (`\caption@rule`, next to the skip on that side) leaves no interline glue there.
    `\captionof{kind}` numbers a caption outside a float; a `\caption` outside a float
    (`W0312`) is dropped with the caption package (its recovery gobbles the arguments),
    set as plain text without it (the kernel's).
  - *subcaption*: sub-captions only inside `subfigure`/`subtable`; letters restart in
    every float. A sub-caption is the caption package's: `\small`, label `(a)` and a
    space, `skip=6pt` (or `\captionsetup[sub]{skip=..}`) above it, strut-high first and
    strut-deep last line, no `\belowcaptionskip` glue after a bottom sub-caption (so a
    `[b]` block keeps the strut's depth); a sub-caption first in its block still takes its
    skip above (`position=auto` is not applied to sub-captions; `[sub]{position=top}`
    swaps). `subfigure` without a position is bottom-aligned (subcaption's
    `\caption@ifcaption{[t]}{[b]}`; `[t]` with `position=top`), `B`/`T` are read as `b`/`t`.
    A `[t]` block whose first item is glue (a caption first) has height 0 (TeX's `\vtop`).
  - *Sectioning levels*: a sectioning command redefined through `\@startsection` takes
    the level given there (`\renewcommand\paragraph{\@startsection{paragraph}{5}..}`):
    the level decides `secnumdepth` numbering and which style is used.
  - *url*: url.sty sets the string as a formula (`\Urlmuskip` 0mu, D-170): `\UrlBreaks`
    (`.@\/!_|;>])?,&'+=#`) are Bin atoms, `\UrlBigBreaks` (`:`, and `-` with the
    `hyphens` option) Rel atoms, `([{<` Open, the rest Ord; TeX's rules 5 and 6 make a
    Bin an Ord at the start, after a Bin, Rel or Open, before a Rel and at the end. A
    break may follow a Bin (penalty 700, `\binoppenalty`) or a Rel (500, `\relpenalty`)
    unless a Rel comes next. The characters of `\verbatim@nolig@list`
    (`` ` `` `<>,'-`) carry an empty subscript, a box of `\scriptspace` (0.5pt) after
    them that protrusion looks through. A `.bbl`'s `\doi` is url.sty's
    (`\begingroup\urlstyle{rm}\Url`, breakable in the roman font) when url or hyperref
    is loaded, else `doi: #1`. `\urldef{\cmd}\url{text}` makes `\cmd`
    a macro standing for that `\url` (ACM-Reference-Format's `.bbl`). A package loaded
    twice keeps the union of its options.
  - *tabular* (array, booktabs, tabularx; `crates/folio-doc/src/typeset/table.rs`): a
    table is array.sty's `\halign` in a `\vtop` (`[t]`: the first item's height), a
    `\vbox` (`[b]`) or a `\vcenter` (on the math axis). Every column has a template:
    its u-part (before the first column the `|` rules, then `@{x}`, `!{x}` and
    `\tabcolsep` or `\tabcolsep` alone; elsewhere `\tabcolsep` unless `@{..}` precedes
    it), the cell, and its v-part (`\tabcolsep` unless `@{..}` follows; then `x` of
    `@{x}` or `!{x}`, then the `|` rules, `\doublerulesep` apart). A column is as wide
    as its widest single cell; a `\multicolumn{n}{spec}` replaces the n templates by
    the template of its spec (its own rules and separations) and, when wider than
    them, widens the last spanned column (TeX §801, shorter spans first); a row that
    ends early leaves the other columns, and their rules, empty. `tabularx` gives each
    `X` (target − the other templates)/(number of `X`), truncated, and an `X` in a
    `\multicolumn` spec the same width; without `X` templates, a `\multicolumn`'s `X` is
    as wide as makes the narrowest such cell's row the target width (tabularx's trials
    converge there), and a `tabularx` with no `X` at all keeps its natural width.
    `tabular*` spreads the excess over the boundaries. `l`, `c`, `r` cells are hboxes
    set in the template's box: infinite glue in the cell (`\hfill`) competes with the
    template's `\hfil` (`\hfill 2026` in an `l` cell goes to the column's right edge);
    `p{w}`, `m{w}`,
    `b{w}` and `X` cells are paragraphs of width w with `\@arrayparboxrestore`
    (justified, `\sloppy`, hyphenated) whose first line starts with a strut of
    `\ht\@arstrutbox` (`\everypar`) and whose last line ends with `\unskip`,
    `\nobreak` and a strut of `\dp\@arstrutbox` (`\@finalstrut`, so its last word
    can be hyphenated); `p` is a `\vtop`, `b` a `\vbox`, and `m` a `\vbox` lowered,
    when taller than `\strutbox`, by (height − `\ht\@arstrutbox`)/2 (array 2.5's
    `\ar@align@mcell`, `\baselineskip` being 0 in the alignment). `\@arstrutbox` is
    `\arraystretch` × (`\ht\strutbox` + `\extrarowheight`) high and `\arraystretch`
    × `\dp\strutbox` deep, with TeX's ⟨decimal⟩⟨dimen⟩ arithmetic (`\strutbox` is
    .7 and .3 `\baselineskip`); every row is at least that high and deep, and rows
    are stacked without interline glue. `\\[d]` makes the row at least
    `\dp\@arstrutbox` + d deep (d > 0) or adds `\vskip d` (d < 0). `\hline` is a rule
    of `\arrayrulewidth` across the table (`\doublerulesep` before a second one);
    `\cline{a-b}` is a rule over the templates a..b followed by
    `\vskip-\arrayrulewidth`. *booktabs*: `\heavyrulewidth`, `\lightrulewidth`,
    `\cmidrulewidth`, `\aboverulesep`, `\belowrulesep`, `\cmidrulekern` and
    `\defaultaddspace` are .08em, .05em, .03em, .4ex, .65ex, .5em and .5em of the
    normal-size roman (`cmr`) font in the document's encoding, as when the package is
    loaded (`\abovetopsep` and `\belowbottomsep` are 0); a rule follows
    `\aboverulesep` (`\abovetopsep` for `\toprule`) after a row and `\doublerulesep`
    after another rule, and is followed by `\belowrulesep` (`\belowbottomsep` for
    `\bottomrule`) unless a booktabs rule or `\addlinespace` comes next (booktabs'
    rule classes); `\cmidrule[w](lr){a-b}` is a rule over the templates a..b,
    shortened by `\cmidrulekern` on the sides named, and consecutive `\cmidrule`s
    share one line (`\vskip-w` between them); `\addlinespace[s]` is `\vskip s`. TeX's
    `\noalign{..}` between rows holds the same: `\vskip s`, `\vspace{s}`,
    `\smallskip`/`\medskip`/`\bigskip` add that space, `\hrule` is `\hline`, anything
    else is dropped.
  - *makecell* (native; its `.sty` is not executed): `\makecell[pos]{a\\b}` stacks its
    lines centred like `\shortstack` (`pos` t, b or c), `\thead` the same in
    `\footnotesize`; `\setcellgapes`, `\makegapedcells`, `\Xhline` and `\Xcline` are
    accepted and change nothing.
  - *multirow*: `\multirow{n}{w}{text}` (vpos `c`) is multirow 2.8's `\@xmultirow`: the
    text (`\strut text\strut`; `*`: an hbox, else a ragged-right paragraph of width
    `w`) is centred by `\vfill`s in a box of |n| × (`\ht` + `\dp` of the table's
    `\@arstrutbox`) whose top is at the top of the row's strut (n > 0) or which ends
    at the strut's depth (n < 0); the result has no height or depth.
  - `\shortstack[pos]{a\\b}` stacks the lines, each aligned by `pos` (`l`, `c`, `r`) in
    the width of the widest, with `\lineskip` 3pt between them, in a `\vbox`.
  - *longtable*: the first head stays, the continuation head and foot are dropped and
    `\endlastfoot` rows go last (one-page mode); `\count255=0` in a row is dropped.
  - `\renewcommand{\arraystretch}{f}` is scoped like a length (the table in which it
    appears), as in LaTeX.
  - `comment` environments are dropped; `\nicefrac{a}{b}` sets `a` raised in the
    script size, `/` and `b` (its arguments take the mode of the call: in math, `a` is a
    superscript and `b` a subscript of empty atoms around the `/`); `tikz` pictures are a
    native subset (§5.11).
  - **Inference rules.** `mathpartir` is folio's TeX (`packages/mathpartir/`, D-083):
    `\inferrule[name]{premises}{conclusion}` (and `\inferrule*`) is a `\dfrac` of the
    premises (one centred column, rows at `\\`) over the conclusion; `mathpar` is a
    display in which `\and` is a `\qquad`. Rule names are not printed.
  - **Pseudocode.** `algorithm` is a float (counter `algorithm`, name `\ALG@name`
    *Algorithm*, `\floatname{algorithm}{..}`; options `plain`/`ruled`/`boxed` and
    `section`..): `ruled` (the default, float.sty's `\fs@ruled`) is a 0.8pt rule, 2pt,
    the caption paragraph `{\bfseries Algorithm n} text` at the top, 2pt, a 0.4pt rule,
    2pt, the body (a list at its top has no `\topsep`, as in minipage mode), 2pt and a
    0.4pt rule; `plain` keeps the ordinary caption. `algorithmic` (algorithmic.sty),
    `algorithmicx` with `algpseudocode`, and `algcompatible` define their commands and
    keywords in folio's own TeX (`folio-doc/src/packages/algorithmic/*.tex`, spliced after
    the `\usepackage` like a package file and run in the class-author subset), so
    `\renewcommand{\algorithmicrequire}{..}`, `\algrenewcommand` and `\algnewcommand`
    work as in LaTeX. They lower to five native primitives: `\FolioAlgLine` (a numbered
    line), `\FolioAlgOpen`/`\FolioAlgClose` (a block), `\FolioAlgItem{label}` (an
    unnumbered line with that label: `\Require`, `\Ensure`, `\Statex`) and
    `\FolioAlgEnd{text}` (an end line; none with the `noend` option). The `algorithmic`
    environment is their list (`\begin{algorithmic}[n]` numbers every *n*-th line): labels
    `\footnotesize n:` (`\alglinenumber`, algorithmic's `\ALC@linenosize` and delimiter)
    right-aligned in a 1.2em box (0.5em unnumbered), `\labelsep` 0.5em, `\topsep` 0.2em, no
    item, paragraph or `\partopsep` skips. A block indents its lines by
    `\algorithmicindent`: algorithmicx's macro (1.5em, algcompatible 1em) on the line's
    first line only (`\hskip\ALG@tlm`), algorithmic.sty's length (1em) for the whole line
    (its nested lists). `\label` in a line refers to its number; `\algstore{n}` and
    `\algrestore{n}` continue the numbering. Not modelled: `\algdef` and the block
    definers (`W0001`), `\algrenewtext`, the empty `\nointerlineskip` line a `noend`
    end leaves (folio omits it: a following line is up to a depth higher).
    `algorithm2e` (`packages/algorithmic/algorithm2e.{tex,rs}`) has no `algorithmic`
    environment: the body of its `algorithm` float is the pseudocode. Its keywords and
    blocks are folio's TeX over the same primitives plus `\FolioAlgStop` (ends a line
    without `;`) and `\FolioAlgBlank`: `\KwIn`/`\KwOut`/`\KwData`/`\KwResult` (an
    unnumbered line starting **Input:**..), `\KwTo`, `\Return`/`\KwRet`, `\If`/`\uIf`/
    `\eIf`/`\ElseIf`/`\Else`/`\lIf`.., `\For`/`\ForEach`/`\ForAll`/`\While`/`\Repeat`
    and their one-line `\l..` forms, `\Switch`/`\Case`/`\Other`, `\Begin`, styles
    `\KwSty` (bold), `\FuncSty`, `\ArgSty`, `\DataSty`, `\CommentSty` (typewriter). A
    statement starts a numbered line wherever material follows a line end; `\;` ends it
    with `;` (none after `\DontPrintSemicolon`), `\\` and `\KwIn`.. without; `\tcp{c}`
    is `// c`, `\tcc{c}` `/* c */`, and a starred one ends the line with `;` and the
    comment flush right. Blocks close with an **end** line, except with `vlined` or
    `noend` (`\SetAlgoVlined`, `\SetAlgoNoEnd`; `\SetAlgoLined` restores them); the
    block rules of `lined`/`vlined` are not drawn (D-060). Lines are numbered with
    `linesnumbered` (`\LinesNumbered`): bold `\footnotesize` numbers in the
    `\parindent` margin, 0.7em before the text; a block indents its lines (all of them)
    by 1em; `\BlankLine` is `\vskip 1ex`. `ruled`/`algoruled` set the caption between
    rules as algorithm.sty's `ruled` with **Algorithm n:**; the other styles keep the
    ordinary caption. The `\Set..` style and layout commands are accepted without
    effect; the `\SetKw..` definers, whose names are built with `\csname`, define
    nothing (`W0001` at the use).
  - **Physics notation.** `physics` and `braket` are folio's TeX
    (`packages/physics/*.tex`, defined with `\NewDocumentCommand`, D-061): physics'
    `\qty` (`(..)`, `[..]`, `|..|`, `{..}`), `\pqty`/`\bqty`/`\Bqty`/`\vqty`,
    `\abs`, `\norm`, `\eval`, `\order`, `\comm`/`\acomm`/`\pb`, `\vb` (`\mathbf`,
    starred `\boldsymbol`), `\va`, `\vu`, `\vdot`, `\cross`, `\grad`/`\div`/`\curl`
    (bold `\nabla`), `\laplacian`, `\Tr`/`\tr`/`\rank`/`\erf`/`\Res`/`\Re`/`\Im`,
    `\qq{text}` and the `\qand`.. spacers, `\dd`, `\dv`, `\pdv` (with the order and
    the mixed form), `\fdv`, `\var`, `\bra`/`\ket`/`\braket`/`\ketbra`/`\expval`/
    `\mel` and their long names, `\mqty` and `\pmqty`.. matrices; delimiters grow
    (`\left..\right`) unless starred. braket's `\bra`, `\ket`, `\braket{a|b}`, `\set`
    and the growing `\Bra`, `\Ket`, `\Braket`, `\Set`. `inconsolata` sets `\ttdefault`
    to `zi4`; `upquote` is accepted.
  - **soul** is folio's TeX (`packages/soul/soul.tex`, D-092): `\hl`, `\ul`, `\st`,
    `\so` set their argument as ordinary text (it breaks across lines; no highlight,
    underline, strike or letter spacing), `\caps` too (soul's `\caps` letterspaces, it
    does not change the font); `\sethlcolor`, `\setulcolor`, `\setstcolor`, `\setul`,
    `\setuldepth`, `\resetul`, `\resetso`, `\soulregister`, `\soulaccent` are accepted.
- **Document files (D-028).** A relative name in `\input`, `\include`, `\usepackage`
  (a local `.sty`/`.cls`), `\bibliography`, `\bibliographystyle`, `\includegraphics` and
  `\IfFileExists` is looked up in the *document directories*, in order: the project root
  (the working directory, as pdflatex and Overleaf resolve names), then the main file's
  directory when that differs. A name found in both resolves to the root. Within a
  directory the forms are tried in the order each command gives (`f`, then `f.tex` for
  `\input`); `\graphicspath` entries are tried after the name itself, each relative to
  every document directory. Only then are the data trees asked (§8.1). The §9.3 fallback
  runs `pdflatex` in the main file's directory with the root first on `TEXINPUTS` (and on
  `BIBINPUTS`/`BSTINPUTS` for BibTeX), so it finds the same files. For `\includegraphics`
  a name that does not end in one of pdfTeX's graphics extensions (`.pdf .png .jpg .mps
  .jpeg .jbig2 .jb2` and their capitals, in that order) is tried with each of them, then
  as written, then with `.eps` (epstopdf); each name is looked for in the document
  directories, the `\graphicspath` entries and the data trees (format `tex`, as graphicx's
  `\IfFileExists` does), so `\includegraphics{example-image}` finds `example-image.pdf`
  from the `mwe` package. An EPS (or `.ps`) file is drawn from epstopdf's
  `<name>-eps-converted-to.pdf` beside it when there is one; otherwise it keeps the room
  of its `%%BoundingBox` and is not drawn (W0301, D-210).
  `page=N` and `pagebox=mediabox|cropbox|bleedbox|trimbox|artbox` select the page and
  box of a PDF (default page 1, `cropbox`). A file spliced by the import package's
  `\import`/`\subimport` adds its directory to the `\graphicspath` (D-240: for the
  rest of the document). A macro with arguments whose whole body is one splicing
  command (`\newcommand{\inputpdft}[2]{\subimport*{figures/}{#1.pdf_t}}`, in the
  document or in a `.sty` of its own that it `\usepackage`s) is spliced at each use
  with its arguments substituted; a name holding a parameter (`#1`) is never spliced.
- **Files the document writes and reads back (D-111).** After `\openout\s=f` (usually
  `\immediate`), a command whose definition (`\def`, `\long\def`, `\newcommand`)
  writes to `\s` starts a region that the document copies to `f`, up to
  `\end<command>` (wisconsin-calculus' `\answer ... \endanswer`, copied line by line
  with catcode tricks): the region is left out where it stands, and an `\input f` that
  finds no file reads the regions instead, each as `\item[]` region `\bigskip`, in
  document order (the lines the command's own `\write`s add before the region, such as
  an item label, are not reproduced).
- `\input{f}`, `\input f` and `\include{f}` are spliced into the source before parsing,
  recursively, from the document directories (trying `f` and `f.tex`), so that
  definitions and scopes run across files as in LaTeX; `\include` adds `\clearpage` before
  and after. The `import` package's `\import{dir}{f}`, `\inputfrom`, `\includefrom` and
  `\subimport{dir}{f}`, `\subinputfrom`, `\subincludefrom` (`dir` relative to the
  importing file's directory) and subfiles' `\subfile{f}` (only the text between the
  file's `\begin{document}` and `\end{document}` when it has a `\documentclass`) are
  spliced the same way; inside them, names are tried relative to the imported file's
  directory first. Before lookup a file name is *expanded*, as TeX expands what `\input`
  reads: `\jobname` is the main file's name without `.tex`, and the parameterless macros
  defined so far in source order (`\newcommand`, `\renewcommand`, `\providecommand`,
  `\DeclareRobustCommand`, `\def`, `\gdef`, `\edef`, `\xdef`, also in spliced files)
  are replaced by their bodies; braces are dropped. A name that still holds a command
  then (a macro with parameters, a conditional) is not found. Splicing commands that a
  macro expands to (a user wrapper around `\subfile`) are not seen, since splicing
  precedes expansion (D-038). A missing file is warning `W0311`. Diagnostics in included
  files point into the combined text.

**amsthm `\newtheoremstyle{name}{above}{below}{body font}{indent}{head font}{punct}{head
space}{head spec}`** defines a style for `\theoremstyle{name}`: the space above and below
(empty: `\topsep`), the body font, the head indented by `indent`, set in the body font then
the head font, the note in parentheses upright and medium, the punctuation, then the head
space (` `/`\space`: the body font's interword space, fixed; `\newline`: a line break; else
the length). The head spec is not read (the plain head). With newtxmath or newpxmath the
proof's `\qedsymbol` is their `\openbox`: glyph 131 of `U/ntxsym` or `U/npxsym`.

**§5.9 Colour (xcolor, colortbl).** Colours are evaluated when the document is built, in
document order, into `ColorDecl` tree nodes holding a §6.6 `Color`; the named-colour table at
the end of the build is kept in the settings for colour keys read at layout (tcolorbox).
- Names: xcolor's base colours in their own models (`red`…`violet` rgb; `cyan`, `magenta`,
  `yellow`, `olive` cmyk; `black`, `darkgray`, `gray`, `lightgray`, `white` gray), the
  `dvipsnames` set (cmyk) and the `svgnames` set (rgb), with the values of TeX Live's
  `dvipsnam.def`/`svgnam.def`. Options accumulate over several `\usepackage{xcolor}`; when
  both sets are loaded `svgnames` wins (xcolor processes it later). `table` loads colortbl.
- `\definecolor[type]{name}{model}{spec}` for `rgb`, `cmyk`, `cmy`, `gray` (components
  truncated to five decimals and clamped to [0, 1], as `\XC@calcN`), `RGB`, `Gray` and `HTML`
  (divided by 255 or 15 with xcolor's `\rdivide`: five decimals, plus 1sp when the sixth is
  ≥ 5), and `hsb`; `model1/model2` lists use the first. `\providecolor`, `\colorlet`.
- Expressions: `[-]name[!p[!name]]…`. Each `!p!c` mixes p% of the colour so far with (100−p)%
  of `c` converted to its model (a gray colour so far first takes `c`'s model:
  `white!70!blue` is rgb 0.7,0.7,1, as xcolor computes it) (a missing last name is `white`), with xcolor's arithmetic
  (`⟨decimal⟩⟨dimen⟩` products, `\rrshift` re-reading the printed value); `-` takes the
  complement. A p above 100 extrapolates away from `c` (`orange!140` is redder), as xcolor
  does; components outside [0, 1] are clamped, as the PDF viewer clamps pdfTeX's. In beamer,
  `name.fg`/`name.bg` name the parts of beamer colour `name` (beamer defines them whenever the
  colour is used), also in TikZ keys. Conversions use `\adjustUCRBG` = 1,1,1,1 and the NTSC gray weights. Postfix
  `!!` operators and `rgb:..` extended expressions are not supported (warning). `.` is black.
- Commands: `\color[model]{spec}` (a declaration until the group ends), `\textcolor`,
  `\normalcolor`, `\colorbox`, `\fcolorbox` (background over the `\fboxsep` area, frame in
  the frame colour, text in the current colour), `\pagecolor`/`\nopagecolor` (the background of the page the command lands on and of
  the following pages, until the next one; a clearing command's blank page — `\cleardoublepage`,
  nextpage's `\cleartooddpage`/`\cleartoevenpage` — is shipped with the page colour and
  `\pagestyle` given before the clearing, not with those given after it).
  Undefined colours are a warning and the command is ignored.
- colortbl: a cell's background is `\cellcolor` in the cell, else `\rowcolor` in the row's
  first cell or the `\rowcolors{start}{odd}{even}` alternation (rows with cells, from 1),
  else `\columncolor` in the column's `>{..}`. It is a running rule (the row's height and
  depth) over the cell and `\tabcolsep` on each side (colortbl's `\col@sep`, also at an
  `@{..}` boundary, where it reaches over the neighbour or out of the table), painted before
  the content. `\arrayrulecolor` colours the table's rules. Overhang arguments are ignored.
- Validation: on swatches of every model and mix form, and on the paper target's
  `\cellcolor[HTML]` tables, the colour operators are byte-identical to pdflatex's.

**§5.10 beamer (presentations).** `beamer` is a native class module (ADR-0014; code in
`folio-doc/src/packages/beamer/`: `build.rs`, `typeset.rs`); beamer.cls and its theme
files are never executed.
- *§5.10.1 Slides and pages.* Every frame becomes one slide per overlay slide (below), and
  every slide is one page of the paper size of `aspectratio` (43: 128×96 mm, the default;
  169: 160×90; 1610: 160×100; 149: 140×90; 141: 148.5×105; 54: 125×100; 32: 135×90;
  2013: 140×91). The class sets 11pt (`8pt`..`10pt`/`smaller` give 10pt, `12pt`.. 12pt),
  the sans-serif family for all text (`\familydefault=\sfdefault`; the `serif` font theme
  keeps roman), `\raggedright`, `\parindent` 0, beamer's list parameters (`\leftmargin`
  2em at every level, `\labelsep` .5em, `\topsep` 3pt plus 2pt minus 2.5pt, `\itemsep`
  3pt plus 2pt minus 3pt; nested: 2pt/0pt plus 1pt) and the `empty` page style, and loads
  hyperref, xcolor, graphicx, amsmath, amssymb and amsthm. A slide page is composed of: the
  `background canvas` colour; the headline box (its template's material at
  `\paperwidth`); the frame box, `\vbox to \textheight` with `\textheight` = paper height −
  headline − footline − 4pt (`plain`: the paper height), holding the frame title box
  (`\vbox{}`, the `frametitle` template, `\vskip0.25em`) and the body; the footline at the
  bottom; the sidebars from below the headline. The body is set at `\textwidth` = paper
  width − sidebars − text margins (`\setbeamersize{text margin left/right}`, 1cm by
  default) after an empty box (its first baseline is `\baselineskip` below the top), and
  placed with beamer's skips: `c` (default) 0pt plus 1fill above and 1.5fill below, `t`
  .2cm above, `b` fill above. Material outside frames is not typeset. Frame options:
  `t`/`c`/`b`/`s`, `plain`, `fragile` (no effect: verbatim is read from the source),
  `label=` (for `\againframe`), `noframenumbering`, `shrink`/`squeeze` (accepted),
  `allowframebreaks` (one slide; the body may overflow). `\frame{..}` is the command
  form. Each slide has the destinations `frame.N` and `frame.N.S`.
- *§5.10.2 Overlays.* A frame is built for slide 1, then again for each slide while a
  larger slide number has been seen in an overlay specification of this or an earlier
  slide of the frame (beamer's loop). Counters are restored before each slide; only the
  first slide reports diagnostics. A specification `<..>` has `|`-separated parts:
  `[mode:]ranges` (ranges `n`, `n-`, `-n`, `n-m`, `*`, comma-separated; `+` is the value
  of `beamerpauses`, which steps by one after the specification, `.` the value before the
  last step, both with offsets `+(k)`), `action@ranges` (`alert@2`), or a mode name
  (`beamer`, `presentation`, `handout`, `trans`, `article`, `all`): in presentation
  (`beamer`) mode unprefixed and `beamer:`/`presentation:` parts apply; in handout and
  trans mode only their own and `presentation:` parts, and a specification without one
  is always on (one slide per frame); a mode-only specification is on in its modes.
  `\only<s>{x}`, `\alt<s>{a}{b}`, `\temporal<s>{before}{during}{after}`, `\onslide*<s>`
  and the frame's own specification choose material; `\uncover<s>{x}`, `\visible`,
  `\invisible`, `\onslide<s>` and `\onslide+<s>` (until the next `\onslide`), `\pause[n]`
  (`beamerpauses` + 1, or n; the rest of the frame from that slide on; ignored in handout
  mode), `\item<s>` (also as the default `[<+->]` of a list or a frame, and
  `\uncover<s>{\item ..}`) and the `*env` environments *cover* material: it keeps its
  space and is not drawn (`\setbeamercovered{invisible}`, the default: glyphs, rules,
  images and fills become kerns or empty boxes of their size), or is drawn with its
  colours mixed with 85% white (`transparent`, `dynamic`). `\visible` and `\onslide+`
  are always invisible. Overlay-aware commands (`\textbf<2>`, `\emph`, `\alert`,
  `\structure`, `\color`, `\textcolor`, `\includegraphics`, `\hyperlink`, `\label`,
  `\footnote`) apply only on the specification's slides. `\mode<m>{..}` (also with the group on the next line) keeps its material
  only in mode m. A bare `\mode<m>` makes what follows, up to the next `\mode`, mode m's. Handout mode comes from the `handout` class option (also through
  `\PassOptionsToClass`), trans mode from `trans`.
- *§5.10.3 Local structure.* `\titlepage`/`\maketitle` set the inner theme's title page:
  between `\vfill`s, centred colour boxes (`sep=8pt`) of `title` (with the subtitle at
  .25em), then after 1em `author`, `institute`, `date` (`\today` when not given) and,
  after .5em, `titlegraphic`; `\author`/`\institute` parts are joined by `\and` (a
  1em space), `\inst{n}` is a superscript, and the short forms (optional arguments, else
  the long ones without `\inst` marks and line breaks) feed the head and foot lines.
  Blocks (`block`, `alertblock`, `exampleblock`; the theorem-like `theorem`, `corollary`,
  `fact`, `lemma` (italic body), `definition(s)`, `example(s)` (example colours),
  `problem`, `solution`, `proof`, titled with their name and the optional note in
  parentheses, unnumbered unless `\setbeamertemplate{theorems}[numbered]`) are beamer's
  `block begin`/`block end` templates: after `\medskipamount`, a `block title` colour box
  and a `block body` colour box (`colsep*=.75ex` when the colours have backgrounds), then
  `\smallskipamount`; the `rounded` style draws them 4bp beyond the text with rounded
  corners (and a shadow with `shadow=true`). `columns` (`t`/`c`/`b`/`T`, `onlytextwidth`,
  `totalwidth=`) sets its `column`s (or `\column{w}` sections) as minipages with
  `\raggedright`, separated by `\hfill`; without `onlytextwidth` the row spans the text
  width plus both margins with `\hfill` at its ends too. `itemize` marks are the inner
  theme's (`triangle`: `\blacktriangleright` raised 1.25pt, 1.5pt below the first level;
  `circle`, `ball`, `square`; `[text]`: a bullet) in the `itemize item` colour;
  `enumerate` labels are `1.`, the nested `1.1`, or the number in a ball/circle/square,
  or a mini template (`[(i)]`, `[a)]`: its first `1`/`a`/`A`/`i`/`I` is the counter);
  nested lists use the `itemize/enumerate subbody` (`\small`) and `subsubbody`
  (`\footnotesize`) fonts. `\alert{x}` is x in the `alerted text` colour. Figures and
  tables in frames do not float; `\caption` is *Figure:* text, unnumbered.
  `\tableofcontents[opts]` lists the sections (not starred) separated by `\vfill`, each
  with its subsections .5em apart and indented 1.5em in `\small`, in the inner theme's
  style (numbers in balls, circles or squares, or `sections numbered`); `currentsection`
  shades the other sections (20% of their colour) and hides their subsections,
  `currentsubsection` shades the other subsections, and `hideallsubsections`,
  `hideothersubsections`, `sections={a-b}`, `firstsection=n` select.
- *§5.10.4 Colours, fonts and templates.* `\setbeamercolor[*]{name}{fg=,bg=,parent=,use=}`
  defines beamer colours: unset parts come from the parents in order, `use=` makes
  `x.fg`/`x.bg` available to the xcolor expressions, which also see `fg`/`bg` (the colour
  inherited so far, else `normal text`'s), and an empty value means no colour; `*`
  clears the entry first. `\setbeamerfont[*]{name}{size=,size*=,series=,shape=,family=,
  parent=}` is the same model for fonts (parents first; `size*={a}{b}` is
  `\fontsize{a}{b}\selectfont`, `size=\Tiny` 4pt on 5pt and `\TINY` 3pt on 4pt as
  beamerbasefont.sty defines them). A colour named in `use=` without a foreground or
  background lends the current one (`normal text`'s) to `x.fg`/`x.bg` (sidebartab's
  `sidebar.bg!70!..` mixes with white; D-131). `\usebeamercolor[fg|bg]{x}` sets the colour (and defines `fg`,
  `bg`), `\usebeamerfont{x}` the font. `\setbeamertemplate{x}{code}`,
  `\defbeamertemplate[*]{x}{name}{code}`, `\setbeamertemplate{x}[name]` and
  `\addtobeamertemplate{x}{pre}{post}` define templates; `headline`, `footline`,
  `frametitle`, `sidebar left/right`, `background canvas`, `background`, `title page` and
  `page number in head/foot` are built for each slide after its body. Predefined options
  folio implements natively: item and enumerate marks, `sections/subsections in toc`,
  `blocks` (`[rounded][shadow=true]`, `[default]`), `title page` (`rounded`, `shadow`),
  `theorems`/`caption` `[numbered]`, `page number in head/foot` (`[totalframenumber]`,
  `[framenumber]`), `footline` (`[frame number]`), `navigation symbols` (empty: off; the
  symbols are never drawn). A `beamercolorbox[wd=,ht=,dp=,sep=,colsep=,colsep*=,
  leftskip=,rightskip=,left,center,right,rounded,shadow,ignorebg]{colour}` is a `\vbox`
  of width `wd` (default `\textwidth`) whose paragraphs are aligned by the fill parts of
  the skips and padded by their natural widths and `sep`, with `ht`/`dp` forcing the
  box's height and depth and the colour's background painted under it; in a paragraph it
  is an inline box, otherwise a box of the vertical list. Inserts: `\insertframenumber`,
  `\inserttotalframenumber` (the document's frames), `\insertframetitle`,
  `\insertframesubtitle`, `\insertsection(head)`, `\insertsubsection(head)` and their
  numbers, `\insert[short]title/author/institute/date`, `\insertsubtitle`,
  `\insertlogo`, `\inserttitlegraphic`, `\insertslidenumber`, and the navigation:
  `\insertsectionnavigation{w}` (sections stacked right-aligned, `\insertsubsectionnavigation`
  left-aligned, in a box of 2.4375ex per entry of the longest list plus 1.825ex),
  `\insertsection/subsectionnavigationhorizontal{w}{l}{r}` (in a row, a fill in `l` or
  `r` aligns), `\insertnavigation{w}` (each section over one dot per frame) and
  `\insertverticalnavigation{w}` (beamer's sidebar entries: every section and
  subsection, each a `beamercolorbox[wd=w,leftskip=3pt|5pt,rightskip=1ex plus1fil]`
  holding `\vbox{}` the short title with its `\\` line breaks `\vbox{}\vskip-1.5ex`, in
  the `section/subsection in sidebar` font and colour, the current one's background as a
  tab, the others `.. shaded`; a section entry is preceded by `\vskip1ex`; consecutive
  entries get the interline glue of the sidebar's font, `\lineskip` when they overlap);
  entries other than the current one are drawn at 50% of their colour when no `shaded`
  colour is set. The sidebar templates are set in the `sidebar left/right` font, in a
  `\vbox to\paperheight{template\vfil}`; the head and foot lines with `\textwidth` =
  `\hsize` = the paper width. A `beamercolorbox` wider than `\textwidth` reaches into the
  margins (`\hbox to\textwidth{\hskip0pt minus\beamer@leftmargin box \hskip0pt
  minus\beamer@rightmargin}`, centred when rounded), and the frame title is set at
  `\textwidth` after the left margin, like the body. `\section<mode>[short]{title}` (and
  `\subsection`, `\subsubsection`) take a mode specification; for another mode the
  command is left out. `\ExampleInline{text}` (`\BeispielInline`) is beamer's
  compatibility command: `Example:` in the document's language and the text, in the
  `example text` colour.
  These are computed at layout from the whole document.
- *§5.10.5 Themes.* `\usetheme`, `\usecolortheme`, `\usefonttheme` and `\useoutertheme`
  are replaced, before parsing and like local packages (§5.8), by a local
  `beamer[color|font|outer]theme<name>.sty` next to the document (executed in the
  class-author subset), else by the theme file folio ships (`folio-doc/src/packages/beamer/themes/`):
  the 28 presentation themes as the inner, outer, colour and font themes they combine,
  beamer's 19 colour themes and 6 font themes as their `\setbeamercolor`/`\setbeamerfont`
  statements, and the outer themes `default`, `infolines`, `split`, `shadow` (the frame title
  on a horizontal shading drawn as 24 strips), `smoothbars`, `miniframes`, `sidebar`
  (`tree` and `smoothtree` as `split`) as templates in the subset above. The base theme
  `default` comes with the class. Inner themes are native choices: `default` (triangles,
  plain blocks), `circles`, `rectangles` (squares), `rounded` (balls, rounded blocks and
  title, `shadow=true`). Three contributed themes are approximated the same way:
  `metropolis`, `focus` (its colours, frame title bar, section and subsection pages as
  plain unnumbered frames) and `trigon` (its light colours, `\titleframe`, a section page
  at every `\section`; no triangle backgrounds or logos). metropolis loads tikz, and its
`standout` frames are plain, unnumbered and centred, on the `palette primary` background
in its foreground colour and the `standout` font (`\Large` bold). `\subsectionpage` uses a theme's
  `subsection page` template when it has one, else the section page's. Another theme is
  reported once (W0301) and the default is used.
- *§5.10.6 Article mode.* With `beamerarticle` the document stays an article: frames are
  their bodies, the frame title is `\paragraph*{title}\ \par`, blocks are paragraphs with
  their title in bold (`alertblock`: bold italic, `exampleblock`: italic) between
  `\medskipamount`s, theorems paragraphs with a bold head, `columns` is its material, overlay specifications are evaluated in the
  `article` mode (`\mode<presentation>` material is left out), and the beamer commands
  are accepted.
- *§5.10.7 Notes.* `\note[itemize|enumerate]{text}` (in a frame: after each of its
  slides; after a frame: after its last slide) is a page only with
  `\setbeameroption{show notes}`: a plain slide with the date and short title, a
  quarter-size copy of the slide's title and body at the right, and the notes in
  `\small`. Without the option notes are dropped.


**§5.11 TikZ (pictures).** `tikz` is a native module (code in
`folio-doc/src/packages/tikz/`: `build.rs`, `math.rs`, `typeset.rs`); pgf is never
executed. A `tikzpicture` (or `\tikz[opts]{..}`, `\tikz[opts] statement;`) is an inline
box, placed like `\includegraphics`.
- *Reading.* The builder reads the statements (SPEC §2.5 `@foreign` bodies) in order:
  `\draw`, `\fill`, `\filldraw`, `\path`, `\node`, `\coordinate`, `\clip` (its box
  counts and, as pgf's `\pgf@relevantforpicturesizefalse`, later paths of its scope do not
  enlarge the picture; nothing is clipped), `\shade`/`\shadedraw` and `\useasboundingbox`, up to `;`;
  `{..}` groups and `scope` (with options) nest; `pgfonlayer{background}` and the
  `on background layer` key paint behind what came before. `\foreach \x[/\y] [count=\i
  (from n), evaluate=\x as \v using e] in {list} body` reads its body once per item, the
  variables substituted (lists `a,b,...,e` of numbers or letters; at most 10 000
  iterations per picture). `\pgfmathsetmacro`, `\pgfmathtruncatemacro` define variables.
  `\setcounter`, `\addtocounter`, `\stepcounter`, `\pgfmathsetcounter` and
  `\pgfmathaddtocounter` among the statements set the document's counter (the value a
  pgfmath expression), and `\the<counter>` reads it in later statements (colours,
  coordinates). A `coordinate[pos=t]` after a segment is placed on that segment.
  `\tikzset{..}`, `name/.style`, `.append style`, `.default`, `.style args`, `.code args`
  of the `<#1>#2` idiom (below) and `\tikzstyle{name}=[..]` define styles (in a picture
  or scope: local to it); `every picture`, `every node`, `every path`, `every label`,
  `every pin`, `every pin edge` and `nodes={..}` apply where pgf applies them. Other
  commands are built for their effect (`\definecolor`, `\colorlet`, `\setlength`); what
  they would typeset is not drawn (W0301).
- *Coordinates.* `(x,y)` (numbers in the `x`/`y` units, 1cm by default, or dimensions),
  `(a:r)` and `(a:rx and ry)`, `(name)`, `(name.anchor)` (`north`.., `north east`..,
  `center`, `base`, `mid`, `text`, angles), `+(..)`/`++(..)`, `(a |- b)`/`(a -| b)`, calc
  `($ f*(a) + (b)!t!(c) - (d)!2cm!(e) $)`, and `([opts]c)`. Values are pgfmath
  expressions: `+ - * / ^`, comparisons, `?:`, units, length registers, `\dimexpr`, and
  the functions `sin cos tan asin acos atan atan2 sqrt abs exp ln log10 pow mod min max
  int round floor ceil deg rad veclen sign frac`, `pi`, `e`.
- *Path operations.* `--`, `|-`, `-|`, `.. controls a [and b] ..`, `rectangle`,
  `circle`/`ellipse` (with `(r)`, `(rx and ry)` or `radius` keys), `arc` (`(a:b:r)` or
  `start angle`/`end angle`/`delta angle`/`radius`), `grid` (`step`), `to[..]` and
  `edge[..]` (straight, `bend left/right[=deg]`, `out`/`in`, `looseness`, `loop`
  `above`/`below`/`left`/`right`: Béziers with controls at 0.3915 × looseness × the
  distance, as pgf), `cycle`, `node`, `coordinate`, `plot coordinates {..}` and
  `plot (x,y)` (`domain`, `samples`, `variable`; joined by straight lines). A line to or
  from a bare node name starts and ends at the node's border (outer sep included),
  towards the other end or the controls. Nodes written between an operation and its
  target sit at `pos` (0.5 by default: `midway`; `near start`, `at end`, ...) of that
  segment, nodes after a coordinate at it (or at `pos` of the previous segment).
- *Keys.* Colours (xcolor names and expressions, `color=`, `draw=`, `fill=`, `text=`,
  `none`), `line width`, `ultra thin`..`ultra thick`, `help lines`, `solid`,
  `dashed`/`dotted` (and `densely`/`loosely`), `dash dot`, `dash pattern`, `line cap`,
  `line join`, `rounded corners[=r]` (4pt) and `sharp corners`, arrow tips (`->`, `<-`,
  `<->`, `-|`, `|-|`, `-latex`, `-stealth`, `-to`, `*`, `o`, `>=tip`, arrows.meta
  `-{Stealth[length=..,width=..]}`, `Latex`, `To`, `Bar`, `Circle`), `shorten <`/`>`,
  `scale`, `xscale`, `yscale`, `xshift`, `yshift`, `shift={(c)}`, `rotate`, `x=`, `y=`,
  `opacity`, `fill opacity`, `draw opacity`, `text opacity`, `baseline[=dim or (c)]`,
  `overlay`; for nodes `anchor`, `above`/`below`/`left`/`right` and their combinations
  (`=dist`; positioning's `=of n`, `=d of n`, `=d1 and d2 of n`, `=of n.anchor`: border to
  border at `node distance`, 1cm, numbers in the x/y units; the old `right of=n`: centre
  to centre), `inner sep`, `inner xsep`/`ysep` (.3333em), `outer sep` (half the line
  width), `minimum width`/`height`/`size`, `text width` (a ragged-right paragraph),
  `align` (lines split at `\\`, each aligned; with `text width`, the paragraph's
  alignment), `font`, shapes `rectangle`, `circle` (the radius is half the diagonal of
  the text box with inner sep), `ellipse`, `diamond` (`aspect`), `coordinate`,
  `rectangle split` (parts at `\nodepart{..}`, stacked, `rectangle split part fill`),
  `label=[opts]pos:text`, `pin=` (at 3ex, with an edge in `every pin edge`, pgf's
  `help lines` by default), `fit=(a)(b)..`, `name`. Node text is typeset by the normal
  typesetter (an hbox; leading and trailing spaces dropped) in the node's font and text
  colour. Keys folio does not know are ignored with one warning each (W0301); the
  picture is still drawn.
- *Painting.* A path is filled (`Fill`, nonzero rule) and then stroked (`Stroke`) in
  order; its nodes and its edges come after it, in order. Arrow tips are drawn at the
  open ends (the line shortened under a filled tip): arrows.meta tips with their
  defaults (length 3pt + 4.5 line widths, width 0.75 of it), classic tips scaled with
  the arrow size 0.28pt + 0.3 line widths.
- *Size.* The box is pgf's bounding box: every path point and Bézier control point, half
  the line width around a stroked path, node shapes (without their outer sep), arrows.meta
  tips (classic tips do not count); `\useasboundingbox` fixes it. Its left edge is the
  box's left; the baseline is the box's bottom, or the `baseline` value (`(c)` evaluated
  after the picture, so `current bounding box` is known). `overlay` pictures take no
  room and are drawn when their page is composed: the place of the picture's origin on
  the page is found then, the `current page` node is the media box in the picture's
  coordinates, and the picture is typeset in the state it was read in (D-130).
- *beamer.* `\only`, `\uncover`, `\visible`, `\invisible`, `\onslide` (with and without
  braces), `\alt`, `\temporal` and `\pause` around statements, `\draw<2->`/`\node<2>`
  (`\only`), and the keys `onslide=<s>{keys}` (any style used with a `<..>` value),
  `alt=<s>{a}{b}`, `visible on=<s>`, `invisible on=<s>` follow §5.10.2: material chosen
  away is not read, covered material keeps its room and is not painted; specifications in
  material not read on a slide still count slides.
- *Not supported.* pgfplots (`axis` environments keep the room of their `width` and
  `height`, 240pt × 207pt by default, and are left empty), matrices, trees, `pic`,
  decorations (drawn as plain paths), patterns and shadings (D-044), clipping, `let`,
  intersections, `remember picture` and `current page`. Each gives one warning (W0301).
---

## §6 Layout

The parts of TeX that are well designed are kept as specified algorithms.

**§6.1 Boxes and glue.** Same model as TeX: hbox/vbox, glue with stretch/shrink orders,
kerns, penalties, rules. Arithmetic is in **fixed-point scaled points (1/65536 pt)**, so
results are deterministic across platforms. Normative details:
- Interline glue is TeX's §679: `\baselineskip` less the previous depth and the box's
  height, or `\lineskip` when that is less than `\lineskiplimit`; both are registers
  (1pt and 0pt by default; IEEEtran sets both to 0pt, acmart `\lineskiplimit` to 1pt),
  also in displays.
- Dimensions are converted from units with TeX's rules (TeX: The Program §102, §458);
  `xn_over_d`, `badness` and `print_scaled` are TeX's integer functions.
- `hpack`/`vpack` compute natural size, stretch and shrink per order and set the glue as
  in TeX §649–§667 and §668–§678, including the `\maxdepth` limit of vboxes and the
  reports: underfull/loose (badness > `\hbadness`), tight, and overfull (excess > `\hfuzz`,
  or any excess if `\hbadness` < 100). Packing never fails; reports are values.
- The glue ratio is an **exact rational** (excess / total stretch or shrink), not TeX's
  floating-point `glue_set` (D-008). A glue item's set width is rounded half away from
  zero; output positions use cumulative totals, so the glue of a box adds up to exactly
  the excess.
- A discretionary owns its replacement text (TeX keeps it in the main list after the
  node); unbroken, it contributes the replacement's width.
- **Box transformations** (P5e) are pdfTeX's `\pdfsave`/`\pdfsetmatrix`/`\pdfrestore`, as
  graphicx's `pdftex.def` uses them: the whatsits `Save`, `SetMatrix{a, b, c, d}` (16.16
  fixed point, applied about the current point) and `Restore`. Layout never looks inside
  them; the document layer builds the box of the *transformed* result with the
  dimensions graphicx computes (`\scalebox`, `\resizebox`, `\rotatebox`, adjustbox's
  `width`/`max width`/`scale`), and the transformed material inside it has zero width.
- **Filled paths** are the whatsit `Fill(FillPath{color, even_odd, segments})`: subpaths
  of `MoveTo`, `LineTo`, `CurveTo` (a cubic Bézier, two control points) and `Close`, in
  scaled points relative to the current point (x to the right, y upwards), filled in
  their own colour with the nonzero (`f`) or even-odd (`f*`) rule, between `q` and `Q`
  so the colour stack (§6.6) is unaffected. Layout treats it as a zero-size whatsit;
  the document layer reserves the room (tcolorbox, TikZ).
- **Stroked paths** are the whatsit `Stroke(StrokePath{color, width, cap, join, dash,
  dash_phase, segments})` (ADR-0015): the same segments, stroked in their own colour
  between `q` and `Q` with PDF's `w`, `J` (butt, round, square), `j` (miter, round,
  bevel) and `d` (on/off lengths); the defaults (butt, miter, solid) are not written.
- Text becomes glyphs through the font's lig/kern program with left and right boundary
  characters (TeX's `reconstitute`, §905–§911), one run per font. After a ligature or
  character whose last input character is the font's `\hyphenchar`, an empty
  discretionary is appended (paragraphs only). Interword glue follows §1041–§1044:
  `\spaceskip`/`\xspaceskip` or the font glue, with the space factor scaling stretch by
  `sf/1000` and shrink by `1000/sf`, plus the extra space when `sf ≥ 2000`. Space factor
  codes are LaTeX's: 999 for capitals, 3000 `.?!`, 2000 `:`, 1500 `;`, 1250 `,`, 0 for
  `)'` and `]`; `\frenchspacing` sets the punctuation to 1000 (the last
  `\frenchspacing`/`\nonfrenchspacing`, or the class's, holds for the whole document).

`\rlap{x}` and `\llap{x}` are `\hbox to\z@{x\hss}` and `\hbox to\z@{\hss x}`; the glue
that `\makebox[w][pos]` adds is `\hss` (it shrinks too, so a box narrower than its content
lets it stick out). `\strut` is `\unhcopy\strutbox`: a rule of no width, .7 of the
`\baselineskip` in effect high and .3 deep (in vertical mode it starts a paragraph).
Verbatim text (`\verb`, `verbatim`) never breaks at a space (LaTeX's
`\@xobeysp` is `\nobreakspace`). `trivlist` is a list of the current level with zero
`\leftmargin`, `\labelwidth` and `\itemindent`; an explicit `\leftmargin` never makes
`\labelwidth` negative. A list that starts while an item's label is still waiting (`\item
\begin{enumerate}`, LaTeX's `\if@inlabel`) puts that label on its first item's line
(`\@donoparitem`: `\hskip-\leftmargin` label `\hskip\leftmargin`, the last skip grows by
`\@outerparskip − \parskip`) and adds no skip above or below itself (`\@noparlist`).

**§6.2 Line breaking.** Knuth–Plass total-fit, with TeX's badness, demerits, `\tolerance`,
`\pretolerance`, `\emergencystretch`, looseness, and Liang hyphenation using the TeX
pattern files for the active babel language, and pdfTeX's character protrusion and font
expansion when the `microtype` package is loaded (below). Normative details:
- The algorithm is TeX §813–§890: up to three passes (pretolerance without
  hyphenation; tolerance with hyphenation; then `\emergencystretch` added to the
  background stretch), legal breakpoints at glue after a non-discardable, at explicit
  kerns and math-off followed by glue, at penalties < 10000 and at discretionaries
  (`\hyphenpenalty`, or `\exhyphenpenalty` when the pre-break text is empty);
  fitness classes very loose/loose/decent/tight with `\adjdemerits`;
  `\doublehyphendemerits`, `\finalhyphendemerits`, `\linepenalty`; the final-pass
  rule that keeps the last active node (overfull lines rather than no breaks);
  `\looseness`; `\parshape`, `\hangindent`/`\hangafter`, `\leftskip`/`\rightskip`;
  `\parfillskip` after a forbidden break, replacing a final glue.
- Ties between equal total demerits are resolved as in TeX (later candidates in the
  active list win when recording a break; the first minimal node wins at the end). An
  implementation MAY use prefix sums instead of TeX's delta nodes; results are identical.
- Infinite shrinkability in a paragraph is made finite (and reported).
- Hyphenation (§891–§918) applies to words that follow a glue node: letters by
  `\lccode`, same font, at most 63 letters, at least `\lefthyphenmin`+`\righthyphenmin`
  letters, uppercase-initial words only with `\uchyph > 0`, nothing after the word but
  characters, ligatures, implicit kerns, glue, penalties, inserts, marks or whatsits.
  Exceptions (`\hyphenation`) override patterns; the minima apply to both. Hyphenated
  words are rebuilt with TeX's reconstitution, so ligatures and kerns are correct in the
  pre-break, post-break and replacement texts (e.g. `dif-fi-cult`).
- Patterns and exceptions are read from the `\patterns{}`/`\hyphenation{}` groups of
  the TeX files. For `english` (language 0) the file is Knuth's `hyphen.tex`, which is
  what pdflatex's `language.dat` loads; other languages use `hyph-<lang>.tex`. The
  document's `\hyphenation{..}` words, and a class's list (amsart.cls's 162 words for
  amsart, amsproc, amsbook, and acmart and aamas, which load amsart: `ap-pen-dix`,
  `data-base`, ..), are exceptions of the main language (pdflatex's `\language` in the
  preamble), wherever the command stands.
- After breaking, lines are justified with `hpack` to their width and shifted by their
  indent; inserts and marks in a line migrate to the vertical list after it. Between
  lines go `\interlinepenalty` + `\clubpenalty` (after the first) + `\widowpenalty`
  (before the last) + `\brokenpenalty` (after a hyphenated line), and interline glue
  per TeX §679 (`\baselineskip`, or `\lineskip` below `\lineskiplimit`). The part of a paragraph
  after a display keeps the paragraph's `\clubpenalty`: TeX resumes it without
  `\everypar`, so a paragraph started after a heading (`\@afterheading`'s 10000) has no
  breakpoint after the first line under the display either.
- Validation (ADR-0001): on the P2 demo corpus (198 paragraphs, `article` 10pt, cmr10,
  hsize 345/200/150/100pt) the breaks are identical to pdflatex's in 100% of paragraphs.
- **microtype** (`\usepackage{microtype}` with pdfTeX defaults: `protrusion` and
  `expansion` on, `stretch = shrink = 20`, `step = 1`, all characters expanded alike;
  the options `protrusion=false`, `expansion=false`, `draft`, `stretch`, `shrink`, `step`
  are read; `\microtypesetup` is not) sets `\pdfprotrudechars=2` and
  `\pdfadjustspacing=2`. It follows pdftex.web 1.40.25 (`crates/folio-layout/src/microtype.rs`):
  - *Codes.* Protrusion applies to the text fonts of encodings T1 and OT1 (microtype's
    `alltext` set), expansion to the roman and sans families (`alltext-nott`). The
    `\SetProtrusion` lists come from `microtype.cfg` and `mt-<family>.cfg` of the TeX
    installation (`\MT@find@file`: `mt-<family>.cfg`, else the file of the family's base
    name with a `\DeclareMicrotypeVariants` suffix stripped, `LinuxLibertineT-TLF` →
    `LinuxLibertineT`; then the file of its `\DeclareMicrotypeAlias`, `lmr` → `cmr`,
    `ntxtlf` → `ptmx`): the list whose context matches encoding and, in microtype's order
    (`\MT@try@order`), family (or its alias), series and shape (`sl` has lists of its
    own), with its `load`ed lists; of two lists with the same context the later wins.
    Accented letters (T1) and ligatures (`ff`, OT1 and T1) inherit their base letter's
    codes (`\DeclareCharacterInheritance`). A value `v` (thousandths of the character
    width) becomes the code `round(wd·v/quad)` of the base character; heirs get the same
    code. Keys are characters, text commands, or slots (decimal, `"hex`, `'octal`).
  - *Breaking.* A character's font stretch (shrink) is its width in the font expanded
    to the limit minus its width; a font kern between two characters of one expandable
    font stretches by its width in the expanded font minus its width (signed: a negative
    kern stretches negatively). They are summed like glue stretch, in pdfTeX's list
    order: a discretionary's replacement text counts where it stands (unless the line
    breaks there; a post-break text counts on the next line), and a kern counts only
    between its immediate neighbours in that order (a kern ending a replacement text
    sees the character after the discretionary). For a candidate line
    the shortfall grows by the left protrusion of its first character and the right
    protrusion of its last one (`total_pw`; inserts, marks, penalties, whatsits, zero
    kerns, font kerns, empty boxes and the zero `\leftskip`/`\rightskip`/`\parfillskip`
    are skipped, D-171; the search descends into non-empty boxes and passes over a box
    whose list is all skippable, `find_protchar_left`/`right`, so a box starting with
    glue, like a list item's `\@labels` or a heading's number box `\hskip #3 \@svsec`,
    stops it), then the font stretch
    (shrink) absorbs it: if it is larger than the shortfall, the shortfall becomes
    `stretch / (limit / step) / 2`, else it is reduced by it (`try_break`).
  - *Lines.* Margin kerns of minus the protrusion are put before the first and after
    the last character (`\pdfprotrudechars > 0`). With `\pdfadjustspacing > 0` the line
    is packed with `cal_expand_ratio`: if it must stretch (shrink) with finite glue and
    has font stretch (shrink), the ratio `divide_scaled(excess, font stretch, 3)`
    (clamped to ±1000) expands every character to `ratio · limit / 1000` thousandths,
    rounded to the step (`do_subst_font`, `fix_expand_value`), also in discretionaries;
    font kerns keep their widths (pdfTeX substitutes the character before a kern first,
    so `kern_stretch` sees two fonts); the glue takes the rest.
  - *Patches.* microtype's `item` and `footnote` patches (`\leftprotrusion` appended to
    `\@item` and before a footnote's text): the first character of an item's text after
    its label, and of a footnote's text after its mark, is preceded by an explicit kern
    of minus its left protrusion (`char_pw`), when the text starts with a character
    (spaces, colour and anchors skipped). `\bibitem` gets none: the token after its
    `\item` is code, not text.
  - *Expanded fonts* are pdfTeX's auto-expanded fonts: the base font with every width,
    italic correction and kern scaled by `(1000 + e) / 1000` (rounded), the parameters
    kept; a virtual font's local fonts are expanded alike. The PDF writer draws them
    with the base font and a text matrix scaled horizontally by `(1000 + e) / 1000`.

**§6.3 Page building.** Specified *independently* of TeX's output routine:
1. Main-column material is broken with TeX's page-cost formula
   (badness + penalty + insert costs), TeX §980–§1028: material is discarded at the
   top of a page until the first box, `\topskip` glue is inserted before it,
   `\maxdepth` limits the page depth, breakpoints are penalties < 10000, glue after a
   non-discardable and kerns followed by glue; cost `b + p + insert_penalties` for
   `b < 10000`, 100000 for `b = 10000`, `p` for forced breaks, and the best (least, later
   wins ties) break is taken when the cost becomes infinite or a break is forced. The
   break penalty becomes `\outputpenalty` and is replaced by 10000. There is no
   `\output` routine: the page box, its insertion boxes and its marks are returned to
   the document layer, which composes the page as LaTeX's `\@makecol` and
   `\@outputpage` do (text block of `\textheight`, footnotes after `\skip\footins`
   and `\footnoterule`, `\raggedbottom` by `\vskip 0pt plus .0001fil`, head box of
   `\headheight`, foot at `\footskip`). Bottom floats are added after the footnotes, as
   `\@combinefloats` runs after `\@makecol` has appended them, so they are below the
   footnotes; like `\@cflb`, every bottom float is followed by `\floatsep` and the last
   by `-\floatsep`, so its depth counts in the column. The text is *unboxed* into the page
   box (`\unvbox\@outputbox`): its glue is set again in the `\vbox to\@colht`. Under
   `\flushbottom` (`\@textbottom` empty) the page's own glue (`\parskip`, display,
   heading, list, float separation and `\intextsep` skips) stretches or shrinks so the
   last line sits at the bottom of the text block, as TeX's `vpack` sets it (an
   underfull page stretches its finite glue beyond badness 100); under `\raggedbottom`
   the `.0001fil` takes the slack. The last `\flushbottom` or `\raggedbottom` of the
   document (in a class-author `.sty` too) decides; without one, article's default is
   `\flushbottom` with `twoside` or `twocolumn`, else `\raggedbottom`. After a heading (LaTeX's `\if@nobreak`) no break is allowed until the
   next paragraph: a `\label` or anchor in vertical mode is followed by `\nobreak`
   (`\@esphack`), a heading's own anchor is inside the heading, and a float placed
   `h` there is preceded by `\nobreak` (`\@addtocurcol`). A float placed `h` is set as
   `\@addtocurcol` does: penalty, `\intextsep`, the float, `\penalty\interlinepenalty`,
   `\intextsep`, and `\vskip-\parskip` for a float met between paragraphs. Placing a bottom float on the page sets the page's `\maxdepth` to 0
   (LaTeX's `\@addtobot`), so the depth of the page's last line counts in its total.
   `\enlargethispage{l}` adds `l` to the goal of the current page and its text
   block grows by `l` (`\enlargethispage*` is the same); like LaTeX's `\@kludgeins`
   insertion it belongs to the page it lands on, the next one when the page was broken
   before it. Footnote text is set with `\interlinepenalty` 100
   (`\interfootnotelinepenalty`), the costs at which a footnote is split. The end of the document is
   `\vfil\penalty-10000`. The main vertical list starts with `\prevdepth` 0pt (as after
   `\begin{document}`; revtex and one-column IEEEtran leave TeX's −1000pt, so a `\vspace*` at the
   start is followed by no interline glue), and `\clearpage`/`\cleardoublepage` (also a chapter's) leave it
   at 0pt (their `\vbox{}`), so the first box after a `\vspace*` at the top of a page
   gets its `\baselineskip` glue; `\vspace*{s}` is LaTeX's `\@vspacer` (an invisible
   rule, `\nobreak`, `\vskip s`, `\vskip\z@skip`) and restores the `\prevdepth` from
   before the rule.
2. Floats use LaTeX's placement rules, made explicit and deterministic:
   the `htbp!H` specifiers, `\topfraction`, `\bottomfraction`, `\textfraction`,
   `\floatpagefraction`, the counters `topnumber`, `bottomnumber` and `totalnumber`, and
   float order preserved per kind. The algorithm is spelled out in `spec/floats.md`
   (draft); until it is implemented (P3) the behaviour is whatever the reference
   implementation does, plus tests. The page builder exposes `\pagegoal`, `\pagetotal`
   and a way to reserve space on the current page for the float placer.
3. Footnotes are inserts with `\skip\footins`, `\count\footins` = 1000 and
   `\dimen\footins` = 8in, placed and split across pages as TeX does (§1008–§1010 with
   `vert_break`, §1018–§1021 with `\splittopskip` via `prune_page_top`). Held-over
   insertions go back to the front of the contribution list (LaTeX's `\@reinserts`).
   A class's further footnote levels (manyfoot's `\DeclareNewFootnote`: acmart's
   authors' addresses and copyright notes) are a second insertion class set after the
   footnotes (`FOOTINS_B`); each such note brings its own `\skip\footins` and rule, so
   a page with only those notes has no `\footnoterule`.
4. Marks give running heads (fancyhdr semantics: first, last and top marks per page).
5. **Two-column mode** (`twocolumn` class option, `\twocolumn[top]`, `\onecolumn`),
   as LaTeX's `\@outputdblcol` and `\@topnewpage`: `\columnwidth` is
   `(\textwidth − \columnsep)/2` (truncated); paragraphs, footnotes and single-column
   floats are set at `\columnwidth`, `figure*`/`table*` and the top matter at
   `\textwidth`. The page builder fires *columns*: every column has the height `\@colht`,
   footnotes go under the column they belong to (`\@makecol`, `\footnoterule` of the
   class), and the first column is kept until the second completes the page:
   `\hbox to\textwidth{column \hfil \vrule width \columnseprule \hfil column}`, under
   the `\@topnewpage` box and the double-column top floats (`\@combinedblfloats`: each
   float followed by `\dblfloatsep`, then `\dbltextfloatsep` in place of the last one,
   in a `\vbox to\textheight`). `\twocolumn` and `\onecolumn` clear the page first;
   `\twocolumn[top]` sets `top` in a `\vbox` of `\textwidth` with `\@parboxrestore`,
   followed by `\vskip-\dbltextfloatsep`, and the columns of its page are shorter by its
   height and `\dbltextfloatsep`. A `\chapter` (report, book, KOMA-Script) in two columns
   is `\@topnewpage[\@makechapterhead]`: after the page is cleared the head is that
   full-width box, without `\@afterheading` (the next paragraph is indented, also after
   a heading with no text before the `\chapter`, whose `\if@nobreak` `\newpage` ends); a
   `\clearpage` on its page outputs it (`\hbox{}` while `\@dbltopnum` is −1) and the next
   page has full columns. After each fired column the builder stops, so the next
   column's goal (`\@colht`) and float reservations are set before its first item, as
   TeX runs `\output` there (D-030). A float's `\penalty-10004` is a breakpoint: if the
   page is already overfull where a float ends and an earlier break was feasible, the
   page is fired there first and the float is placed on the next page or column, as TeX's
   `build_page` does. Double-column floats follow floats.md §F.9. `\clearpage` in two
   columns outputs the pending single-column floats as float columns, fills an empty
   second column, then outputs the double-column floats on float pages
   (`\@doclearpage`).
   **`multicols`** (multicol): the text before it (`[\section{..}]`) is set in full width;
   the body is set as one vertical list at `(\linewidth − (n−1)\columnsep)/n` with
   multicol's `\tolerance` 9999, `\pretolerance` −1 and `\emergencystretch` 4pt·n,
   between `\addvspace\multicolsep` (12pt plus 4pt minus 3pt) skips; it continues the
   paragraph state of the text before it (no indentation after a heading). The page
   builder splits it with `vert_break` (TeX's `\vsplit`, `\splittopskip` = `\topskip`)
   into `n` columns of the room left on the page, page after page; the last part is
   balanced at the least column height, in 1pt steps from the even share, at which the
   last column takes the rest (D-031), unless `multicols*`, whose last columns fill the
   page. Each row of columns is an `\hbox` of `\linewidth` with `\columnsep` between the
   columns. Footnotes in the region go to the foot of the page. A region that starts with
   less than `\premulticols` (50pt) left on the page starts a new page. `\columnbreak`
   ends a column (after the current line in a paragraph). A body that ends with
   `\newpage` (`\vfil\penalty-\@M`) is not balanced: its columns are filled at full
   height and the page ends.
   **revtex's last page** (ltxgrid's `\balance@two`, at the end of the document only;
   a `\clearpage` before leaves its columns as they are): the material of the page's
   two columns is joined (the second column's `\topskip` glue after `\kern-\dp` of the
   first column's last box and `\baselineskip − \topskip`), split with `vert_break` at a
   height found by bisection (start at half the natural height, step halved each round,
   up when the first part is the shorter; stop when the parts' natural heights differ by
   less than .5pt or the step is under .5pt; the remainder starts with `\topskip`), and
   both columns are set to the taller part's height (at most `\@colht`) with their own
   glue (revtex is `flushbottom`: the shorter column stretches). A last page with
   floats or footnotes, or whose material stays in the first column, is not balanced (D-180).
   **revtex's `\onecolumngrid`/`\twocolumngrid`** (ltxgrid's `\do@columngrid`) change the
   mode without a new page: the page so far is taken from the page builder
   (`\pagesofar`); leaving two columns its columns are balanced as the last page's and
   set as one row of `\textwidth`, the one-column material following on the same page;
   leaving one column it becomes the top box of a two-column page (as `\twocolumn[top]`,
   without the clearing). A page that already holds floats or footnotes is ended in each
   column instead (D-310). Deferred floats stay deferred.
6. **Submission rulers.** When a conference style's own switch says the copy is not final
   (`\iclrfinal` false for iclr20xx_conference.sty, `\icmlshowauthors` false for ICML;
   the expander reports the final value of every `\newif` boolean), every page gets the
   style's `\makevruler`, as its `\AddToShipoutPicture` puts it: gray .7 numbers with
   three digits, right-aligned 35pt left of the text block, one per 12pt from `1ex` below
   the ruler's top, `h/12pt + 1` of them for a ruler of height `h` (`0.993\textheight`
   with its bottom 3.7pt above the text block's in `phvb` at 8pt for ICLR; `\textheight`
   with its bottom 5.2pt below in the text font for ICML), numbered on from the previous
   page; it is drawn after the page's material.

Page-break requests: `\pagebreak` and `\pagebreak[4]` end the page as `\newpage`;
`\pagebreak[n]` for n < 4 is the vertical penalty `-\@lowpenalty` (51), `-\@medpenalty`
(151), `-\@highpenalty` (301) or 0 for n = 0, a place the page builder prefers but need not
take; inside a paragraph it is LaTeX's `\vadjust{\penalty..}`: the penalty follows the
line the request ends up in.
`\smallbreak`, `\medbreak` and `\bigbreak` end the paragraph and then, when the last skip
of the vertical list is smaller than `\smallskipamount`/`\medskipamount`/`\bigskipamount`,
remove it and add the penalty −50/−100/−200 and the skip followed by `\vskip\z@skip` (the
skip is a `\vspace`, so a second `\..break` sees no last skip and adds its own); a larger
last skip leaves both out. `\goodbreak` is `\par\penalty-500`, `\filbreak`
`\par\vfil\penalty-200\vfilneg`. `\addpenalty` after a skip moves the depth of the last
line, at most `\maxdepth` (the class module's, else `.5\topskip`), below the penalty.

**§6.4 Fonts.** Phase 1 uses TFM metrics with Type 1 embedding (CM, Latin Modern,
cm-super, the standard 35 via the PSNFSS map entries), embedded as §8.2 says. Phase 2 adds OpenType via `fontspec`. TFM files are validated with the checks of
TeX's `read_font_info` (§560–§575) and scaled with TeX's `store_scaled` arithmetic; a
malformed TFM is an error, never a crash. Fonts are found with kpathsea rules.
Normative details (P5b, `crates/folio-layout/src/vf.rs`, `crates/folio-pdf/src/{fonts,content}.rs`):
- **Virtual fonts.** When a TFM `<name>` is loaded, `<name>.vf` is looked up (kpathsea
  format `vf`); if it exists the font is virtual, as in pdfTeX (a VF takes precedence over
  a map entry). Layout uses only the virtual font's own TFM (widths, lig/kern program,
  parameters), so line breaking does not depend on the VF. The VF is parsed when the font
  is loaded (pdfTeX's `do_vf`): preamble (id 202), `fnt_def1..4` (local fonts at
  `store_scaled(s, size)`), `short_char`/`long_char` packets. Packet commands `set_char`,
  `set1..4`, `put1..4`, `set_rule`, `put_rule`, `right`, `w`, `x`, `down`, `y`, `z`
  (with their registers), `push`/`pop`, `fnt_num`/`fnt1..4` and `xxx1..4` are decoded
  into a linear list of operations; the `w`/`x`/`y`/`z` registers and the current local
  font are resolved at load time (they are lexically determined, since `pop` restores
  them). Dimensions are fix_words scaled with `store_scaled` by the size of the virtual
  font. Local fonts are loaded into the font store (recursively, at most 10 levels deep).
  A malformed VF (bad preamble, unbalanced `push`/`pop`, an undefined local font, a
  truncated packet, a dimension outside ±16) makes the font non-virtual, with a warning;
  it never panics.
- **Expansion happens at ship-out** (as pdfTeX's `do_vf_packet`): the PDF writer replaces
  a glyph of a virtual font by its packet, placing glyphs of the local fonts and rules at
  the packet's positions relative to the glyph's reference point; `set` commands advance
  by the local font's TFM width, and the whole virtual character advances by its own TFM
  width. A character without a packet is dropped (pdfTeX's "missing character").
  `xxx` specials in packets are ignored. Only real (non-virtual) fonts become PDF fonts;
  e.g. T1 Times (`ptmr8t`) becomes `ptmr8r` (`NimbusRomNo9L-Regu`, re-encoded with
  `8r.enc` per `pdftex.map`), and OT1 Times (`ptmr7t`) likewise.
- **Embedding** (§8.2): map entries from `pdftex.map`, `.enc` re-encoding (`/Encoding`
  with `/Differences`), Type 1 subsets with `/Widths` from the TFM of the real font. A
  font without a map entry is a **bitmap font**: it is embedded as Type 3 from the PK file
  at `\pdfpkresolution` 600 dpi (e.g. `bbm10`), and the text pen advances by the font's
  Type 3 widths. A font with neither map entry nor PK file is an error naming the font.

**§6.5 Math layout** follows TeX's Appendix G rules (TeXbook ch. 17–18 and App. G), using
the font parameters (`\fontdimen` of the symbol and extension fonts). This is a
specification we adopt verbatim, because it is well defined. Normative details:
- The algorithm is `mlist_to_hlist`, TeX: The Program §719–§767, with eTeX's `\middle`:
  `clean_box` with the trivial-box simplification, `fetch`, `make_ord` (lig/kern
  between adjacent characters of one family), `make_op` (display successors, italic
  correction, axis centering, limits per §750–§751), `make_scripts` (`sup1`–`sup3`,
  `sub1`, `sub2`, `sup_drop`, `sub_drop`, `\scriptspace`, the 4θ gap rule),
  `make_fraction` (`num1`–`num3`, `denom1`/`denom2`, `delim1`/`delim2`, clearances 3θ/7θ
  or θ/3θ), `make_radical` (clearance θ+|x|/4 in display, θ+θ/4 otherwise), `make_over`,
  `make_under`, `make_vcenter`, `make_math_accent` (skew from the `\skewchar` kern,
  successor accents up to the nucleus width), `var_delimiter` (variants through the
  charlists of the small then the large family, scriptscript to text size, extensible
  recipes built bottom up), `make_left_right` with `\delimiterfactor` 901 and
  `\delimitershortfall` 5pt, and the second pass with TeX's 8×8 spacing table
  (`\thinmuskip` 3mu, `\medmuskip` 4mu plus 2mu minus 4mu, `\thickmuskip` 5mu plus 5mu,
  conditional entries only below script style), `\binoppenalty` 700 and `\relpenalty`
  500 in paragraph math. Arithmetic is TeX's: `half`, `x_over_n`, `xn_over_d`,
  `nx_plus_y` and `math_glue`'s mu conversion with `\mu` = `math_quad`/18.
- Families are LaTeX's: `operators` (cmr), `letters` (cmmi, `\skewchar` 127), `symbols`
  (cmsy, `\skewchar` 48), `largesymbols` (cmex: `sfixed*cmex10`, or cmex7–10 by size when
  amsfonts or amsmath is loaded: amsmath declares the scaled shape too), `AMSa`/`AMSb` (msam/msbm), and the alphabets cmbx, cmti, cmss,
  cmtt, eufm, cmmib/cmbsy (bold math). Text/script/scriptscript sizes are
  `\DeclareMathSizes` (10/7/5pt for `10pt`, 10.95/8/6pt for `11pt`, 12/8/6pt for `12pt`),
  and each family's TFM per size is taken from its `.fd` file.
- **Math font packages.** A document that loads `newtxmath` (with `newtxtext`, alone, or
  with its `libertine` option), `newpxmath` (with `newpxtext` or alone), `mathptmx`,
  `mathpazo`, `txfonts`, `pxfonts`, `libertinust1math` or `kpfonts`, or the class `acmart`
  or `aamas` (libertine, zi4, `newtxmath[libertine]`), is set with that package's *math font
  setup* (`folio-math/src/setup.rs`, chosen in `folio-doc/src/math.rs::math_setup` in that
  order of precedence): the state pdflatex has after the package's `.sty` ran,
  probed by `folio-math/tools/gen_mathfonts.py` (after `amsmath`, `amssymb`, as papers
  load them) into `folio-math/data/mathfonts/<setup>.txt`. It holds the symbol fonts of the
  normal and bold math versions (`\DeclareSymbolFont`, `\SetSymbolFont`), the math
  alphabets (`\DeclareMathAlphabet`, `\SetMathAlphabet`, `\DeclareSymbolFontAlphabet`;
  an alphabet defined as another, mathpazo's `\mathbb` = `\PazoBB`, is followed), the
  TFM and `at` size of every family at every math size (the package's
  `\DeclareMathSizes`, newtxmath's 10/7.3/5.5pt, and its `.fd` size functions, including
  virtual fonts), each font's `\skewchar`, the `\fontdimen` parameters of the family 2
  and 3 fonts (which replace the TFM's), `\mathcode` and `\delcode` of every character,
  the math parameters (`\thinmuskip`.. as mathptmx sets them, `\scriptspace`,
  `\nulldelimiterspace`, `\delimiterfactor`, `\delimitershortfall`) and the meaning of
  every math symbol command (`\DeclareMathSymbol`/`\DeclareMathDelimiter`/
  `\DeclareMathAccent`/`\DeclareMathRadical` remaps; a command that reaches a symbol
  through amsmath's wrappers, `\sum` = `\DOTSI\sumop\slimits@`, keeps its limits
  convention). TeX's family numbers are mapped to folio's logical families (`operators`,
  `letters`, `symbols`, `largesymbols`, `AMSa`, `AMSb` keep 0–5). A package's own
  definition of a command wins over the math builder's composite one (newtxmath's `\neq`,
  `\iint`, `\widehat` are single glyphs); `\boldsymbol`/`\bm` use the bold version's
  families; `\big`'s `\big@size` is measured on the `(` of `\mathcode`\(` (amsmath's
  `\Mathstrutbox@`). Package macros that differ from the kernel's are read from the probe:
  `\joinrel`'s kern (newtxmath −2.5mu), amsmath's `\r@@t` kerns and raise (txfonts' 6mu,
  .68, −9mu), txfonts' `\mkern3mu` before `\sqrt`, mathpazo's `\hbar` kerns, PSNFSS's
  `\hbar` (a lowered `\rlap` of `\char22`), libertinust1math's one-glyph `\cdots`/
  `\mathellipsis`. Package options other than newtxmath's `libertine` are not modelled
  (D-190). When a setup's fonts cannot be loaded (a data tree without them, or a virtual
  font whose local fonts are missing) the math is set in Computer Modern with a warning.
- Leaders inside math (arrow fills, `\overbrace`) are expanded into the boxes and rules
  that `hlist_out` would place (§626–§628), since the layout IR has no leaders (D-017).
- Validation: `crates/folio-math/tests/oracle.rs` compares glyph and rule positions and
  box sizes with pdflatex's `\showbox` output (stored, so the test needs no TeX). On its
  203 formulas (10/11/12pt; every construct above, and every formula of the corpus
  outside the plain-TeX, expl3, tikz and stress documents) all 203 match to the scaled
  point. On its 29 displays (`equation` with numbers, `\tag`, squeezing and own-line
  numbers, `split`, `cases`, matrices; `align`, `align*`, `flalign`, `alignat`, `gather`,
  `multline` with tags moved to their own line; the corpus's amsmath displays) all 29
  match exactly. On the math font packages (`tests/oracle/setups.txt`: 53 formulas ×
  14 runs: newtx at 10/11/12pt, newtxmath, acmart at 9pt, newtx-libertine, mathptmx,
  mathpazo, newpx, newpxmath, txfonts, pxfonts, libertinust1math, kpfonts; pdflatex
  with the setup's probe preamble) all 742 match within ±2sp. The test fails if any
  agreement drops below 100%. Not covered:
  `fleqn`, `leqno` in `align` (tags are placed at the left margin without amsmath's
  own-line shifting), `\intertext` paragraphs (typeset by the document layer).

**§6.6 Colour.** Colour is a stack, as pdfTeX's colour stack 0 that xcolor's pdftex driver
uses. The layout IR carries it as whatsits (`folio_layout`):
- `Whatsit::Color(ColorOp)` with `ColorOp::Push(Color)`, `ColorOp::Pop` and
  `ColorOp::Set(Color)` (replace the top; on an empty stack it pushes).
- `Color` is `Gray(g)`, `Rgb(r, g, b)` or `Cmyk(c, m, y, k)`; components are 16.16 fixed point
  in `0..=65536` (the precision of xcolor's `\dimen` arithmetic). `Color::BLACK` is `Gray(0)`,
  the colour when the stack is empty.
- Colour whatsits are ordinary whatsits for layout: zero size, not breakpoints, kept at line
  and page breaks (they are non-discardable), migrating with the material around them.
- The document layer emits a balanced `Push … Pop` around coloured material (`\color` pushes and
  its group end pops, `\textcolor{c}{x}` is `Push x Pop`). A coloured background (`\colorbox`,
  table cells, tcolorbox) is `Push(bg)`, a rule of the box's size, `Pop`, then a kern back and the
  content, so the rule paints underneath.
- Pages are written in order with one stack for the whole document, so material continues in
  its colour after a line or page break. Each page starts from the PDF default (black) and the
  writer reinstates the current colour before the first painting operation. The head and foot
  are set in `\normalcolor` (black) as LaTeX's `\@outputpage` does, float bodies as
  `\@xfloat` does and footnotes as `\@makecol` does.
- The writer emits colour operators lazily, immediately before a glyph or rule is painted when
  the content stream's colour differs from the top of the stack: `g G`, `rg RG` or `k K` (fill
  and stroke together, as xcolor does), each component printed as TeX's `print_scaled`
  (`\strip@pt`). `Whatsit::Save`/`Restore` (`q`/`Q`) save and restore the stream's colour but
  not the stack, so the colour is still correct after a `Q`.

---

## §7 Resolution (multi-pass, internal)

Cross-references, citations, TOC, LOF/LOT, `\pageref`, `lastpage` and `\settowidth`
depend on layout. Folio iterates *expand → layout* until all resolved values are stable.
If there is no fixpoint after **5 iterations**, it emits a warning naming the
oscillating labels and keeps the last iteration. It MAY write a `.aux` for tool
compatibility, but it never reads one to decide its output, so stale-aux bugs can't
happen (D-005).
Details (P3, `crates/folio-doc/src/resolve.rs`): counter values, labels and the TOC/LOF/LOT
entries are final after the document builder (§5.4, §5.5), so the fixpoint is over page
numbers only. Iteration 1 lays out with no page values (`??` for `\pageref`, an empty TOC
page column); each iteration records the page of every anchor (labels, headings,
captions, index entries, `LastPage`) and the next one uses them. The values are stable
when the anchor → page map equals the previous one; typical documents converge in 2
iterations, documents whose TOC changes the page count in 3. An iteration records which
previous page values it read; when its own values agree with them on every key it read,
the next iteration would read the same values and repeat it exactly, so it is counted but
not run (a document that prints no page value, or whose last change is to a page nothing
prints, is laid out once less; the output is the same). The page numbers of the contents
lists (TOC/LOF/LOT) are no such reads: they sit in boxes of `\@pnumwidth`, which no
number changes, so they are typeset after pagination with the page values of the same
layout (ADR-0018); a document whose only page values are its contents lists is laid out
once.

*Incremental re-layout* (ADR-0019). An iteration lays out the same document tree as the
previous one with other page values, and it reads them in few places (`\pageref`, page
lists, the index, the side of a `\marginpar[left]{right}`). The layout is a function of
the tree and of the values it reads, so it repeats the previous iteration up to the first
node of the body (`Document::body`) whose reads changed, and where its state after such
a node equals the previous iteration's at the same node, up to the next such node. An
iteration therefore records, at boundaries between body nodes (the first iteration about
every 1/64 of the body, then right before each node that read a page value and at the
three paragraph ends after it), a *checkpoint*: a copy of the typesetting state (the
group stack, the contexts, fonts and images, counters and the other fields of the
engine), the main vertical list's tail from its last line, the lengths of the tables
that grow as the body is set (diagnostics, markers, floats, links, reads) and a 128-bit
hash of everything that the following nodes can read. The next iteration starts from the
last checkpoint before the first changed node, with the previous list and tables up to
it; after a changed node, at each boundary with a previous checkpoint, it compares the
hashes and, when they agree, takes the previous material up to the last checkpoint before
the next changed node and goes on from there. The pages are built again from the whole
list. The main vertical list changes only at its end (`\addvspace`, `\addpenalty`, the
leaders of a contents line reach back at most to its last line, which stays), so the list
before a checkpoint's last line is final. The output is the same as when every iteration
is laid out from the start (`FOLIO_DBG_NO_RELAYOUT=1` does that,
`FOLIO_DBG_RELAYOUT_CHECK=1` lays each incremental iteration out a second time and reports
whether they agree). A document whose body prints no page value records nothing. An
incremental iteration keeps no copy of its list for a next one when it can tell that its
pages give the values it read: the parts it set itself are, item by item, as tall as the
previous iteration's (same box heights, depths and shifts, same anchors, page markers and
inserts in them) up to a first difference, and no anchor whose page it read, no float
holding one and no `LastPage` read comes at or after it. (A wrong guess would only cost
the next iteration a layout from the start.)

pdflatex's output after a
fixed number of runs may be unconverged (e.g. a TOC filled with the previous run's page
numbers); folio prints the converged values (D-005). A native index replaces makeindex:
`\index{sort@display!sub|encap}` entries are sorted case-insensitively, grouped by initial
letter (`\indexspace`), merged per page, with `|textbf`/`|textit` encaps and
`|see{..}`/`|seealso{..}` (the characters `@`, `!`, `|` and `"` are the `actual`, `level`,
`encap` and `quote` of the document's `<jobname>.ist` when there is one, as the makeindex
run of the document's build reads it, D-084), and `\printindex` sets them as makeindex's default style writes
`theindex`: `\twocolumn[\@makeschapterhead{\indexname}]` (book, report; `\section*` in
article), `\parskip 0pt plus .3pt`, `\parindent 0pt`, `\hangindent 40pt`, subitems 20pt
in, then `\onecolumn` (a `\clearpage` in a two-column document). The columns keep the
class's `\columnsep`: theindex's `\columnsep 35pt` comes after `\twocolumn` has set
`\columnwidth`, and `\@outputdblcol` only puts `\hfil` between the columns. With
hyperref the page numbers are links (§8). imakeidx's and memoir's named indexes (`\makeindex[..]`, `\index[name]{..}`,
`\printindex[name]`) all go to this one index.

### §7.1 Bibliography (BibTeX)

The bibliography is computed in-process by `folio-bib`, an exact port of BibTeX 0.99d
(TeX Live's `bibtex`, with its 8-bit character classes and capacities). Folio never runs
`bibtex` and never reads a `.aux` or `.bbl` from disk to decide its output (D-005).
biblatex (D-211): the first `\printbibliography` is replaced by the entries of the
document's biblatex `<jobname>.bbl` (biber's output, as arXiv sources ship it), set as a
`thebibliography` in the layout of biblatex's `standard` style (items `\itemsep` apart, `\bibparsep` 0pt): names given–family (or
initials with `giveninits`), `A, B, and C`, cut to `minbibnames` + "et al." beyond
`maxbibnames` (3); article titles in quotes, book and journal titles in italics; volume.number
(year), `pp.` ranges; `doi`, `url`, `isbn`, `eprint` unless switched off; numeric labels
in the `.bbl`'s order, `labelalpha` with the alphabetic styles. Without a biblatex `.bbl`
the bibliography is left out (W0712). Style customisation (`\DeclareFieldFormat`,
`\renewbibmacro`, ...) is ignored.

- **Commands.** `\bibliographystyle{s}` names the style (`s.bst`, found with kpathsea's
  `BSTINPUTS`); BibTeX reads the *first* one (a later `\bibstyle` in the `.aux` is
  its error), while natbib's punctuation comes from the *last* (every `\bibstyle` of the
  `.aux` runs `\bibstyle@<s>`); a style package that calls `\bibliographystyle` in
  the preamble (`acl.sty`) therefore fixes the `.bst` for a document that names another
  one later. A style that redefines `\thebibliography` with a size selection (the first
  size command of its begin code, `\ifx` operands skipped; `\fontsize{a}{b}`; or a macro
  defined as LaTeX 2.09's `\@setsize\x{skip}\ypt\@ypt`, acl.sty's `\@normalsize`: 10pt
  on 11pt) sets the bibliography in that size, and its `\vskip`s before the heading
  (`\parskip`, `\baselineskip` — the body's before the size selection, the new size's
  after — or a length) count, a negative last one taken back by the heading's
  `\addvspace` (acl.sty leaves one body `\baselineskip` above `References`). `\bibliography{a,b}` names the
  databases (`a.bib`, `b.bib`, `BIBINPUTS`, current directory first) in order and marks
  where `thebibliography` is typeset. Without `\bibliographystyle` there is no generated
  bibliography (error); a missing style or database file is an error and that file is
  skipped.
- **Cite keys** are collected from the expanded document in source order: every key of
  `\cite`, `\nocite` and the natbib/cleveref citation commands, whether or not the
  citation is typeset (a key inside a `\nocite` in a float counts once, where it
  appears). `\nocite{*}` includes every database entry. Repeated keys are recorded once;
  keys that differ only in case are an error (`E0704`), as in BibTeX.
  Citations inside the `.bbl` text itself are not collected.
- **When.** The cite-key list does not depend on layout, so the `.bbl` text is computed
  once, after the first expansion and before the first layout pass of the fixpoint, and
  is not recomputed by later iterations. Its `\bibitem` labels then take part in the
  fixpoint like `\label`s (citations resolve to the labels; page-dependent content in
  entries iterates normally).
- **Speculation.** So that a document is usually read and built once, the request is
  first read from the source text (after package splicing) as written: the literal keys
  of the citation commands in order (not in the bodies of `\def`/`\newcommand`-like
  definitions, comments or verbatim text), the first literal `\bibliographystyle` of the
  document text (else of executed package code; else the class's default style), and
  the last literal `\bibliography{..}` outside package code. Its `.bbl` is computed and
  spliced in right after that `\bibliography`, which then records the request and adds
  nothing to the document. The build *confirms* the guess when its request has that
  `\bibliography`, the same databases and style in effect, and names the same keys in
  the same order of first use, no two of them equal but for case (so BibTeX's output is
  the same). When only the keys differ, the build is repeated once with the keys it
  cited; when anything else differs, or the text cannot be read so (a key, style or
  database given by a macro, biblatex's `\printbibliography`, a `\bibliography` in
  package code), the document is read again without the guess and handled as below. A
  confirmed bibliography is the one computed from the keys the document cites outside
  it, as without speculation; only the number of builds differs. A speculative reading
  whose `.bbl` holds a construct outside folio's language (§9.3) is discarded under
  `--fallback=auto`, so the `.bbl` never decides the fallback.
- **Semantics.** The style is interpreted exactly as BibTeX does: `.bib` parsing (white
  space compression, `#` concatenation, `@string` macros including the style's `MACRO`s,
  `crossref` inheritance with `min_crossrefs` = 2, error recovery that resumes at the
  next `@`), all `.bst` commands and built-ins, sorting by `sort.key$` with ties in
  citation order, and the 79-column line breaking of `write$`. The resulting text is
  byte-identical to `bibtex`'s `.bbl` (conformance target: every case of
  `crates/folio-bib/tests/oracle` and every installed style on `xampl.bib`).
- **Typesetting.** The `.bbl` text is then parsed (as TeX source) where
  `\bibliography` stood, giving the `thebibliography` environment; `folio-bib`'s
  `.bbl` reader exposes its `\bibitem[label]{key}` items and natbib's
  `Short(Year)Long` labels to the document layer.
- **Errors.** Database and style problems are diagnostics (`E07xx`/`W07xx`) with
  BibTeX's wording; they never stop compilation. A runaway style is stopped after a
  fixed number of execution steps or nesting levels, or when it leaves as many strings
  on the stack as BibTeX's `max_strings` (200000) (`E0712`); the text written up to
  that point is kept. Undefined cite keys warn (`W0704`) and their citations render as
  `[?]` (resolution follows the reference rules of this section).
- **Wiring** (P5e, `crates/folio-doc/src/{bib.rs,build/bib.rs,typeset/bib.rs}`). The
  document is built once to collect the request (keys, style, databases and the byte
  range of `\bibliography`); `folio_doc::bib::prepare` runs the style and the source is
  built again with the `.bbl` text in place of the `\bibliography` command (style and
  databases are looked up in the document directories of §5.8, then through kpathsea;
  a confirmed speculation, above, makes the second build unnecessary). Before
  parsing, the styles' `\expandafter\ifx\csname urlstyle\endcsname ..\fi` setup (§9.3)
  is dropped and `\penalty0` becomes `\allowbreak`. `\doi{id}` is built in, with a
  verbatim argument like `\url`'s: natbib's `doi: \Url` in roman, linked to
  `https://doi.org/id` when the `doi` package is loaded.
  `thebibliography` splits its body at `\bibitem`; an item's label is its number, or
  natbib's `Short(Year)Long` split at the first `(` and the following `)`. The list is
  LaTeX's (`\section*{\refname}`, labels `[n]` right-aligned (`\@mklab`) in a box of
  the width of `\@biblabel` of `thebibliography`'s argument (`{99}`: digits are
  proportional in some fonts, so not the widest label's), a wider label in its own box,
  plus `\labelsep`, `\itemsep` + `\parsep` of `\@listi` between items in the standard
  classes) or natbib's (`\bibhang` 1em hanging indentation, or the `\leftmargin` of a
  style's redefined `\thebibliography`, `\setlength{\leftmargin}{x}` or `\leftmargin x`,
  evaluated before the list resets `\parindent`: acl.sty's `\parindent`, 0pt under
  parskip.sty; `\bibsep` =
  `\itemsep` + `\parsep` of `\@listi`, or the document's `\setlength{\bibsep}{..}`,
  `\sloppy`); `\@listi` is the one in effect (a class module's, acmart's 0pt, or the
  preamble's), not the size table's; both have `\sfcode\`.` 1000 (no
  sentence space after an initial). Right after its heading the list's first `\item` is
  `\@nbitem` (`\addvspace{\@outerparskip − \parskip}` with the list's `\parskip` =
  `\parsep`, natbib's 0pt), not `\@topsep`; each later item is `\addpenalty{-51}`
  (`\@itempenalty`) and its skip, so pages prefer to break between entries; the kernel's
  list ends with `\addvspace\@topsepadd` (`\topsep` + `\partopsep`), natbib's
  `\bibcleanup` (`\vskip-\lastskip`) takes that back.
- **Citation formats.** Without natbib, `\cite{a,b}[n]` is `[1, 2, n]`. natbib's
  options are processed in its declaration order (`numbers`, `super`, `authoryear`,
  `round`, `square`, `angle`, `curly`, `comma`, `semicolon`); unless one of them selects
  `nobibstyle`, `\bibliographystyle{plain|abbrv|alpha|unsrt}` gives `[`,`]`,`,`
  numerical and `{plain,abbrv,unsrt}nat` gives `[`,`]`,`,` author–year
  (`\bibstyle@..`). Any `\setcitestyle{keys}` or `\bibpunct{o}{c}{sep}{mode}{ay}{yy}`
  call also turns the `\bibstyle` punctuation off (natbib's `\NAT@@setcites` gobbles
  `\bibstyle`), and its keys apply in order after the options: `round`, `square`,
  `angle`, `curly`, `semicolon`, `comma`, `authoryear`, `numbers`, `super`,
  `open=`, `close=`, `citesep=`, `aysep=`, `yysep=` (and acmart's `sort`, `compress`,
  `sort&compress`); ICLR's and ICML's styles set `round` this way.
  If a `\bibitem` has no author–year label, citations are numerical.
  Author–year: `\citet` is `Short (Year[, post])`, `\citep` is
  `(pre Short, Year; Short, Year[, post])` with the years of consecutive citations of
  one author merged (`Knuth, 1984, 1986`), `\citealt`/`\citealp` drop the parentheses,
  `\citeauthor`/`\citeyear`/`\citeyearpar`, starred forms use the long author list,
  capitalised forms capitalise the first letter; `\cite` is `\citet` (author–year) or
  `\citep` (numerical). Numerical: `[1, 2]`, `\citet` is `Short [n]`, `sort` and
  `compress` order the numbers and write runs of three or more as `1–3`, `super`
  raises them. An undefined key prints a bold `?` (`W0305`). With `cite.sty` (and no
  natbib) the numbers are sorted and runs of three or more compressed (`nosort`,
  `nocompress`), separated by `,` and a thin space (`\citepunct`: `.13em plus .1em minus
  .1em`; `space`: an interword space, `nospace`: none); `\citen`/`\citeonline` give the
  numbers without brackets; `super` raises them. When the style or every database of `\bibliography` is
  missing and the document has its own `<jobname>.bbl` (as arXiv sources do), that file is
  used.

---

## §8 Output

PDF 1.5+ with object streams, compressed. It includes fonts (subset), images
(PNG, JPEG and PDF pages), links and bookmarks (hyperref), document info, and
PDF/A later. Output is deterministic: `SOURCE_DATE_EPOCH` is honoured, and there are no
timestamps unless requested. Normative details:
- Structure: header `%PDF-1.5`, indirect objects, non-stream objects packed into object
  streams of at most 100 objects, a cross-reference stream (`/W [1 4 2]`), zlib-format
  Flate compression (`miniz_oxide`, level 9 by default; level 0 disables compression and
  object streams). An object stream holds at most 100 objects (as pdfTeX's) and at most
  64 KiB of object data (unless it holds one object), so that they are compressed in
  parallel; the cross-reference stream's rows are PNG-Up-predicted (`/Predictor 12`,
  `/Columns 7`), which makes them mostly zeros (smaller, and ten times faster to
  compress). A stream of at least 512 KiB is compressed in strips of 256 KiB on worker
  threads, joined as an image's strips are (below). The compressed bytes differ from
  pdfTeX's zlib; the content does not.
- `/ID` is an MD5 digest of the objects' content (numbers and bodies in number order; a
  body over 64 KiB enters as the MD5s of its 64 KiB pieces, computed in parallel), so
  identical input gives identical bytes.
  `/CreationDate`/`/ModDate` are written only when a date is given; `SOURCE_DATE_EPOCH`
  (seconds, UTC) supplies it. The writer itself reads no environment.
- Pages are traversed as TeX's `hlist_out`/`vlist_out` (§619–§640); glue is positioned by
  cumulative totals. Text is written with `Tm` per line and `TJ` arrays whose numbers are
  the difference, in 1/1000 em with one decimal, between TeX's position and the PDF pen
  (computed from the `/Widths` values actually written), so no drift accumulates.
  Coordinates are in bp with at most 4 decimals. The content streams of the pages are
  written on worker threads: a first pass goes through the pages in order and marks the
  characters of every font (a PDF font gets its object number at its first use, so the
  numbers follow the pages) and carries the colour stack from page to page; then each
  page is written alone from its colour stack. The output does not depend on the
  threads.
- Fonts are embedded as §8.2 says (map file `pdftex.map`, Type 1 subsets with subset
  tags, `/Widths`, font descriptors, and `ToUnicode` maps from `glyphtounicode.tex`).
  Virtual fonts are expanded at ship-out and fonts without a map entry are Type 3 fonts
  from PK files (§6.4).
- Images are referenced by `Image` nodes (an `ImageId` into the image store) and each file
  is written once, however often and under whatever name it is used. PNGs are written
  natively: gray, RGB and palette images without transparency are copied (the IDAT stream with
  `/DecodeParms << /Predictor 15 … >>`; pdfTeX also refuses the copy for `gAMA`, `sRGB`,
  `iCCP` and similar chunks, but writes the same pixels since it applies no gamma by
  default); a gray/RGB `tRNS` key is a `/Mask` colour-key array (IDAT still copied); palette
  images with `tRNS` keep the copied indices and get an `/SMask`; gray+alpha and RGBA images
  without a fully transparent pixel (not interlaced) are split from their *filtered* rows:
  every PNG filter predicts a byte from the same byte of the neighbouring pixels, so the
  colour and alpha bytes of a filtered row are the filtered colour and alpha rows, which
  are deflated again without being unfiltered (only the alpha bytes are unfiltered, to see
  whether the image is opaque or has a fully transparent pixel, and not even those for a
  row whose filtered bytes prove it opaque); the output is byte for byte that of the
  general path. Otherwise gray+alpha and RGBA images
  are inflated and unfiltered row by row and split into colour and alpha; a fully
  transparent pixel takes the colour of the pixel before it in the row (the pixel above for
  the leading ones; its colour is never seen, D-091); the rows are refiltered with each
  row's PNG filter and deflated as they go (miniz level 1; gray+alpha and RGBA images of
  at least 4 MB decoded: level 6 in a document with at most two of them, else level 2, a
  choice that depends on the document only), so no decoded bitmap is held, and a fully opaque alpha channel is dropped.
  The zlib checksum of a PNG's IDAT stream is not verified (its rows are checked by their
  length and filter types).
  The streams of an image of at least 4 MB are compressed in strips of 256 KiB of rows on
  up to twelve of the cores the other images leave free; strips are raw deflate blocks ended by a sync flush, joined into one zlib
  stream with the combined Adler-32, so the output does not depend on the number of
  threads. PNGs are encoded on worker threads, largest first, and written in image order
  (the output does not depend on scheduling). An interlaced PNG is inflated whole into a
  buffer of the passes' size, its seven Adam7 passes are put back into rows (for a large
  image passes 1–6, the even rows, and pass 7, the odd rows, on two threads), and it is then
  written as above (gray+alpha and RGBA rows are re-encoded directly with the Up filter;
  other interlaced images are recompressed and copied). 16-bit samples are kept (`/BitsPerComponent 16`). The resolution is the `pHYs`
  chunk's (pixels per metre × 0.0254, rounded), 72 dpi without one.
  A **JPEG** is copied as a `/DCTDecode` stream; its size, components (1 gray, 3 RGB,
  4 CMYK) and precision come from the start-of-frame marker, its resolution from the JFIF
  `APP0` density (dots per cm × 2.54), and a CMYK image with an Adobe `APP14` marker gets
  `/Decode [1 0 1 0 1 0 1 0]`. Only 8-bit JPEGs are accepted.
  A **PDF page** becomes a Form `XObject` (ISO 32000-1 §8.10): `/BBox` is the chosen page
  box (`/CropBox` by default, clipped to the `/MediaBox`; bleed, trim and art boxes default
  to the crop box) and `/Matrix` moves its lower-left corner to the origin and applies the
  page's `/Rotate`; its natural size is the box's (rotated) size, which the layout reads
  without the page's content. The page's content stream
  is copied with its filters (several streams are decoded and joined; joined or unfiltered
  content is deflated at level 4, which compresses plotting programs' path operators
  within a few per cent of level 9 several times faster), and its
  `/Resources` (fonts, images, patterns, graphics states, ...) and `/Group` are copied deep
  with new object numbers, once per included file; references to pages are dropped. The
  reader handles cross-reference tables and streams, object streams, the Flate, LZW,
  ASCIIHex, ASCII85 and RunLength filters and PNG/TIFF predictors, and rebuilds a damaged
  cross-reference by scanning for objects; encrypted files are rejected. JBIG2 files are
  rejected with a diagnostic (convert them to PNG or PDF). The included files are read
  once (the layout keeps the bytes it read the size from), and parsed, and their pages'
  contents deflated, one file per worker thread when the PDF is written; their errors are
  reported in image order. A form is placed with
  `w/width 0 0 h/height x y cm` (six decimals), other images as the unit square.
- `Save`/`Restore` whatsits are `q`/`Q`; `SetMatrix{a,b,c,d}` at the current point
  (x, y) is `1 0 0 1 x y cm a b c d 0 0 cm 1 0 0 1 −x −y cm` (pdfTeX's
  `\pdfsetmatrix`), with the entries printed with at most 5 decimals. Text objects are
  closed before each of them.
- Links: `LinkStart{target}`…`LinkEnd` whatsits give a `/Link` annotation for each line
  the link occupies, as pdfTeX breaks links: when the hlist in which a link started ends
  with the link still open, that line's rectangle runs to the box's right edge and the link
  continues at the left edge of the next hlist at the same nesting depth. Each rectangle
  has the height and depth of its line and grows by `\pdflinkmargin` (1pt).
  `LinkTarget::Uri` is a `/URI` action; `LinkTarget::Dest(name)` is a `/GoTo` to the
  *named destination* of the anchor whatsit `Dest{name}`, and no annotation is written when
  the anchor does not exist. Every anchor is a named destination: the catalog's
  `/Names << /Dests >>` name tree maps it to `[page /XYZ x y null]` at the top of the
  anchor's line (the first anchor of a name wins). Anchors are named as hyperref names
  them where the counter is known: the anchor of a labelled counter is `<counter>.<value>`
  (`section.2`, `subsection.3.1`, `figure.1`, `table.2`, `equation.4`), footnotes
  `Hfootnote.<n>`, citations `cite.<key>`; other anchors keep folio's names (D-029). With
  hyperref the document layer links `\ref`-like references to the anchor of the counter
  the label refers to (the heading, the caption, the theorem head; `L:key`, the label's own
  position, in the first layout iteration or when no counter was stepped), each name, year
  or number of a citation to `cite.key` separately (natbib's links), and footnote marks to
  their text; with the caption package a float's anchors are also placed at the float's top
  (hypcap), which is where its links go. The
  border is hyperref's default (`/Border [0 0 1]`, `/C` red for internal links, green for
  citations, cyan for URIs) unless `colorlinks`, `hidelinks` or `pdfborder={0 0 0}`;
  `colorlinks` instead colours the link text with `linkcolor`/`citecolor`/`urlcolor` (red,
  green, magenta). `ocgcolorlinks` (a hyperref option, or ocgx2's) colours the text on
  screen and not in print through optional content; folio sets the screen version, as
  `colorlinks`. acmart sets `colorlinks` in `ACMPurple`/`ACMDarkBlue` with its `screen`
  option and `hidelinks` without it. With `hyperindex` (hyperref's default) each page
  number of the index is an internal link (`\hyperpage`), coloured as one. In the lists
  of contents the number and title of an entry link to its heading (`linktoc=section`,
  the default); `linktocpage` or `linktoc=page` link the page number instead,
  `linktoc=all` both, `linktoc=none` neither. Bookmarks
  are outline entries with page destinations.
- `/ID` uses a block-wise MD5; it is the RFC 1321 digest.

### §8.1 Data files
Folio reads TeX data files: TFM and VF metrics, Type 1 fonts, `.enc` and `.map` files, PK
fonts, `.fd` font definitions, hyphenation patterns, BibTeX styles and databases,
`glyphtounicode.tex`, microtype's `.cfg` files and the `.sty`/`.cls` files it executes
(§5.8). Every lookup follows kpathsea's rules (formats, suffixes, `ls-R`, the current
directory first) in an ordered list of **trees** (ADR-0010, `crates/folio-data`):
1. the **folio data tree**, a texmf tree with an `ls-R` index and a `FOLIO-DATA` marker
   at its root (`/usr/share/folio/texmf` in the `folio` package). It is searched with a
   built-in kpathsea configuration (`!!` paths into the tree): no `texmf.cnf` is read, so
   it works on a system without TeX Live. Add-on trees installed next to it (siblings
   named `texmf-*` that are data trees, e.g. `texmf-extra` of `folio-fonts-extra`) follow
   it;
2. the **pack cache**: the on-demand *data packs* (ADR-0013) already in the cache, looked
   up through the pinned *pack index* (below);
3. the **system tree**: an installed TeX Live, as a fallback for the long tail. It is
   skipped with `--no-system-texmf` or `FOLIO_SYSTEM_TEXMF=never`, and when no TeX
   installation is found;
4. **fetch on demand** (the CLI only): a file that only an uncached pack has is a *pack
   miss*; the CLI fetches the missing packs and compiles again (below).

**The search rules** (folio's own implementation of the documented kpathsea behaviour,
`crates/folio-data`; no kpathsea code or library is used):
- *Configuration.* A tree is a set of `texmf.cnf`-style variables. The bundle's are built
  in (`bundle_cnf_lines`). The system tree reads every `texmf.cnf` on `$TEXMFCNF`, else in
  `/etc/texmf/web2c`, `/usr/local/share/texmf/web2c`, `/usr/share/texmf/web2c`,
  `/usr/share/texlive/texmf-dist/web2c` and the TeX Live layout around the `kpsewhich`
  or `pdftex` on `PATH` (`<bin>/../../texmf-dist/web2c`, `<bin>/../../../texmf-dist/web2c`,
  with `SELFAUTOLOC`, `SELFAUTODIR`, `SELFAUTOPARENT` and `SELFAUTOGRANDPARENT` set from that
  binary; `/usr/bin` otherwise). Lines are `VAR[.progname] [=] value`, `%`/`#` comment lines
  and `\`-continued lines; the first definition of a variable wins, a `VAR.progname`
  definition beats `VAR`. If no `texmf.cnf` is found but `kpsewhich` is on `PATH`, the
  root list comes from one `kpsewhich -var-value=TEXMF` call (made lazily, at the first
  lookup that reaches the system tree) and the per-format paths are the built-in defaults
  below; with neither, the roots are `$TEXMFHOME` (else `~/texmf`), `/usr/local/share/texmf`,
  `/var/lib/texmf`, `/usr/share/texmf` and `/usr/share/texlive/texmf-dist`.
- *Variables.* `$VAR` and `${VAR}` expand to the environment variable (`VAR_progname`,
  then `VAR`), else the configuration value; `~` at the start of an element is `$HOME`;
  `{a,b}` is brace expansion. In a value from the environment an empty element (a leading,
  trailing or doubled `:`) is replaced by the configuration value (kpathsea's "extra
  colon").
- *Formats.* Each format has its path variables, tried in order, and its suffixes:
  `tfm` (`TFMFONTS`, `TEXFONTS`; `.tfm`), `vf` (`VFFONTS`, `TEXFONTS`; `.vf`), `type1`
  (`T1FONTS`, `T1INPUTS`, `TEXFONTS`, `TEXPSHEADERS`; `.pfb`, `.pfa`), `enc` (`ENCFONTS`,
  `TEXFONTS`; `.enc`), `map` (`TEXFONTMAPS`, `TEXFONTS`; `.map`), `misc` (`MISCFONTS`,
  `TEXFONTS`), `pk` (`<PREFIX>FONTS`, `PKFONTS`, `TEXPKS`, `GLYPHFONTS`, `TEXFONTS`),
  `truetype`/`opentype` (`TTFONTS`/`OPENTYPEFONTS`, `TEXFONTS`), `tex` (`TEXINPUTS`;
  `.tex`, with `.sty .cls .fd .aux .bbl .def .clo .ldf` as known suffixes), `bst`
  (`BSTINPUTS`; `.bst`) and `bib` (`BIBINPUTS`, `TEXBIB`; `.bib`). A name that ends in one
  of its format's suffixes is looked up as is. Otherwise a name that has a `.` in its last
  component is tried as is and then with the suffix appended; a name without one is tried
  with the suffix appended and then as is.
- *Paths.* A path is a `:`-separated (or `;`-separated) list of elements. `dir//` searches
  `dir` and all its subdirectories; `!!dir` is searched only through an `ls-R` database. The
  databases are the `ls-R` files at the roots listed in `TEXMFDBS` (the bundle's root for a
  data tree). Elements are searched in order, each with every candidate name: an element
  below a database root is looked up in the database (in `ls-R` order); any other element
  is searched on disk (subdirectories depth first, in name order). If nothing is found,
  the elements below a database root that are not `!!` are searched on disk too. Absolute
  names and names starting with `./` or `../` are not searched: they are used if they exist.
  A name with a directory part (`a/b.sty`) matches files whose directory ends in that part.
- *PK fonts.* `<name>.<dpi>pk` is searched with the `pk` path, `$MAKETEX_MODE` defaulting to
  `ljfour` and `$MAKETEX_BASE_DPI` to 600 (pdfTeX's `kpse_init_prog("PDFTEX", 600, ...)`):
  first at `dpi`, then at every resolution within `dpi / 500 + 1`, then at the
  resolutions of `$TEXSIZES` (`:`-separated; none by default). When mktexpk is enabled (the
  CLI, system tree only, ADR-0005) and the `mktexpk` program is on `PATH`, a PK font that is
  still missing is made by `mktexpk --mfmode <mode> --bdpi <base> --mag <dpi>/<base> --dpi
  <dpi> <name>`, whose last line of output names the file.

A file is taken from the first tree that has it. The CLI finds the data tree as the first
of: `--data-dir DIR`; `$FOLIO_DATA`; `<exe>/../share/folio/texmf` (the canonical path of
the running binary, for relocatable installs); `/usr/share/folio/texmf`. An explicit
`--data-dir` or `$FOLIO_DATA` that is not a data tree is a fatal error; without a data
tree folio uses the system tree alone (the behaviour before data trees). Font maps add
up: `pdftex.map` comes from the first tree that has one, and when a font has no entry
there, the `pdftex.map` of every later tree is looked up and added (pdfTeX's
`\pdfmapfile{+...}`), except for a font that a data tree ships as PK bitmaps at the
resolution needed (it is a bitmap font, with no map entry in any tree). *Companion
files* are looked up in the data trees only when the file they belong to came from a
data tree: a font's VF when its TFM did, and microtype's `mt-<family>.cfg` when
`microtype.cfg` did (a data tree ships them together; a TFM from the system tree has
its VF searched in every tree).

*Laziness.* A tree's configuration and `ls-R` databases are read at the first lookup
that reaches it, so the system tree is read only when a lookup misses the data trees:
a document that the data trees satisfy reads no `texmf.cnf`, `ls-R` or `pdftex.map` of
TeX Live. An `ls-R` is indexed in one pass through a fixed-size buffer and keeps no
names, only a 40-bit hash of each name and its interned directory (a hash collision
only adds a candidate directory, which the existence check drops); a `.map` file is
indexed by the hash of its TFM names and its lines are read back from the file when
their font is used.

*Derived-data cache.* The indexes computed from large data files (an `ls-R` index, a
`.map` index, the `glyphtounicode.tex` table and compiled hyphenation patterns, as pdfTeX
keeps its patterns in its format) are kept between runs in `<cache root>/derived/` (the
cache root of the data packs: `$FOLIO_CACHE`, else `$XDG_CACHE_HOME/folio`, else
`~/.cache/folio`). An entry holds the index and the identity of the file it was computed
from (path, size, modification time, device and inode); a run uses it only while the
file has that identity and computes the index from the file otherwise, so the cache never
changes a result. Files under 16 KB are not cached; `FOLIO_DERIVED_CACHE=off` turns the
cache off; a cache that cannot be read or written is ignored.

The
process environment (`TEXINPUTS`, `TFMFONTS`, ...) overrides the paths of every tree, as
in kpathsea. mktexpk runs only in the system tree (ADR-0005). Fonts, encodings, map files,
PK fonts and BibTeX styles that no tree has are named, once per run, in warning `W0801`
with how to get them; packages and `\IfFileExists` probes may miss by design.
`--trace-files[=FILE]` (or `FOLIO_TRACE_FILES=FILE`) logs every lookup as a line
`trace<TAB>format<TAB>name<TAB>tree<TAB>path` (`-` for a miss; the tree is `bundle`, `pack` or `system`); `folio --version` and
`folio doctor` print the data tree and the fallback tree and engine in use.

**Data packs (ADR-0013).** A *pack* is a set of unmodified TeX Live run-time files (about
one TeX Live package; big font packages are split by font stem), identified by the
SHA-256 of its canonical tar. The *pack index* of an *index version* (immutable; one per
TeX Live snapshot) maps every packed file to its pack and gives each pack's hash, size,
licence and TeX Live origin; it also lists the TeX Live packages left out of the packs
(non-redistributable or unknown licences) with the reason. Each folio release pins one
index version and its SHA-256 (`folio --version`).
- *Lookup.* The pack tier follows the data tree's paths and rules (the format's path
  elements of `bundle_cnf_lines` without the current directory; a name with a directory
  part matches a directory's tail; among several files of one name, the first directory in
  byte order). It is read at the first lookup that misses the data trees. A file in a cached
  pack is found at `<cache>/packs/<sha256>/<texmf path>`. A file in a pack that is not
  cached is a pack miss only when the system tree does not have it either. A companion
  file (VF, `mt-<family>.cfg`) of a file from a pack is looked up in the data trees and the
  packs. `find_each` (map files) adds a cached pack's file after the data trees'. One
  generated pack holds a `pdftex.map` of every packed package's map files (as `updmap`
  writes it), found like the later trees' maps.
- *Index and cache.* The index of the version in use (`folio.lock`'s `index` line in the
  working directory, else the pinned one) is `$FOLIO_PACKS_INDEX`, else the cache's
  `index/<version>.fpi`, else the one shipped beside the data tree
  (`<share>/folio/packs/<version>.fpi`), else it is fetched when a lookup that no tree
  answers needs it. The cache is `$FOLIO_CACHE`, else `$XDG_CACHE_HOME/folio`, else
  `~/.cache/folio`. An index is accepted only with a valid Minisign signature by a trusted
  key (built in, plus `FOLIO_PACKS_PUBKEY`) whose trusted comment names its version, and,
  for the pinned version, with the pinned SHA-256; a pack only when its tar has the hash
  the index gives. Rejected data never enters the cache: `E0805`.
- *Fetching (CLI).* Fetching is on unless `--offline` or `FOLIO_OFFLINE=1`; `FOLIO_PACKS=never`
  turns the pack tier off. The tier is also off when no index is on disk (cache, shipped,
  or `$FOLIO_PACKS_INDEX`) and no trusted key is known (pin or `$FOLIO_PACKS_PUBKEY`): a
  downloaded index could not be verified, so no download is tried. After a compile with pack misses, the CLI drops that run's output
  and diagnostics, fetches every missing pack in parallel (from the mirrors of
  `FOLIO_PACKS_URL`, else the built-in ones, in order; `https://` only unless
  `FOLIO_PACKS_ALLOW_HTTP=1`) and compiles again, at most 6 rounds. The output therefore
  never depends on what was cached before. A pack miss that remains is reported: `W0803`
  (fetching off; it names the pack and the file), `W0804` (no mirror answered), `E0805`
  (rejected); a file only in a left-out TeX Live package is `W0806` with the reason. The
  libraries never download, write or spawn for packs (ADR-0005).
- *Commands.* `folio fetch [--lock] <doc>.tex..` compiles each document with fetching on,
  writes no PDF, and lists the packs it used (`--lock` records them, with the index
  version and hash, in `./folio.lock`); `folio fetch --locked` installs exactly the packs
  of `./folio.lock`. `folio cache list|verify|gc [--all]|dir`: `verify` re-hashes every
  cached pack (by writing its canonical tar again), `gc` removes packs the index in use
  and `./folio.lock` do not list.


### §8.2 Font embedding
Folio writes fonts itself (`crates/folio-fonts`, from the published format
specifications; ADR-0012):
- **Map files.** `pdftex.map` lines follow the pdfTeX manual's syntax: the TFM name, an
  optional PostScript name and numeric flags, a quoted PostScript instruction string
  (`.167 SlantFont`, `1.2 ExtendFont`, `Enc ReEncodeFont`) and file fields: `<x.enc` or
  `<[x` an encoding, `<x` a font file to subset, `<<x` one to embed whole; `%`, `#`, `*`
  and `;` start comment lines; the first line for a TFM name wins. A map is indexed by TFM
  name and a line is parsed only when its font is used. `.enc` files are PostScript
  encoding vectors (`/Name [ /glyph ... ] def`, `%` comments).
- **Type 1 fonts** (PFB or PFA; Adobe's *Type 1 Font Format*). The `eexec` part is
  decrypted (key 55665) and its `Subrs` and `CharStrings` parsed (charstring key 4330,
  `lenIV`). A subset keeps `.notdef`, the glyphs used and the base and accent glyphs of
  their `seac` composites, and the `Subrs` they call: directly, through other subrs (which
  share the caller's operand stack) and through hint replacement (`callothersubr` 3 and
  `pop`); subrs 0–3 are always kept. The `Subrs` array ends after the last kept subr and
  the others in it become a bare `return`. A font's own encoding is reduced to the used
  codes (`StandardEncoding` when the map gives an encoding). The private part is encrypted
  again; the `FontFile` stream has `/Length1` (clear text), `/Length2` (encrypted part) and
  `/Length3 0`. All TFMs that use the same font file and PostScript name share one
  embedded subset (the union of their glyphs) and one descriptor.
- **Font dictionaries.** `/BaseFont` is the PostScript name with a six-letter subset tag
  derived from the name and the glyphs. `/FirstChar`–`/LastChar` span the used codes and
  `/Widths` are the TFM widths in thousandths of the size with one decimal (divided by the
  `ExtendFont` factor). A font with a map encoding has an `/Encoding` dictionary whose
  `/Differences` list the codes used by all fonts with that encoding. The descriptor has
  `/Flags` from the map (4 otherwise), `/FontBBox`, `/ItalicAngle` (rounded) and `/StemV`
  (`StdVW`) from the font program, and `/Ascent`, `/CapHeight`, `/Descent` and `/XHeight`
  from the TFM: the height of `h`, the height of `H`, minus the depth of `y` and the
  `x_height` parameter, in thousandths. `SlantFont` and `ExtendFont` are applied through
  the text matrix. An entry without a font file is written as a reference to an installed
  font; TrueType and OpenType font files are not embedded.
- **`ToUnicode`.** Each code of the font's encoding whose glyph has a Unicode value gets one
  in a CMap (Adobe Technical Note #5014; `bfrange` runs where codes and values both
  increase by one, at most 100 entries per block). The value comes from
  `glyphtounicode.tex`: the font-specific entry `tfm:<tfm>/<glyph>` first, then `<glyph>`;
  otherwise from the Adobe Glyph List rules (a suffix after `.` is dropped, `_` joins
  ligature components, `uniXXXX…` and `uXXXX[XX]` name code points).
- **PK fonts** (`pktype.web`'s format: run counts packed in nybbles with repeat counts, or
  raw bitmaps) become Type 3 fonts at the PK file's resolution: one glyph procedure per
  used character, `wx 0 llx lly urx ury d1` with an image mask in pixel units (the
  reference point `hoff` pixels right of the bitmap's left edge and `voff + 1` below its
  top); `/FontMatrix` scales pixels to the font size and `/Widths` are the TFM widths in
  pixels with two decimals, which is also how the text pen advances.

---

## §9 Compatibility

**§9.1 Package modules: target list by phase**

The modules folio has are `packages::MODULES` (§5.8; one file or directory each under
`crates/folio-doc/src/packages/`) plus the manifest's built-ins. The phases below are the
target list.

| Phase | Modules |
|---|---|
| 1 | article/report/book classes, amsmath, amssymb, amsthm, graphicx, hyperref (links, bookmarks, metadata), geometry, xcolor (named and model colours), inputenc/fontenc (T1, OT1), lmodern, babel (english, german, french, italian, spanish) |
| 1 | enumitem (common keys), booktabs, array, tabularx, multirow, longtable, caption/subcaption, float, url, footmisc (basic), fancyhdr, titlesec (basic), parskip, setspace, natbib, cleveref, siunitx (`\SI`, `\si`, `\num`, `S` columns) |
| 2 | microtype, listings, xparse-full, beamer, biblatex (bbl reading), multicol, wrapfig, mathtools, physics, tcolorbox (basic), fontspec + OpenType |
| 3 | tikz (a native subset, §5.11: paths, nodes, styles, `\foreach`, positioning/calc/fit/arrows.meta/backgrounds/shapes.multipart), pgfplots (likely fallback) |

**§9.2 Conformance measurement.** The corpus is `tests/corpus`. For each document:
- `compiles`: no errors;
- `text`: word-level diff of `pdftotext` output against pdflatex, within a threshold;
- `layout`: page count equal, with per-page line counts within ±1;
- `visual`: per-page image similarity, SSIM ≥ 0.95 at 72 dpi;
- `structure`: headings, TOC entries, refs and cites resolve to the same strings.

A document is **Level A** if all five checks pass, **Level B** if it compiles and passes
text and structure, and **Level C** if it compiles. We track the percentage at each level
on the corpus and on a sample of real arXiv sources. A reference whose pdflatex log has
errors (`!` lines, or `file:line:` lines under `-file-line-error`) shows TeX's error
recovery, not the document: it is left out of every metric and listed instead. For each
compared document the harness also reports its *first divergence*: the first reference
page whose first or last words land on another page, the first line there that moved or
is more than a line off, the source line it came from, and whether the drift jumps at a
page (a cause there) or creeps (spacing). It also reports the *paragraph line-break
agreement*: of the reference's paragraphs (pdftotext blocks split at indented lines, two
lines or more) whose words all align with folio's, the share whose lines break at the
same words (a hyphenated break counts inside its word), per document and summed per set.

**Differential layout testing** (`cargo xtask difftest`, `xtask/src/difftest/`). For an
area of layout (`floats`, `vspace`, `chapters`, `paragraphs`, `math`) a generator writes random but valid
documents, reproducible from a seed, with *marker words* (`P12q`, `Ia3q`) at the start
and end of every construct. Each is compiled by pdflatex and folio; a marker
*mismatches* when it is missing or on another page or column, or its baseline (the
word's `yMax` in `pdftotext -bbox`) differs by more than a tolerance (1.5bp). A
mismatching document's *class* is the first pair of consecutive reference markers, in
page, column and height order, whose distance differs by more than 0.3bp while both
PDFs have the pair in one column (else the first marker that moved column or page);
classes are ranked by documents. A mismatching document is reduced by delta debugging
over its blocks, lines and preamble lines while its class (and, for a gap, about the
same difference) persists. Reduced documents become spec tests with pdflatex's
distances. With the horizontal check (`--x`) a marker that starts a construct (every
kind but the end-of-text and before-display markers, whose position follows the line
breaks) also mismatches when its `xMin` differs by more than the tolerance on the same
line; such a document's class is `x K` (an indentation, a label, a margin).
The area `math` sets paragraphs of text with inline formulas (fractions, radicals,
operators with limits, delimiters, accents, alphabets, `\boldsymbol`, AMS symbols), each
followed by a marker `M<kind>Nq`, and displays between `B`/`A` markers, under one of
the math font setups of §6.5 at one of its class sizes, half of them ragged right; a
marker on the same line in both PDFs also mismatches when its `xMin` differs by more
than 0.3bp (class `x M<kind>`: the formula before it has another width), and a paragraph
whose words align but whose line breaks differ gives the class `lines`.

**§9.3 Unsupported (with explicit diagnostics).** These are recognised and reported with a
specific message. A construct inside a macro body (outside package code) is reported when
the body is expanded in the document (once per construct): a definition that is never used,
or used only by code folio replaces natively, never needs the fallback. A conditional the
expander cannot decide in package code (while a package executes, or in a package's macro
used by the document) is skipped like the package's other constructs (§5.8), without
`W0107`.
- catcode changes other than `\makeatletter` and verbatim;
- `\expandafter`, `\csname`, `\edef`, `\noexpand`;
- delimited `\def` whose parameter text maps onto no argument kind (§4.1);
- primitive `\if*` on tokens;
- `\output`;
- low-level `\vsplit` and `\lastbox`;
- `\loop...\repeat`.

**Unsupported document classes.** The class that takes effect is the first
`\documentclass` (or `\LoadClass`) the expander meets, with the executed class files it
was reached from. It is *supported* when the manifest gives it a module (§5.7) and it is
named by the document or reached by executing class files (§5.8) none of whose
constructs was skipped. It is *unsupported* (warning `W0114`, which says why) when it has
no module (the class file is missing or not executed: folio lays the document out as
`article`, W0302), when constructs of the class files it was reached from were skipped
(W0113), or when the main file names a class but no `\documentclass` took effect (its
code was dropped, §10). Under `--fallback=auto` an unsupported class sends the document
to the fallback engine like the constructs above; natively (`never`, or no engine
installed) `W0114` is reported. A *plain TeX* source is one whose main file (with its
`\input`s) has no `\documentclass` outside comments.

Errors are never a reason for the fallback: they are contained (§10) and the native
output always has the document. The one exception is a safety net: if a document whose body
has text comes out natively without a page (a folio bug, reported as `E0902`), `auto` hands it
to the installed engine; natively (`never`, or no engine installed) the `E0902` error is
reported. An empty native output is never written silently.

In `--fallback=auto` mode, if any of these is hit the whole document is handed to an
installed **`pdflatex`** (the first on `PATH`, or `$FOLIO_PDFLATEX`), and folio says so. A
source without `\documentclass` (plain TeX, out of scope by §0) also takes the fallback,
with `pdftex`. When the engine is not installed (a folio installed without TeX Live) the
fallback is unavailable: folio reports warning `W0802` with the reason and compiles the
document natively, exactly as with `--fallback=never`. Hits inside executed package code
(§5.8) do not count: they are skipped. `auto` is the CLI's default (`--fallback=never` or
`FOLIO_FALLBACK=never` disables it); `--fallback=pdflatex` (or `FOLIO_FALLBACK=pdflatex`)
hands every document to the engine and is a fatal error when it is not installed. The
engine runs in the main file's directory with `-interaction=nonstopmode` and its output in
a temporary directory (holding the main directory's sub-directories, three levels deep, for
`\include`'s `.aux` files), driven like `latexmk` (below). The PDF is copied where folio
would have written it; the auxiliary files are discarded, except that with `--synctex` (or
pdflatex's spelling `-synctex=N`, N ≠ 0, which editors pass; `-synctex=0` turns it off) the
engine also runs with `-synctex=1` and its `.synctex.gz` is copied next to the PDF, named
after it. A native compile writes its own SyncTeX file (§9.4). (Warning `W0807`, "no
SyncTeX file for a native compile", is retired.)

**The fallback driver.** The engine's own files decide which tools a document needs, as
`latexmk` does; the same driver builds the corpus references (§9.2), so the fallback and
the references cannot disagree. After the first run:
- *bibliography*: `biber` when the run wrote a `.bcf`, else `bibtex` when the `.aux` has
  `\bibdata`, once. Neither runs when one of the databases (the `\bibdata` names, the
  `.bcf`'s file data sources) is found nowhere (the document directory, the output
  directory, `BIBINPUTS`, `kpsewhich`) and the document ships its `<jobname>.bbl`: the
  shipped bibliography is kept (an arXiv source has no `.bib`; the tool would replace it
  with an empty one).
- *indexes*, after the first and the second run: the index programs the document itself
  ran through `\write18` (the log's `runsystem(makeindex ..)`/`runsystem(splitindex ..)`
  lines: imakeidx's indexes with their options and styles), replayed in the output
  directory where the `.idx` files are; `makeindex` for every other `.idx`, with the
  same-stem `.ist` when there is one; `makeglossaries` for the glossaries package (the
  `.aux` has `\@newglossary` or the log loads `glossaries`) when a `.glo`/`.acn` was
  written, else `makeindex` with the `.gst` for memoir's `.glo`; `makeindex -s
  nomencl.ist` for nomencl's `.nlo`. The tools run in the output directory with the
  document directories on `BIBINPUTS`, `BSTINPUTS` and `INDEXSTYLE`.
- *reruns*: the engine runs again while its log asks (`Rerun to get` — LaTeX's labels,
  rerunfilecheck, hyperref's outlines —, `Please rerun`, `Rerun LaTeX`, biblatex's `Please
  (re)run Biber`), and after a tool ran or with undefined references up to the third run;
  at most 5 runs.

folio prints one note naming what ran (`note: the fallback ran pdflatex ×3, bibtex,
makeindex doc.idx`). A tool the document needs that is not on `PATH` is skipped with
warning `W0808`; a tool that fails does not stop the driver (the engine's next run reports
what is missing, as with `latexmk -f`).

**§9.4 SyncTeX.** With `--synctex` (pdflatex's `-synctex=N`, N ≠ 0, is accepted too) a
native compile also writes `<output stem>.synctex.gz` next to the PDF, in the format pdfTeX
writes, so editors and viewers (the `synctex` tool) map PDF positions to source lines and
back. It never changes the PDF: the output is byte-identical with and without it. A
document compiled by the §9.3 fallback gets the engine's own file instead.
- *Origins.* Each rewrite of the source before parsing (the §5.8 document file splice, the
  §5.8 package splice, the §7.1 `.bbl`) has a segment table of the runs of its output that
  are copies of its input or of a file it inserted (the tables §10 maps diagnostics with);
  the chain maps a byte of the parsed text to a document file and line. Package text maps
  to nothing; text a splice writes itself (`\clearpage` around an `\include`, a splice
  wrapper's body, `\lstinputlisting`'s listing) maps to the command that wrote it, the
  `.bbl` text to its `\bibliography`. Input files are named by the path they were read
  from, the search directory (§5.8 "Document files": `.` for the project root, else the
  main file's directory as given) joined with the name; relative paths start with `./`, so
  a main file `paper/main.tex` compiled from the root is `./paper/main.tex` and its
  `\input{sections/intro}` is `./paper/sections/intro.tex`. A file spliced twice is one input.
- *Points.* The builder records a sync point (tree `Sync`, layout `Whatsit::Source`) before
  each word that follows a space, a paragraph break or a heading, and at the start of
  each heading title: the byte of the word, or of the outermost macro call that produced
  it. Points are never inserted elsewhere (a stage may inspect a node's neighbours or a
  list's shape); a point whose word is typeset by other code than the text it precedes is
  dropped. They are zero-width, ignored by line breaking, hyphenation, protrusion and
  packing, and only present with `--synctex`.
- *Records.* Every placed hlist that holds glyphs is an hbox record `(` with its reference
  point, width, height and depth (sp, from the page's top-left corner), tagged with the
  first point in its own list; else with the enclosing such box's (a section number in
  its heading line); else with the last point before it, also on an earlier page
  (continuation lines). Each point in it is a `g` record. Each page is a `{n` … `}n`
  section holding one page-sized vbox `[`. Boxes whose source maps to nothing are left
  out.

---

## §10 Diagnostics

Every message has: severity, code (`E0001`...), source span with a snippet, explanation,
and a fix-it when one is known. Errors don't stop compilation unless they're fatal;
folio recovers at the next paragraph or environment boundary and reports all errors at
the end. Exit status is 0 (ok), 1 (errors), or 2 (fatal).

**Error containment.** An error degrades locally; it never discards the document (D-007).
The guarantee: a document whose body has text gets pages that carry the body, whatever
errors its preamble, its packages or its bibliography have. Mechanisms:
- *Regions.* Spliced text is parsed as a contained region: each executed package (§5.8)
  and the `.bbl` (§7.1, between `\FolioRegion{bbl}` and `\FolioEndRegion{bbl}`). The lexer
  stops at the region's end (a *fence*), so every construct opened inside ends there, and
  the region's terminators do not close constructs opened outside. A package with an
  unclosed construct is dropped as a whole (§5.8); the `.bbl` is kept (its open
  constructs end at its end).
- *`\begin{document}` is a synchronisation point.* Met inside a construct of the preamble
  that is still open (a definition body or group without `}`, a conditional without `\fi`,
  an environment, an argument), it ends them all (each is reported, plus `E0125`) and the
  document starts there. No raw reader takes it either: a definition's name or parameter
  text, an environment name, a verbatim argument or environment, a `\let` target or a
  conditional's operand stop before it. Inside an `\iffalse` (commented-out text) it is
  not a synchronisation point, unless the `\iffalse` is never closed.
- *Speculative parses are undone.* An unknown `\if..` without `\fi` (§3.3) and an unclosed
  `\iffalse` are parsed again from their start; definitions made meanwhile are rolled
  back (the signature table keeps a journal of them).
- *Body errors recover at the next boundary:* inline math at the paragraph end (`E0109`),
  a verbatim argument at the line end or the next blank line (§2.5), a stray `\end` is
  ignored (§3.1), an unclosed group or environment ends at the enclosing one's end.
- *Structural built-ins are not redefinable* (§4.1).
- *Locations.* Splices keep a segment table (where each byte range of the spliced text came
  from: the main file, a package file); the renderer maps every label through it, so a
  diagnostic in package code names the package file and its line, not the main file's.

The invariant is tested at the pipeline level on every corpus document and on one
document per error class (`crates/folio-cli/tests/containment.rs`: pages, and the
fraction of the body's words in the PDF), and by property tests: random package-like
text in a package region never changes the body, and random text in the preamble never
loses it (`crates/folio-syntax/tests/props.rs`).

Details:
- All codes are registered, with their default severity, a title and the explanation, in
  one file (`crates/folio-diag/src/codes.rs`); codes are never reused. Numbering: `E00xx`
  input and lexical errors, `E01xx` syntax errors, `E02xx` macro errors, `W00xx` syntax
  warnings, `W01xx` the §9.3 unsupported constructs (one code per construct; any of them
  sets the expansion's `needs_fallback`), `W02xx` expansion warnings. Later stages add
  their own ranges in the same file (`E03xx`/`W03xx` document and layout, `E07xx`/`W07xx`
  bibliography, `E08xx`/`W08xx` data files and the environment, §8.1). `E09xx` are internal errors: a folio bug, such as a stage reporting an
  unregistered code; the original message is kept and reported under `E0901`.
- A diagnostic has one or more labelled spans: primary (the location; underlined `^`) and
  secondary (context such as "opened here"; underlined `-`), free-form notes, and fix-it
  suggestions (replace a span with a text; an empty span inserts, an empty text removes).
- Library code never prints: diagnostics are collected in a sink in emission order. The
  renderer produces rustc-style text (header, `-->` location, numbered source lines with
  underlines, `= note:`/`= help:` lines), with ANSI colour only when asked for or when
  stderr is a terminal and `NO_COLOR` is unset. Columns count characters; tabs are
  expanded to four spaces.
