# tikz (SPEC §9.1 phase 3, §5.11): a native subset (folio-doc packages/tikz/). Picture
# bodies are TikZ code: parsed as text (`@foreign`), the module reads the statements.
\usetikzlibrary \usepgflibrary m @targ=all
\tikzset \pgfkeys \pgfkeysalso m @targ=all @lenient
# \tikzstyle{name}=[keys] and \tikzstyle{name}+=[keys]: the rest is text
\tikzstyle                     m @targ=all
{tikzpicture}                  o @targ=all @lenient @foreign
{scope}                        o @targ=all @lenient @foreign
{pgfonlayer}                   m @targ=all @foreign
# path commands: options, coordinates and operations follow as text up to `;`
\draw \fill \filldraw \node \coordinate \clip \shade \shadedraw \pattern \matrix
\useasboundingbox \pic \graph
# url's `\path` (verbatim) stays outside pictures
\path                          - @in=tikzpicture
# one-letter accents are loop variables in pictures (`\foreach \c in ..`)
\c \b \d \r \t \u \v \k \H  - @in=tikzpicture
\foreach \pgfusepath \tikz
\pgfmathsetmacro \pgfmathtruncatemacro \pgfmathsetlengthmacro  m m @name=1 @lenient
\pgfmathparse                  m @lenient
\pgfmathsetcounter \pgfmathaddtocounter  m m @lenient
\pgfmathresult
\nodepart                      m
\pgfdeclarelayer               m
\pgfsetlayers                  m
\tikzsetnextfilename           m
\tikzexternalize               o
