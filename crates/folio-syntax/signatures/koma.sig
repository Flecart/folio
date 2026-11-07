# KOMA-Script classes scrbook, scrreprt, scrartcl (native book-family module folio-doc
# packages/bookclass/, SPEC §5.7); scrbook/scrreprt also load report.sig (and book.sig).
# Layout and font commands are accepted and have no effect unless the spec says so.
\KOMAoptions                   m @lenient
\KOMAoption                    m m @lenient
\setkomafont \addtokomafont    m m
\usekomafont                   m
\setkomavar                    s m o m
\usekomavar                    s o m
\addchap \addsec \addpart      s o m
\minisec                       m
\subtitle \publishers \dedication \extratitle \titlehead \uppertitleback \lowertitleback \subject  m
\frontispiece \frontispieceimage  m
\setpartpreamble \setchapterpreamble  o o m
\deffootnote                   o m m m
\deffootnotemark               m
\RedeclareSectionCommand \DeclareSectionCommand \ProvideSectionCommand  o m @lenient
\RedeclareSectionCommands \DeclareSectionCommands  o m @lenient
\DeclareNewSectionCommand      o m @lenient
\automark                      s o m
\manualmark
\ihead \chead \ohead \ifoot \cfoot \ofoot  s o m
\lehead \cehead \rehead \lohead \cohead \rohead \lefoot \cefoot \refoot \lofoot \cofoot \rofoot  s o m
\clearpairofpagestyles \clearmainofpairofpagestyles \clearplainofpairofpagestyles
\pagemark \headmark
\recalctypearea
\typearea                      o m
\areaset                       o m m
\captionabove \captionbelow    o m
\setcapindent \setcapwidth \setcapmargin  s o m
\dictum                        o m
\raggedsection \sectfont \partformat \chapterformat \sectionformat \autodot
\markleft                      m
\ifthispageodd                 m m
\AfterTOCHead \BeforeStartingTOC \AfterStartingTOC  o m
\addtocentrydefault            m m m
\DeclareTOCStyleEntry \DeclareTOCStyleEntries  o m m
\DeclareNewTOC                 o m @lenient
\setuptoc \unsettoc            m m
\IfChapterUsesPrefixLine       m m
\Ifthispageodd                 m m
\chapterlinesformat \chapterlineswithprefixformat  m m m
\sectionlinesformat \sectioncatchphraseformat  m m m m
\ifstr \Ifstr                  m m m m
{labeling}                     o m
{addmargin} {addmargin*}       o m
{captionbeside}                o m o o o
{captionofbeside}              m
# scrbase's language-dependent names: `\renewcaptionname{english}{\figurename}{Fig.}`
# sets the name when the language is the current one (SPEC §5.7)
\renewcaptionname \newcaptionname \providecaptionname  m m m @larg=1,2
