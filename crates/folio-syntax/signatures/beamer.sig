# beamer (native class module, folio-doc beamer/, ADR-0014; also beamerarticle). Overlay
# specifications are `d<>` arguments: commands that take one in beamer are redeclared here
# with it, in beamer's order.

# ---- frames -------------------------------------------------------------------------
# \begin{frame}<overlay>[<default overlay>][options]{title}{subtitle}
{frame}                         d<> o o g g @targ=all @optspace
\frame                          d<> o o m @targ=all @optspace
\againframe                     d<> o o m @targ=all @lenient
\frametitle                     d<> o m @targ=all @optspace
\framesubtitle                  d<> m @targ=all
\framezoom                      d<> d<> o d() d() @lenient
\framebreak \noframebreak
\pause                          o
\appendix
# ---- overlays -------------------------------------------------------------------------
\only                           d<> m d<> @optspace
\uncover \visible \invisible    d<> m @optspace
\onslide                        t+ s d<> @targ=all
\alt                            d<> m m d<> @optspace
\temporal                       d<> m m m
\alert \structure               d<> m
\beamerdefaultoverlayspecification  m @targ=all @lenient
\setbeamercovered               m @targ=all @lenient
\mode                           s d<> g @targ=all @optspace
\resetcounteronoverlays \resetcountonoverlays  m @targ=all
{onlyenv} {uncoverenv} {visibleenv} {invisibleenv} {alertenv} {structureenv}  d<> @targ=all
{altenv}                        d<> m m m m d<> @targ=all
{actionenv}                     d<> @targ=all
# overlay-aware versions of kernel and package commands
\item                           d<> o d<> @targ=all @optspace
\textbf \textit \textsl \textsc \texttt \textsf \textrm \textup \textmd \textnormal \emph  d<> m @targ=all
\color                          d<> o m @targ=all
\textcolor                      d<> o m m @targ=1,2,3,4
\includegraphics                d<> s o o m @targ=all @lenient
\hyperlink                      d<> m m d<> @targ=1,2,3
\label                          d<> m @targ=all @lenient
\footnote                       d<> o m @targ=2,3
\section \subsection \subsubsection  d<> s o m @targ=all
# ---- title data -----------------------------------------------------------------------
\title \author \subtitle \institute \date  o m @targ=all @optspace
\subject \keywords \logo \titlegraphic  m @targ=all
\inst                           m @targ=all
\titlepage
# ---- structure and navigation -----------------------------------------------------------
\tableofcontents                o @targ=all @lenient
\AtBeginSection \AtBeginSubsection \AtBeginSubsubsection \AtBeginPart \AtBeginLecture  o m @transparent @optspace
\AtBeginNote \AtEndNote         m @transparent
\lecture                        o m m @targ=all
\partpage \sectionpage \subsectionpage
\note                           d<> o m @targ=all @optspace
{note}                          d<> o @targ=all
\insertframenumber \inserttotalframenumber \insertframetitle \insertframesubtitle
\insertsection \insertsubsection \insertsectionnumber \insertsubsectionnumber
\inserttitle \insertsubtitle \insertauthor \insertinstitute \insertdate \insertlogo
\insertshorttitle \insertshortauthor \insertshortinstitute \insertshortdate \insertshortsubtitle  o @targ=all @lenient
\inserttitlegraphic \insertpagenumber \insertslidenumber \insertpart \insertpartnumber
\insertsectionhead \insertsubsectionhead
\insertslidenavigationsymbol \insertframenavigationsymbol \insertsubsectionnavigationsymbol
\insertsectionnavigationsymbol \insertdocnavigationsymbol \insertbackfindforwardnavigationsymbol
\insertlecture \insertshortlecture \insertshortpart \insertpresentationstartpage \insertpresentationendpage
\insertappendixstartpage \insertappendixendpage \insertdocumentstartpage \insertdocumentendpage
\insertframestartpage \insertframeendpage \insertvrule \inserthrule
\inserttocsection \inserttocsectionnumber \inserttocsubsection \inserttocsubsectionnumber
\insertenumlabel \insertsubenumlabel \insertsubsubenumlabel \insertblocktitle
\insertcaption \insertcaptionname \insertcaptionnumber \insertcontinuationtext
\insertfootnotetext \insertfootnotemark \insertnote \insertnotesnumber
\inserttheoremname \inserttheoremnumber \inserttheoremaddition \inserttheoremheadfont
\inserttheorempunctuation \inserttheoremblockenv \insertgotosymbol \insertskipsymbol
\insertreturnsymbol \insertdescriptionitem \insertsectionheadnumber
\insertsubsectionheadnumber
\hyperlinkslideprev \hyperlinkslidenext \hyperlinkframestart \hyperlinkframeend
\hyperlinkpresentationstart \hyperlinkpresentationend \hyperlinkdocumentstart
\hyperlinkdocumentend \hyperlinkappendixstart \hyperlinkappendixend  m @targ=all
\beamergotobutton \beamerbutton \beamerskipbutton \beamerreturnbutton  m @targ=all
# ---- local structure ------------------------------------------------------------------
{itemize}                       o @targ=all @lenient
{enumerate}                     o o @targ=all @lenient
{description}                   o o @targ=all @lenient
{block} {alertblock} {exampleblock}  d<> m d<> @targ=all
{columns}                       o @targ=all @lenient
{column}                        o m @targ=all
\column                         o m @targ=all
{beamercolorbox}                o m @targ=all @lenient
{beamerboxesrounded}            o m @targ=all @lenient
{theorem} {corollary} {definition} {definitions} {fact} {example} {examples} {lemma} {problem} {solution}  d<> o d<> @targ=all
{proof}                         d<> o d<> @targ=all
# ---- themes, templates, colours, fonts ------------------------------------------------
\usetheme \usecolortheme \usefonttheme \useinnertheme \useoutertheme  o m @targ=all @lenient @optspace
\setbeamercolor                 s m m @targ=all @lenient @optspace
\usebeamercolor                 s o m @targ=all @lenient @optspace
\ifbeamercolorempty             o m m m @targ=all @lenient
\setbeamerfont                  s m m @targ=all @lenient @optspace
\usebeamerfont                  s m @targ=all @lenient
\setbeamertemplate              m o o g @targ=all @lenient @optspace
\addtobeamertemplate            m m m @targ=all @lenient @optspace
\defbeamertemplate              s m m o o m o @targ=all @lenient @optspace
\defbeamertemplatealias \defbeamertemplateparent  m m m @targ=all @lenient
\usebeamertemplate              s s s m @targ=all @lenient
\setbeamersize                  m @targ=all @lenient
\setbeameroption                m @targ=all @lenient
\usebackgroundtemplate          m @targ=all
\beamertemplatenavigationsymbolsempty \beamertemplatenavigationsymbolshorizontal \beamertemplatenavigationsymbolsvertical
\beamertemplatetransparentcovered \beamertemplatetransparentcovereddynamic \beamertemplatesolidbackgroundcolor  o
\beamertemplateshadingbackground \beamertemplategridbackground  o m m
\beamertemplateballitem \beamertemplatecircleitem \beamertemplatetriangleitem \beamertemplatedotitem
\beamertemplatebookbibitems \beamertemplatearticlebibitems \beamertemplatetextbibitems \beamertemplatelargetitlepage \beamertemplateboldpartpage \beamertemplatenumberedcirclesectiontoc
\pgfdeclareimage                o m m @targ=all @lenient
\pgfuseimage                    m @targ=all
\pgfimage                       o m @targ=all @lenient
\opaqueness                     d<> m
\DeclareOptionBeamer            m o @transparent
\ExecuteOptionsBeamer           m
\ProcessOptionsBeamer           s
\translate                      o m @targ=all
\ExampleInline \BeispielInline  m @targ=all
\donotcoloroutermaths \donotcolorouterdisplaymaths \beamerbasecolorhook
\beamerdefaultslideinframe
# helpers of folio's shipped theme files (folio-doc beamer/themes/)
\folio@sidebartheme \folio@framesubtitle \folio@framesubtitlebox \folio@shortinstitute \folio@compress \folio@serif
\folio@themeoptions             m m @targ=all @lenient
\beamer@framewidth \beamer@leftmargin \beamer@rightmargin \beamer@sidebarwidth
{overprint}                     o @targ=all
\folio@maketitleframe
\insertnavigation \insertverticalnavigation \insertsectionnavigation \insertsubsectionnavigation  m @targ=all @lenient
\insertsectionnavigationhorizontal \insertsubsectionnavigationhorizontal  m m m @targ=all @lenient
