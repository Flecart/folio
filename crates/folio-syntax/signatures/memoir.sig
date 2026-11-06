# memoir class (native book-family module folio-doc packages/bookclass/, SPEC §5.7);
# book.sig and report.sig are loaded too. Layout and style commands are accepted and
# have no effect unless the spec says so.
\tableofcontents \listoffigures \listoftables  s
\book                          s o m
\chapterstyle \headstyles      m
\makepagestyle                 m
\aliaspagestyle \copypagestyle  m m
\makeevenhead \makeoddhead \makeevenfoot \makeoddfoot  m m m m
\makeheadrule \makefootrule    m m m
\makeheadfootruleprefix \makepsmarks  m m
\makeheadposition \makefootposition  m m m m m
\nouppercaseheads \uppercaseheads
\createmark                    m m m m m
\setsecheadstyle \setsubsecheadstyle \setsubsubsecheadstyle \setparaheadstyle \setsubparaheadstyle  m @lenient
\setbeforesecskip \setaftersecskip \setbeforesubsecskip \setaftersubsecskip \setbeforesubsubsecskip \setaftersubsubsecskip \setbeforeparaskip \setafterparaskip  m
\setsecindent \setsubsecindent \setsubsubsecindent \setparaindent  m
\setsecnumformat \setsecnumdepth \maxsecnumdepth \settocdepth \maxtocdepth  m
\hangsecnum \defaultsecnum
\chapnamefont \chapnumfont \chaptitlefont \printchaptername \printchapternum \printchaptertitle  m
\chapterheadstart \afterchapternum \afterchaptertitle \chapternamenum \printchapternonum
\midsloppy \sloppybottom \fussy
\abnormalparskip               m
\nonzeroparskip \traditionalparskip
\checkandfixthelayout \checkthelayout  o
\settypeblocksize \setlrmargins \setlrmarginsandblock \setulmargins \setulmarginsandblock \setheaderspaces \setmarginnotes \settrimmedsize  m m m
\setheadfoot \setstocksize \settrims  m m
\stockaiv \stockav \stockletter \stocklegal \stockexecutive \pageaiv \pageav \pageletter \pagelegal \pageexecutive
\semiisopage \isopage \medievalpage  o
\openany \openright \openleft \openoutside \openinside
\appendixpage                  s
\addappheadtotoc
\newsubfloat \legend \bitwonumcaption \bionenumcaption  m
\plainbreak \fancybreak \plainfancybreak  m
\pfbreak                       s
\cftsetindents                 m m m
\setpnumwidth \setrmarg \settocpreprocessor  m
\cftchapterfont \cftchapterpagefont \cftsectionfont \cftpartfont
\cftinserthook                 m m
\newfixedcaption \renewfixedcaption  o m m
\abstractintoc \abstractnum \abstractrunin
\thanksmarkseries \symbolthanksmark  m
\epigraph                      m m
\epigraphhead                  o m
\epigraphposition \epigraphtextposition \epigraphsourceposition \epigraphfontsize  m
\footmarkstyle                 m
\footmarkwidth \footmarksep \footparindent
\feetabovefloat \feetbelowfloat
\newinputstream \openinputfile \closeinputstream \readstream  m
\tightlists \firmlists \defaultlists
\memgobble \memjustarg         m
\OnehalfSpacing \DoubleSpacing  s
\SingleSpacing
\makepagenote
\printpagenotes                s
\pagenote                      o m
\clearforchapter \cleartoverso \cleartorecto
\cftaddtitleline \cftaddnumtitleline  m m m m
\sidepar \sidebar              m
\setsidebars                   m m m m m m m m
\needspace \Needspace          m
\nobibintoc \bibintoc \noindexintoc \indexintoc
\showindexmarks \hideindexmarks
{titlingpage}                  -
{epigraphs}                    -
{vplace}                       o
{adjustwidth} {adjustwidth*}   m m
{boxedverse} {altverse} {patverse}  -
{blockdescription} {labelled} {flexlabelled}  -
{symbols}                      -
{KeepFromToc}                  -
{framed} {shaded} {snugshade} {leftbar}  -
{qframe} {qshade}              -
{subappendices}                -
{appendices}                   -
# memoir's own index commands (several named indexes; folio keeps one)
\makeindex                     o
\printindex                    o
\index                         o m @targ=2
\onelineskip \stockwidth \stockheight \trimtop \trimedge \spinemargin \foremargin \uppermargin \lowermargin \headdrop
# memoir.cls's documentation commands
\cmd \cmdprint                 m @name=1
\cs \meta \marg \oarg \parg    m
# memoir defines the abstract environment that book.sig removes
{abstract}
# memoir's own glossary (packages/bookclass/glossary.rs, SPEC §5.7)
\makeglossary \printglossary   o
\glossary                      o d() m m @targ=all
\changeglossactual \changeglossref \changeglossnum \changeglossnumformat  o m @lenient
\glossaryintoc \noglossaryintoc \onecolglossary \twocolglossary
\glossitem                     m m m m
\memgloterm \memglodesc \memgloref \memglonum  m
\glossaryname \glossarymark \glossaryspace
# memoir hooks and value macros that documents redefine
\cftchapterafterpnum \cftchapterleader \cftchapterpresnum \cftsectionleader \cftsectionafterpnum \fnumbersep \memsecinfo \namenumberand \namenumbercomma \ordscript \pfbreakdisplay \PoemTitlefont \poemtoc \prebibhook \postbibhook \preindexhook \sidecapfloatwidth \begintheglossaryhook \atendtheglossaryhook \preglossaryhook
