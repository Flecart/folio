# etoolbox (SPEC §4.4). Its tests are macros with braced arguments, not primitive
# conditionals: `\ifbool{x}{T}{F}` has no `\fi`.
\newrobustcmd                   - @def=newcommand
\renewrobustcmd                 - @def=renewcommand
\providerobustcmd               - @def=providecommand
\newbool \providebool \newtoggle \providetoggle  m @targ=all
\setbool \settoggle             m m @targ=all
\booltrue \boolfalse \toggletrue \togglefalse  m @targ=all
\ifbool \notbool \iftoggle \nottoggle  m m m @transparent @targ=1
\ifboolexpr \ifboolexpe         m m m @transparent @lenient
\whileboolexpr                  m m @lenient
\ifdef \ifndef \ifundef \ifdefempty \ifdefvoid \ifdefmacro \ifdefparam \ifdefprotected \ifdefltxprotect \ifdefcounter \ifdeflength \ifdefdimen  m m m @name=1 @transparent
\ifcsdef \ifcsndef \ifcsundef \ifcsempty \ifcsvoid \ifcsmacro \ifcsparam \ifcsprotected \ifcsltxprotect \ifcscounter \ifcslength \ifcsdimen  m m m @transparent @targ=1 @larg=1
\ifdefstring \ifdefstrequal \ifcsstring  m m m m @name=1 @transparent
\ifstrequal \ifdefequal \ifcsequal  m m m m @transparent
\ifstrempty \ifblank \ifnumodd \ifltxcounter  m m m @transparent
\ifnumcomp \ifdimcomp           m m m m m @transparent @lenient
\ifnumequal \ifnumgreater \ifnumless \ifdimequal \ifdimgreater \ifdimless  m m m m @transparent
\ifinlist \xifinlist \ifinlistcs \xifinlistcs  m m m m @transparent
\ifrmnum                        m m m @transparent
\csdef \csgdef \csedef \csxdef  m m @larg=1
\csuse                          m @lenient
\csletcs                        m m
\cslet                          m m @name=2
\letcs                          m m @name=1
\undef \gundef                  m @name=1
\csundef \csgundef              m
\preto \gpreto \eappto \xappto \epreto \xpreto  m m @name=1
\csappto \csgappto \cspreto \csgpreto  m m
\pretocmd \apptocmd             m m m m @name=1 @lenient
\patchcmd                       o m m m m m @name=2 @lenient
\robustify                      m @name=1
\expandonce \protecting \ifdefined@  m
\AtBeginEnvironment \AtEndEnvironment \BeforeBeginEnvironment \AfterEndEnvironment  m m @transparent
\AfterPreamble \AfterEndPreamble \AfterEndDocument  m @transparent
\listadd \listgadd \listeadd \listxadd \listcsadd \listcsgadd  m m
\forlistloop \forlistcsloop \forcsvlist  m m
\docsvlist \dolistloop          m
\DeclareListParser              s m m @name=2
\newtoggle                      m @targ=all
