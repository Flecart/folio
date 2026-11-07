# Float placement — draft specification (SPEC §6.3 item 2)

Status: **implemented** (P3, `crates/folio-doc/src/typeset/pages.rs`; tests
`s6_3_floats_*`). Refinements found while implementing are in §F.11. It is derived from the LaTeX kernel
(`latex.ltx` 2023: `\@xfloat`, `\end@float`, `\@specialoutput`, `\@addtocurcol`,
`\@addtotoporbot`, `\@addtobot`, `\@flcheckspace`, `\@startcolumn`, `\@addtonextcol`,
`\@tryfcolumn`, `\@makefcolumn`, `\@doclearpage`, `\@makecol`, `\@cflt`, `\@cflb`) and
restates its behaviour as explicit, deterministic steps over explicit state. Where LaTeX's
behaviour depends on how the output routine happened to be triggered, the rule below
names the observable condition instead. Two-column output and double-column floats (`figure*`) are §F.9.

## F.1 Parameters

| Name | LaTeX | article default |
|---|---|---|
| `topnumber` | `\c@topnumber` | 2 |
| `bottomnumber` | `\c@bottomnumber` | 1 |
| `totalnumber` | `\c@totalnumber` | 3 |
| `topfraction` | `\topfraction` | 0.7 |
| `bottomfraction` | `\bottomfraction` | 0.3 |
| `textfraction` | `\textfraction` | 0.2 |
| `floatpagefraction` | `\floatpagefraction` | 0.5 |
| `floatsep` | `\floatsep` | 12pt plus 2pt minus 2pt |
| `textfloatsep` | `\textfloatsep` | 20pt plus 2pt minus 4pt |
| `intextsep` | `\intextsep` | 12pt plus 2pt minus 2pt |
| `fptop`, `fpsep`, `fpbot` | `\@fptop`, `\@fpsep`, `\@fpbot` | 0pt plus 1fil, 8pt plus 2fil, 0pt plus 1fil |
| `colht` | `\@colht` | `\textheight` |

Fractions are applied to `colht` with TeX's dimension arithmetic (`0.7\@colht`).
At 12pt (`size12.clo`, `bk12.clo`, `scrsize12pt.clo`, `mem12.clo`) the standard
classes use `floatsep` 12pt plus 2pt minus 4pt (memoir: minus 2pt), `intextsep` 14pt
plus 4pt minus 4pt, `dblfloatsep` 14pt plus 2pt minus 4pt and `fpsep` = `dblfpsep` =
10pt plus 2fil; class modules give their own values (IEEEtran `\bottomfraction` 0.4,
ieeeconf's float block, acmart/amsart 0.97, revtex 0.9).

## F.2 Floats

A float `F` has: a **kind** `k` (figure, table, ...; each kind has a distinct number),
a box with height `ht(F)` (the box is clipped to `\textheight` with a warning if taller,
`\@largefloatcheck`), and a **placement set** parsed from its specifier, default
`fps@k` (`tbp` for article figures and tables):

- `h`, `t`, `b`, `p` set the corresponding flags; any other letter is an error and
  sets `p`;
- `!` sets `bang` (TeX: clears bit 16);
- an empty specifier or `!` alone gets the default letters added (with a warning).

Derived: `only_p = (flags = {p})`. Order of letters is irrelevant.

`H` (from the `float` package) is not a float: the box is placed in the text like a
`minipage` and never enters this algorithm.

## F.3 State

All state is explicit and owned by the page builder:

```
colroom      : Dimen          -- room left for text in the current column
toproom, botroom : Dimen      -- remaining room for top / bottom floats
topnum, botnum, colnum : Int  -- remaining float counts
textfloatsheight : Dimen      -- total height of `h` floats placed on this page
toplist, midlist, botlist : [Float]   -- floats placed on the current page
deferlist    : [Float]        -- floats waiting, in order of appearance
```

`placement_reset()` (`\@floatplacement`, run at the start of every column/page):

```
topnum  := topnumber;    toproom := topfraction × colht
botnum  := bottomnumber; botroom := bottomfraction × colht
colnum  := totalnumber;  fpmin   := floatpagefraction × colht
textfloatsheight := 0
```

`blocked(F, L)` (`\@bitor`): true iff list `L` contains a float of the same kind as `F`.
This rule preserves order within a kind: a float never overtakes an earlier float of its
kind.

`relax(F)` (`\@flsetnum`/`\@flsettextmin`): if `F.bang` then any counter that is 0 is
treated as 1 for `F`, and `textmin = 0`; otherwise `textmin = textfraction × colht`.

## F.4 A float in the text (`\end@float` → `\@addtocurcol`)

When the end of a float environment is reached in vertical or horizontal mode, the
float is appended to the *pending* list, and the page builder is run with the current
page as it stands (TeX forces this with `\penalty-10004`). Let `pageht` be the height
plus depth of the material on the current page so far, plus the height, depth and
`\skip\footins` of any footnotes on it. Then `add_to_current(F)`:

```
if only_p(F): defer(F); return
textmin := relax(F).textmin + textfloatsheight
reqroom := max(pageht, textmin) + ht(F)
if colroom <= reqroom or colnum' = 0 or blocked(F, deferlist): defer(F); return
                                                  -- colnum' = relax(F) applied
if blocked(F, botlist):  try_bottom(F) else:
  if F.h:
     reqroom' := reqroom + intextsep
     if colroom > reqroom':
        place_here(F); return
  try_top_or_bottom(F)
if not placed: defer(F)
```

`defer(F)` appends `F` to `deferlist`. If `F` has `h` but not `t` it gets `t` added
(`\@resethfps`: "`h` float specifier changed to `ht`", with warning).

`place_here(F)` (an `h` float): `colnum -= 1`; `textfloatsheight += ht(F) + 2×intextsep`;
`F` joins `midlist`; in the vertical list, at the float's position, insert:
`\addpenalty\interlinepenalty` (or `\nobreak` if a heading precedes), `\vskip\intextsep`,
the box, `\penalty\interlinepenalty`, `\vskip\intextsep` (minus `\parskip` if the float
ended in vertical mode).

`try_top_or_bottom(F)` (`\@addtotoporbot`):

```
if F.t and topnum' > 0:
   if check_space(F, toproom, toplist) and not blocked(F, midlist ++ botlist):
      update(topnum, toproom, toplist, F); return placed
try_bottom(F)
```

`try_bottom(F)` (`\@addtobot`):

```
if F.b and botnum' > 0 and check_space(F, botroom, botlist):
   maxdepth := 0         -- the last text line may not hang into the bottom floats
   update(botnum, botroom, botlist, F); return placed
```

`check_space(F, room, list)` (`\@flcheckspace`), with `reqroom` from above:

```
reqroom += (list empty ? textfloatsep : floatsep)
return colroom > reqroom and (room > ht(F) or F.bang)
```

`update(num, room, list, F)` (`\@flupdates`):

```
sep := (list empty ? textfloatsep : floatsep)     -- natural widths
num -= 1; colnum -= 1
room -= ht(F) + sep; colroom -= ht(F) + sep
list := list ++ [F]
```

After a top or bottom placement the page builder continues with `\vsize = colroom`
(the text goal of the current page shrinks; see the `reserve` hook of the page builder).
If `colroom < 1.5\baselineskip` and `colroom < \textheight` at the end of an output
(after `add_to_current`, or after §F.5 at a column start), the column holds only floats:
"Text page contains only floats", and `\@emptycol` (`\vbox{}\penalty-10000`) is put
*ahead of* the waiting material, so the column is output with its floats and no text.

**The float point rebuilds the page.** The float's `\penalty-10004` fires `\output`
whenever the page is not overfull there (an overfull page fires at its best earlier
break first, and the float is read on the next page). `\@specialoutput` holds the page
(`\@holdpg`), computes `pageht` from it, places the float, and puts the page back, so
the page is built again from empty: every breakpoint on it is weighed again against
the goal the placement leaves (a champion found before the float does not survive
it). The page's insertions come back as one insertion per class *after* the held
material (`\@reinserts`: the footnotes first, then `\@kludgeins`, i.e.
`\enlargethispage`), so a footnote may now be split where the float was read. Then,
unless the float went here, `\addpenalty\interlinepenalty` (`\nobreak` after a
heading) adds a breakpoint at the float, even between two lines of a paragraph whose
club or widow penalty would cost more. That `\addpenalty` runs in `\output` after
`\unvbox\@holdpg` and `\@reinserts`: when the held page ends with a skip `L`
(`\lastskip` ≠ 0; a re-inserted footnote after it hides it) it is
`\vskip-L \penalty \vskip L`, without the depth term (`\prevdepth` is `-1000pt`
in `\output`), so the breakpoint does not count `L` (a list's closing `\topsep`). The
same holds for the `\addpenalty` before an `h` float's `\intextsep`.

## F.5 Starting a column (`\@startcolumn`)

At the start of every page (after the previous one has been output):

```
colroom := colht; placement_reset()
if try_float_page(deferlist): output it, repeat §F.5
else:
   pending := deferlist; deferlist := []
   for F in pending (in order): add_to_next(F)
```

`add_to_next(F)` (`\@addtonextcol`) is `add_to_current` with three differences:
`reqroom := ht(F) + textmin` (no text on the page yet), `h` placement is not tried, and
`blocked(F, deferlist)` refers to the floats re-deferred so far in this loop.

## F.6 Float pages (`\@tryfcolumn`)

`try_float_page(L)` tries to build a page of floats only, from the deferred list `L`:

```
failed := []
for each F in L, in order:
   if not F.p or blocked(F, failed) or ht(F) > colht: failed += [F]; continue
   page := [F]; h := ht(F); fail := []
   for each G after F in L:
      if not G.p or blocked(G, failed ++ fail) or h + fpsep + ht(G) > colht:
           fail += [G]
      else page += [G]; h := h + fpsep + ht(G)
   if h > fpmin:                         -- strictly greater
       L := failed ++ fail (in their original order); return page
   failed += [F]
return none
```

The float page box is `\vbox to colht {fptop, F1, fpsep, F2, ..., Fn, fpbot}` (each `fpsep`
between floats; `fptop - fpsep` before the first one as LaTeX writes it).

`make_float_page(L)` (`\@makefcolumn`) is the same with `fpmin = -∞` and the `p` test
disabled: any deferred float may go on the page. The test `ht(F) > colht` stays (a
float taller than a column shortened by double-column floats waits for a page of full
height; `ht` is at most `\textheight`, `\@largefloatcheck`). The floats left over keep
the list's order (`\@failedlist\@flfail`), not their numbers.

## F.7 Clearing (`\clearpage`, `\@doclearpage`, end of document)

```
if footnotes pending: output the current page (with \vfil), then clear again
else:
   deferlist := toplist ++ botlist ++ deferlist; toplist := botlist := []
   colroom := colht
   while L := make_float_page(deferlist) produces a page: output it
   if deferlist nonempty: clear again
```

So at a `\clearpage` every deferred float is output, on float pages, in list order: the
top floats §F.5 placed on the new column come *before* the floats deferred earlier (the
list is not sorted by number).

`\newpage` (and so `\clearpage`) first skips back over the last line's depth:
`\vskip -min(\prevdepth, \maxdepth)` when `\prevdepth > 0`, then `\vfil\penalty-10000`
(LaTeX 2020-10), so a page that fits only without that depth still breaks at the
`\newpage`.

"Clear again" is queued, not immediate: in two-column mode a `\@doclearpage` in the
second column outputs the empty column (`\vbox{}\clearpage`, whose `\newpage` runs the
ordinary output: §F.9's page start and §F.5), and, if floats still wait at its end,
queues one more `\clearpage`, which runs after the nested one. Each `\@doclearpage`
sets `colroom := colht` first; the first-column branch then resets `colht` to
`\textheight` but not `colroom`, so when the last `\@doclearpage` is one that took the
page's double-column floats back, the next column's `\vsize` is the stale, shortened
`colroom`.

placeins' `\FloatBarrier` is not a `\clearpage` (placeins 2.2):

```
if botlist or deferlist (single- or double-column) nonempty:
   \newpage                       -- the waiting floats get the next column's top (§F.5, §F.9)
   if still nonempty:
      if in the first column: \clearpage
      else: \null\newpage; if still nonempty: \clearpage
\suppressfloats[t]                -- topnum := 0: no later float goes above the barrier
```

A `figure*` read before a barrier in two-column mode therefore goes to the top of the
next page, not to a float page of its own.

## F.8 Composing the page (`\@makecol`, `\@cflt`, `\@cflb`)

The text column (with footnotes, §6.3 item 3) becomes:

```
top floats:    F1 floatsep F2 ... Fk  (−floatsep) \topfigrule textfloatsep
text column
bottom floats: textfloatsep \botfigrule F1 floatsep ... Fm (−floatsep)
```

in a `\vbox to colht` with `\@texttop`/`\@textbottom` (§6.3 item 1); `midlist` floats
are already in the text. Placed floats leave the state; their numbers were assigned when
the float environment was read (§5.4), so numbering never depends on placement.

## F.9 Two-column floats (`figure*`, `table*`)

In two-column mode (SPEC §6.3 item 5) every column is a page of this algorithm with
`colht` = `\@colht` of its page, and the floats of a kind share one order whatever their
width: a single-column float and a `figure*` of the same kind block each other
(`\@bitor` on the one `\@deferlist`). A float has a *width* (`\@testwrongwidth`:
LaTeX marks double-column boxes with depth 1sp); §F.4–§F.6 never place a double-column
float, and the double-column steps below never place a single-column one.

Parameters: `dbltopnumber` (2), `\dbltopfraction` (0.7), `\dblfloatpagefraction` (0.5),
`\dblfloatsep`, `\dbltextfloatsep` (as `\floatsep`/`\textfloatsep`), `\@dblfpsep` = `\@fpsep`.

- **Reading** (`\end@dblfloat`): a double-column float is always deferred; its default
  specifier is `tp`, and `h` is ignored.
- **Starting a page** (`\@outputdblcol` → `\@dblfloatplacement` + `\@startdblcolumn`),
  after the second column of a page has been output, with `colht := \textheight`:

  ```
  dbltopnum := dbltopnumber; dbltoproom := dbltopfraction × colht
  dbltextmin := colht − dbltoproom
  if try_float_page over deferlist with the double-column floats, colht = \textheight,
     fpmin = dblfloatpagefraction × \textheight: output that page, repeat
  else for F in deferlist (in order): add_to_dbl(F), else re-defer F
  ```

  `add_to_dbl(F)` (`\@addtodblcol`): `F` must be double-column, have `t`, and
  `relax(F, dbltopnum) > 0`; it fits if `dbltoproom > ht(F)`, or for `!` if
  `dbltoproom + dbltextmin > ht(F)`; it must not be `blocked` by the floats re-deferred so
  far. Then, with `sep` = `dbltextfloatsep` for the first and `dblfloatsep` for the others,
  `dbltoproom −= ht(F) + sep`, `colht −= ht(F) + sep` (both columns of the page get
  shorter), `dbltopnum −= 1`, and `F` joins the page's `dbltoplist`.
- **Bottom double floats** (dblfloatfix, also with stfloats loaded): when `add_to_dbl(F)`
  does not place `F` at the top (no `t`, `dbltopnum` used up, or it does not fit), `F` with
  `b` goes to the page's `dblbotlist` if `dblbotnum` (`dblbotnumber`, 2, reset with
  `dbltopnum`) is positive and it fits in the same `dbltoproom` (`!`: plus `dbltextmin`)
  and is not blocked; `sep` is `dbltextfloatsep` for the first bottom float and
  `dblfloatsep` for the others, and `dbltoproom`, `colht` shrink as for the top floats.
  Composition puts them under the columns, each after its `sep`; clearing returns them
  to the deferred list with the top ones.
- Then each column starts with §F.5 (`\@floatplacement` uses the reduced `colht`), and
  a float column (§F.6) made there is a column of the page, not a page.
- **Composition** (`\@combinedblfloats`): `\vbox to \textheight{F1 dblfloatsep F2 ..
  Fk dblfloatsep −dblfloatsep dbltextfloatsep [columns]}`; a `\twocolumn[top]` box is the
  first element (`\@topnewpage` puts it on `dbltoplist` with `dbltopnum := −1`).
- **Clearing** (`\@doclearpage`): the column's top and bottom floats return to the
  deferred list and single-column float columns are made (§F.7); if the page's second
  column is empty it is output empty; then `deferlist := dbltoplist ++ deferlist` and
  pages of double-column floats are made (`make_float_page`, double-column floats only)
  until none is left.

## F.10 Determinism notes (choices made explicit)

1. LaTeX evaluates `pageht` inside an output routine triggered by `\penalty-10004`.
   Folio defines it as the page total plus depth at the float's position in the
   contribution list, which is the same value without the output-routine round trip.
2. Comparisons are strict exactly where LaTeX's `\ifdim` tests are (`colroom > reqroom`,
   `room > ht(F)`, `h > fpmin`).
3. Dimensions are the boxes' natural heights; glue in separators counts with its natural
   width (`\@flupdates` uses `\advance` on skips, which drops stretch and shrink).
4. "Float(s) lost" (a float in a box or a pending list at the end) is an error with the
   float's source span (§10), never a silent drop.

## F.11 Implementation notes (P3)

1. The float box is the float body set as a `\vbox` of `\textwidth` with
   `\@parboxrestore` (`\parindent` 0, `\sloppy`); its natural height plus depth is `ht(F)`.
2. A float environment that ends inside a paragraph is placed (§F.4) after the line in
   which it ends, as LaTeX's `\vadjust{\penalty-10004..}` is: an anchor (an insertion of
   class `FLOAT_ANCHOR`) migrates out of that line, and `pageht` is taken there. Spacing
   follows `\@bsphack`..`\@Esphack`: after a space, the space after the environment is
   ignored and `\nobreak\hskip\z@skip` follows the anchor (so the next word can still be
   hyphenated). In vertical mode it is placed exactly where it ends.
3. The page builder is fed one vertical item at a time. When it fires a page, the
   current `toplist`/`botlist` belong to that page and §F.5 runs for the next one; a
   top/bottom placement reserves `ht(F) + sep` of the page goal
   (`PageBuilder::reserve`), and §F.7 undoes reservations made on the empty page it
   clears.
4. Pages that LaTeX starts with `\global\@topnum\z@` (chapter first pages, `\maketitle`)
   allow no top floats: a marker in the vertical list sets `topnum := 0` for its page.
5. `\cleardoublepage` adds a blank page (in the current page style) when the next page
   number would be even; `\@endpart` in two-sided books adds an unconditional blank page
   in the `empty` style.
6. `H` floats and floats inside boxes (minipage, parbox) are set in place as float.sty's
   `\float@endH` does: `\vskip\intextsep`, the box (appended with interline glue, so
   `\lineskip` above a tall box and `\baselineskip` glue after it for the next line),
   `\vskip\intextsep`, with no penalties: a page breaks at the skips, which are then
   discarded, so a `\flushbottom` page ending before an `H` float is filled by its text.
7. `figure*`/`table*` are treated as `figure`/`table` in one-column mode, as LaTeX's
   `\@dblfloat` does; in two-column mode they follow §F.9.
8. (P5e) The parameters of §F.1 are read from the preamble: `\renewcommand{\topfraction}`
   (and `\bottomfraction`, `\textfraction`, `\floatpagefraction`) as decimal factors
   scanned like TeX's `0.7\@colht` (`round_decimals`, then `nx_plus_y`),
   `\setcounter{topnumber}` (and `bottomnumber`, `totalnumber`), and
   `\setlength{\floatsep}` (and `\textfloatsep`, `\intextsep`).
9. (P5e) `defer(F)` applies `\@resethfps`: a float whose specifier is only `h` (or `!h`)
   gets `t` when it is deferred, so it can go to the top of a later page instead of
   waiting for the next `\clearpage`.
10. (alpha.2) `\@fpsep`, `\@fptop`, `\@fpbot` and `\@dblfpsep`, `\@dblfptop`,
    `\@dblfpbot` set in the preamble (`\setlength{\@fpsep}{\textheight}` allows one float
    per float page) are used by §F.6 and in the float page box.
11. (alpha.2) With the `flafter` package, `add_to_current` (§F.4) tries `try_bottom`
    instead of `try_top_or_bottom`: a float never goes to the top of the page where it
    appears (`add_to_next` at a later page may still place it at the top).
12. The float environments take their placement after spaces (`\begin{figure*} [!t]`:
    `\@ifnextchar` skips them; signature flag `@optspace`).
13. `\enlargethispage` is `\insert\@kludgeins{\vskip-d}` (insertion class `KLUDGE`,
    `\count` 1000): the page goal grows where it is read, and the float point (§F.4)
    puts it back after the footnotes.
14. Inside `\@doclearpage`, the column started by an empty second column's output is not
    checked for "Text page contains only floats" (its floats go back to the deferred
    list at once; D-151).
