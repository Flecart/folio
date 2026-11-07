# LaTeX2e kernel and base classes (article). Format: see sigtable.rs module docs.

# ---- structure -----------------------------------------------------------------
\begin                         - @kind=begin
\end                           - @kind=end
\documentclass                 o m o @kind=documentclass @targ=all @lenient
\usepackage \RequirePackage    o m o @kind=usepackage @targ=all @lenient
\LoadClass                     o m o @kind=documentclass @targ=all @lenient
\ProvidesPackage \ProvidesClass \ProvidesFile  m o @targ=all @lenient @optspace
\NeedsTeXFormat                m o @targ=all @lenient
# NFSS encoding and font declarations (§5.3): accepted; folio's fonts are native
\DeclareTextSymbol \DeclareTextAccent  m m m @name=1 @targ=all @lenient
\DeclareTextCommand \ProvideTextCommand  m m o o m @name=1 @targ=all @lenient
\DeclareTextCommandDefault \ProvideTextCommandDefault  m m @name=1 @targ=all @lenient
\DeclareTextSymbolDefault \DeclareTextAccentDefault \UndeclareTextCommand  m m @name=1 @targ=all @lenient
\DeclareTextComposite \DeclareTextCompositeCommand  m m m m @name=1 @targ=all @lenient
\DeclareFontEncoding \DeclareFontFamily  m m m @targ=all @lenient
\DeclareFontShape              m m m m m m @targ=all @lenient
\DeclareFontSubstitution \DeclareFontEncodingDefaults  m m m m @targ=all @lenient
\DeclareSymbolFont \DeclareErrorFont  m m m m m @targ=all @lenient
\DeclareMathAlphabet            m m m m m @name=1 @targ=all @lenient
\DeclareTextFontCommand         m m @name=1 @targ=all @lenient
\DeclareOldFontCommand          m m m @name=1 @targ=all @lenient
\SetSymbolFont \SetMathAlphabet  m m m m m m @targ=all @lenient
\DeclareSymbolFontAlphabet     m m @targ=all @lenient
\DeclareMathVersion            m @targ=all @lenient
\PackageWarning \PackageInfo \ClassWarning \ClassInfo \PackageError \ClassError  m m @targ=all @lenient
\PackageWarningNoLine \ClassWarningNoLine  m m @targ=all @lenient
\GenericWarning \GenericInfo  m m @targ=all @lenient
\GenericError                   m m m m @targ=all @lenient
# writes to the .aux file (folio has none): nothing is typeset
\protected@write                m m m @targ=all @lenient
\@auxout \@mainaux \@partaux
\DeclareOption                 s m g @transparent
\ExecuteOptions                m
\ProcessOptions                s
\PassOptionsToPackage \PassOptionsToClass  m m @lenient
\AtBeginDocument \AtEndDocument \AtEndOfPackage \AtEndOfClass \AtEndPreamble  m @transparent
\input \include                m @targ=all
\includeonly                   m @targ=all
\InputIfFileExists             m m m @transparent
\IfFileExists                  m m m @transparent
\@ifpackageloaded \@ifclassloaded  m m m @transparent
\@ifpackagewith \@ifclasswith  m m m m @transparent
\@ifundefined                  m m m @transparent @larg=1
\@ifnextchar                   m m m @name=1 @transparent
\@ifstar                       m m @transparent
\@firstofone                   m @transparent
\@firstoftwo \@secondoftwo     m m @transparent
\@gobble                       m
\@gobbletwo                    m m
\@empty \@nil \relax \empty \null \@ehc \@eha \bgroup \egroup
\makeatletter \makeatother \begingroup \endgroup \slash
# package regions inserted by the class-author-subset loader (§5.8)
\FolioPackage                   m m @targ=all @lenient
\FolioEndPackage                m @targ=all
# a contained region of spliced document text (the .bbl; SPEC §10)
\FolioRegion \FolioEndRegion   m @targ=all
\CurrentOption \@currname \@currext
\@startsection                  m m m m m m
\@starttoc                       m
\@setfontsize                   m m m
\@setsize                       m m m m
\@float \@dblfloat              m o
\end@float \end@dblfloat
\@title \@author \@date \@thanks \@maketitle \@makefnmark \@thefnmark \footnoterule
\@plus \@minus \sixt@@n \@m \@M \@MM
\@vpt \@vipt \@viipt \@viiipt \@ixpt \@xpt \@xipt \@xiipt \@xivpt \@xviipt \@xxpt \@xxvpt
\vpt \vipt \viipt \viiipt \ixpt \xpt \xipt \xiipt \xivpt \xviipt \xxpt \xxvpt
\@namedef                       m m @larg=1
\@nameuse                       m @lenient
\g@addto@macro \appto \gappto   m m
# between alignment rows: its vertical space or rule (tabular); elsewhere no effect
\noalign                        m @lenient
# the material as text (the expander, SPEC §4.4)
\detokenize                     m @lenient
# keyval/xkeyval key setting (graphicx and hyperref always load keyval): accepted, no effect
\setkeys                        s o m o m @lenient
\protect \leavevmode \ignorespaces \unskip \noindent \indent \par \endgraf
\nobreak \allowbreak \break
\linebreak \nolinebreak \pagebreak \nopagebreak  o @targ=all
\newpage \clearpage \cleardoublepage \jobname \makeindex \makeglossary
\index \glossary \hyphenation  m @targ=all
\typeout \message  m @targ=all
\centerline \leftline \rightline  m
\enlargethispage               s m @targ=all
\samepage \flushbottom \raggedbottom \onecolumn
\frenchspacing \nonfrenchspacing
\twocolumn                     o
\maketitle \tableofcontents \listoffigures \listoftables
\title \author                 o m
\date \thanks                  m
\and
\today \LaTeX \TeX \LaTeXe \TeXe \fussy \sloppy \@
\appendix \frontmatter \mainmatter \backmatter
\pagestyle \thispagestyle \pagenumbering  m @targ=all
\markboth                      m m
\markright                     m
\leftmark \rightmark
\stop \bye \end@dump \endinput \batchmode \nonstopmode \scrollmode \errorstopmode

# ---- sectioning ----------------------------------------------------------------
\part \section \subsection \subsubsection \paragraph \subparagraph  s o m
\addcontentsline               m m m @targ=1,2
\addtocontents                 m m @targ=1
\contentsline                  m m m
\numberline                    m
\setcounter \addtocounter      m m @targ=all
\stepcounter \refstepcounter   m @targ=all
\newcounter                    m o @targ=all @defcmd=1:the:
\labelformat                   m m @targ=1
\value \arabic \roman \Roman \alph \Alph \fnsymbol  m @targ=all
\counterwithin \counterwithout s m m @targ=all
\@addtoreset                    m m @targ=all
\FolioNotFollowed               m @larg=1
\the                           m
\thepage \thesection \thesubsection \thesubsubsection \theparagraph \thesubparagraph \thepart
\theequation \thefigure \thetable \thefootnote \thempfootnote \theenumi \theenumii \theenumiii \theenumiv
\newlength                     m @targ=all @defcmd=1::
\setlength \addtolength        m m @targ=all
\settowidth \settoheight \settodepth \settototalheight  m m @targ=1
\newsavebox                    m @defcmd=1::
\sbox \savebox                 m o o m @targ=1,2,3
\usebox                        m
\cline                         m @targ=all
\multicolumn                   m m m @targ=1,2
\stretch                       m @targ=all
\fill \hfill \vfill \hline \vline \eject \nullfont \hidewidth \hss \vss \hfil \vfil \hfilneg \vfilneg \dotfill \hrulefill \hrule \vrule

# common lengths and registers
\textwidth \textheight \linewidth \columnwidth \paperwidth \paperheight \hsize \vsize \hoffset \voffset
\parindent \parskip \baselineskip \baselinestretch \topmargin \oddsidemargin \evensidemargin
\marginparwidth \marginparsep \marginparpush \headheight \headsep \footskip \columnsep \columnseprule
\tabcolsep \arraycolsep \arrayrulewidth \doublerulesep \arraystretch \fboxsep \fboxrule
\unitlength \itemsep \topsep \partopsep \leftmargin \rightmargin \labelwidth \labelsep
\itemindent \listparindent \abovedisplayskip \belowdisplayskip \jot \mathindent
\floatsep \textfloatsep \intextsep \dblfloatsep \dbltextfloatsep \topfraction \bottomfraction
\textfraction \floatpagefraction \dbltopfraction \dblfloatpagefraction \footnotesep
\abovecaptionskip \belowcaptionskip
\z@ \p@ \m@ne \@ne \tw@ \thr@@ \@tempdima \@tempdimb \@tempcnta \@tempcntb
\maxdimen \medskipamount \smallskipamount \bigskipamount \parfillskip \lineskip \lineskiplimit
\tolerance \pretolerance \emergencystretch \hbadness \vbadness \hfuzz \vfuzz \clubpenalty
\pdfoutput \pdfminorversion \pdfcompresslevel \pdfobjcompresslevel
# the other integer parameters of TeX, e-TeX and pdfTeX (SPEC §4.4): registers, assigned
# with `\name[=]n` and read nowhere (D-120)
\binoppenalty \relpenalty \doublehyphendemerits \finalhyphendemerits \adjdemerits \mag
\delimiterfactor \showboxbreadth \showboxdepth \pausing \uchyph
\tracingonline \tracingmacros \tracingstats \tracingparagraphs \tracingpages \tracingoutput
\tracinglostchars \tracingcommands \tracingrestores \outputpenalty \maxdeadcycles \hangafter
\floatingpenalty \globaldefs \fam \defaulthyphenchar \defaultskewchar \language \lefthyphenmin
\righthyphenmin \holdinginserts \errorcontextlines \tracingassigns \tracinggroups \tracingifs
\tracingscantokens \tracingnesting \predisplaydirection \lastlinefit \savingvdiscards
\savinghyphcodes \TeXXeTstate \pdfdecimaldigits \pdfimageresolution \pdfpkresolution
\pdfadjustspacing \pdfprotrudechars \pdftracingfonts \pdfuniqueresname \pdfgentounicode
\pdfdraftmode \pdfinclusioncopyfonts \pdfpagebox \pdfforcepagebox \pdfinclusionerrorlevel
\pdfsuppresswarningpagegroup \pdfimagehicolor \pdfimageapplygamma \pdfimagegamma
\pdfprependkern \pdfappendkern \pdfsuppressptexinfo
\widowpenalty \displaywidowpenalty \brokenpenalty \exhyphenpenalty \hyphenpenalty
\interlinepenalty \linepenalty \predisplaypenalty \postdisplaypenalty \looseness
\fontdimen \skip \dimen \count \box \wd \ht \dp
\advance \multiply \divide \numexpr \dimexpr \glueexpr \muexpr \number \romannumeral
\newcount \newdimen \newskip \newtoks \newbox \newwrite \newread \newmuskip \newinsert  m @defcmd=1::
\setbox                        -
\penalty \kern \hskip \vskip \mskip \mkern \raise \lower \moveleft \moveright
\hbox \vbox \vtop              m @targ=all @boxspec
\vcenter                       m

# ---- spacing -------------------------------------------------------------------
\hspace \vspace                s m @targ=all
\addvspace \addpenalty         m @targ=all
\smallskip \medskip \bigskip \smallbreak \medbreak \bigbreak \goodbreak \filbreak
\quad \qquad \enspace \enskip \thinspace \negthinspace \space \nobreakspace
\, \; \: \! \> \  \/ \- \@
\mbox \fbox                    m @targ=all
\strut                         -
\makebox \framebox             d() o o m @targ=all
\shortstack                    o m @targ=all
\doi                           v
\parbox                        o o o m m @targ=all
\raisebox                      m o o m @targ=all
\rule                          o m m @targ=all
\phantom \hphantom \vphantom   m
\smash                         o m

# ---- text symbols, accents and fonts -----------------------------------------------
\\                            s o @kind=rowend @targ=all
\newline
\tabularnewline                o @kind=rowend @targ=all
\cr \crcr                      - @kind=rowend
\# \$ \% \& \_ \{ \}
\textbackslash \textasciitilde \textasciicircum \textbar \textless \textgreater
\textbullet \textendash \textemdash \textquoteleft \textquoteright \textquotedblleft
\textquotedblright \textellipsis \textregistered \texttrademark \textcopyright
\textsection \textparagraph \textdagger \textdaggerdbl \textperiodcentered \textvisiblespace
\textunderscore \textbraceleft \textbraceright \textdollar \textsterling \textexclamdown
\textquestiondown \textordfeminine \textordmasculine \guillemotleft \guillemotright
\quotedblbase \quotesinglbase \guilsinglleft \guilsinglright
\ldots \dots \cdots \S \P \dag \ddag \copyright \pounds \aa \AA \ae \AE \oe \OE \o \O \l \L \ss \SS \i \j
\' \` \^ \" \~ \= \. \u \v \H \c \d \b \t \r \k  m
\textbf \textit \textsl \textsc \texttt \textsf \textrm \textup \textmd \textnormal \emph \underline \textsuperscript \textsubscript  m @targ=all
\bfseries \itshape \slshape \scshape \ttfamily \sffamily \rmfamily \upshape \mdseries \normalfont \em
\bf \it \sl \sc \tt \sf \rm \cal \mit
\tiny \scriptsize \footnotesize \small \normalsize \large \Large \LARGE \huge \Huge
\fontsize                      m m @targ=all
\fontfamily \fontseries \fontshape \fontencoding  m @targ=all
\selectfont \usefont           -
\rmdefault \sfdefault \ttdefault \familydefault \seriesdefault \shapedefault \encodingdefault \bfdefault \mddefault \itdefault \sldefault \scdefault \updefault
\linespread                    m @targ=all
\centering \raggedright \raggedleft
# the environments as declarations (`{\flushleft ..}`, `\center .. \endcenter`)
\flushleft \flushright \center \endflushleft \endflushright \endcenter
\extracolsep                   m
\symbol                        m @targ=all
\char                          -
\unichar                       m
\uppercase \lowercase \MakeUppercase \MakeLowercase \MakeTitlecase  m

# ---- references, notes, bibliography --------------------------------------------
\label                         m @targ=all @lenient
# hyperref's `\ref*` (no link) is accepted everywhere
\ref \pageref                  s m @targ=all @lenient
\footnote \footnotetext        o m @targ=1
\footnotemark                  o @targ=all
\marginpar                     o m @targ=all
\reversemarginpar \normalmarginpar  -
\cite                          o m @targ=all @lenient
# url's `\url` is always known: a `.bbl`'s `\providecommand{\url}` then keeps it (§5.8)
\url                           v
# and hyperref's `\href`: `.bbl` files of styles that load hyperref (ACL's) use it
\href                          o v m @targ=1
\nocite                        m @targ=all @lenient
\bibliography \bibliographystyle  m @targ=all @lenient
\bibitem                       o m @targ=2 @lenient
\newblock
\caption                       o m
\listoffiguresname \listtablename \contentsname \refname \bibname \indexname \figurename \tablename \partname \chaptername \appendixname \abstractname

# ---- lists and environments --------------------------------------------------------
\item                          o
{document}                     -
{itemize} {enumerate}          -
{description}                  -
{list}                         m m
{trivlist}                     -
{center} {flushleft} {flushright} {quote} {quotation} {verse} {titlepage} {abstract}
{minipage}                     o o o m @targ=all
{figure} {figure*} {table} {table*}  o @targ=all @optspace
{tabular}                      o m @align @targ=all
{tabular*}                     m o m @align @targ=all
{array}                        o m @mathenv @align @targ=all
{eqnarray} {eqnarray*}         - @mathenv @align
{equation} {displaymath}  - @mathenv
{math}                         - @mathenv
{thebibliography}              m @targ=all
{picture}                      r() d() @targ=all
# picture mode (folio-doc packages/picture, SPEC §5.4)
\put                           r() m @targ=all
\multiput                      r() r() m m @targ=all
\line \vector                  r() m
\circle                        s m
\oval                          r() o
\dashbox                       m r() o m @targ=all
\qbezier                       o r() r() r()
\thinlines \thicklines         -
\linethickness                 m
{verbatim} {verbatim*}         - @verbatim
\verbatim \endverbatim         # in a user verbatim environment's code (§2.5)
\string                        # the next command's name as text (§4.4)
{filecontents} {filecontents*} o m @verbatim @targ=all
{comment}                      - @comment
{lrbox}                        m
{sloppypar}                    -
{tiny} {scriptsize} {footnotesize} {small} {normalsize} {large} {Large} {LARGE} {huge} {Huge}  -
{bfseries} {mdseries} {itshape} {slshape} {scshape} {upshape} {ttfamily} {sffamily} {rmfamily} {normalfont} {em}  -
{theindex}                     -
\verb                          s v
\newtheorem                    s m o m o @targ=all @defenv=2:o
\theoremstyle                  m @targ=all
\newenvironment                - @def=newenvironment
\renewenvironment              - @def=renewenvironment
\NewDocumentEnvironment        - @def=newdocenv
\RenewDocumentEnvironment      - @def=renewdocenv
\ProvideDocumentEnvironment    - @def=providedocenv
\DeclareDocumentEnvironment    - @def=declaredocenv

# ---- definitions (§4.1) ------------------------------------------------------------
\newcommand                    - @def=newcommand
\renewcommand                  - @def=renewcommand
\providecommand                - @def=providecommand
\DeclareRobustCommand          - @def=robustcommand
\NewDocumentCommand            - @def=newdoccommand
\RenewDocumentCommand          - @def=renewdoccommand
\ProvideDocumentCommand        - @def=providedoccommand
\DeclareDocumentCommand        - @def=declaredoccommand
\NewExpandableDocumentCommand  - @def=newdoccommand
\DeclareExpandableDocumentCommand  - @def=declaredoccommand
\def                           - @def=def
\gdef                          - @def=gdef
\edef                          - @def=edef @unsupported=edef
\xdef                          - @def=xdef @unsupported=edef
\let                           - @def=let
\global                        - @kind=global
\long \outer \protected
\newif                         - @def=newif
\DeclareMathOperator           - @def=mathop
\IfBooleanTF \IfValueTF \IfNoValueTF  m m m @transparent
\IfBooleanT \IfBooleanF \IfValueT \IfValueF \IfNoValueT \IfNoValueF  m m @transparent
\BooleanTrue \BooleanFalse \NoValue
\SplitList                     m
\ProcessList                   m m
\ensuremath                    m @marg=all

# ---- conditionals (§4.4) -----------------------------------------------------------
\iftrue                        - @kind=iftrue
\iffalse                       - @kind=iffalse
\else                          - @kind=else
\or                            - @kind=or
\fi                            - @kind=fi
\ifvmode \ifhmode \ifmmode    - @kind=ifmode
\ifnum \ifdim \ifodd \if \ifcat \ifcase \ifinner \ifvoid \ifhbox \ifvbox \ifeof \iffontchar \ifincsname  - @kind=ifprim @unsupported=primitiveif
\ifdefined                     - @kind=ifdefined
\ifcsname                      - @kind=ifcsname
\ifx                           - @kind=ifx

# ---- §9.3 unsupported -------------------------------------------------------------
\catcode \lccode \uccode \sfcode \mathcode \delcode \obeyspaces \obeylines \active \ExplSyntaxOn \ExplSyntaxOff \dospecials \endlinechar \escapechar \newlinechar  - @unsupported=catcode
\expandafter                   - @unsupported=expandafter
\csname \endcsname             - @unsupported=csname
\noexpand \unexpanded          - @unsupported=noexpand
\output                        - @unsupported=output
\vsplit \lastbox               - @unsupported=box
\loop                          - @unsupported=loop
\repeat                        - @kind=fi @unsupported=loop
\afterassignment \aftergroup \futurelet \meaning \scantokens \everyeof \everypar \everymath \everydisplay \everyhbox \everyvbox \everycr \toks \immediate \openout \closeout \read \openin \closein \special \mark \marks \insert \vadjust \halign \valign \omit \span \errmessage  - @unsupported=primitive
# `\write<stream>{text}`: the text goes to a file, never to the page (§9.3)
\write                         m m @lenient @unsupported=primitive

# ---- math (kernel) -------------------------------------------------------------------
\( \) \[ \]
\left                          - @kind=left
\right                         - @kind=right
\middle                        - @kind=middle
\limits                        - @kind=limits
\nolimits                      - @kind=nolimits
\displaylimits
\frac                          m m @math
\sqrt                          o m @math
\over \atop \choose \above     - @math
\displaystyle \textstyle \scriptstyle \scriptscriptstyle  - @math
\mathrm \mathit \mathbf \mathsf \mathtt \mathcal \mathnormal  m @math
\boldmath \unboldmath
\overline \underline \overbrace \underbrace \widehat \widetilde \overrightarrow \overleftarrow  m @math
\hat \check \tilde \acute \grave \dot \ddot \breve \bar \vec \mathring  m @math
\stackrel                      m m @math
\mathop \mathbin \mathrel \mathopen \mathclose \mathpunct \mathord \mathinner  m @math
\big \Big \bigg \Bigg \bigl \Bigl \biggl \Biggl \bigr \Bigr \biggr \Biggr \bigm \Bigm \biggm \Biggm  m @math
\mathstrut \nonumber \notag    -
\sqrtsign                      m @math
\nonscript \m@th               - @math
\mathellipsis                  - @ord
\llap \rlap                    m
\pmod                          m @math
\bmod
\mathchoice                    m m m m @math
\operatorname                  s m @math
# Greek
\alpha \beta \gamma \delta \epsilon \varepsilon \zeta \eta \theta \vartheta \iota \kappa \lambda \mu \nu \xi \pi \varpi \rho \varrho \sigma \varsigma \tau \upsilon \phi \varphi \chi \psi \omega  - @ord
\Gamma \Delta \Theta \Lambda \Xi \Pi \Sigma \Upsilon \Phi \Psi \Omega  - @ord
# ordinary symbols
\aleph \hbar \imath \jmath \ell \wp \Re \Im \partial \infty \prime \emptyset \nabla \top \bot \angle \triangle \forall \exists \neg \lnot \flat \natural \sharp \clubsuit \diamondsuit \heartsuit \spadesuit \surd \backslash \| \mho \Box \Diamond \cdotp \ldotp \colon \vdots \ddots  - @ord
# large operators
\sum \prod \coprod \int \oint \bigcap \bigcup \bigsqcup \bigvee \bigwedge \bigodot \bigotimes \bigoplus \biguplus \smallint  - @op
\intop \ointop                 - @op
\arccos \arcsin \arctan \arg \cos \cosh \cot \coth \csc \deg \det \dim \exp \gcd \hom \inf \ker \lg \lim \liminf \limsup \ln \log \max \min \Pr \sec \sin \sinh \sup \tan \tanh  - @op
# binary operators
\pm \mp \times \div \cdot \ast \star \circ \bullet \cap \cup \uplus \sqcap \sqcup \vee \wedge \land \lor \setminus \wr \diamond \bigtriangleup \bigtriangledown \triangleleft \triangleright \lhd \rhd \unlhd \unrhd \oplus \ominus \otimes \oslash \odot \bigcirc \dagger \ddagger \amalg  - @bin
# relations
\leq \le \geq \ge \equiv \models \prec \succ \sim \perp \preceq \succeq \simeq \mid \ll \gg \asymp \parallel \subset \supset \approx \bowtie \subseteq \supseteq \cong \Join \sqsubset \sqsupset \neq \ne \smile \sqsubseteq \sqsupseteq \doteq \frown \in \ni \notin \propto \vdash \dashv \owns \not  - @rel
\leftarrow \gets \Leftarrow \rightarrow \to \Rightarrow \leftrightarrow \Leftrightarrow \mapsto \hookleftarrow \leftharpoonup \leftharpoondown \rightleftharpoons \longleftarrow \Longleftarrow \longrightarrow \Longrightarrow \longleftrightarrow \Longleftrightarrow \longmapsto \hookrightarrow \rightharpoonup \rightharpoondown \leadsto \uparrow \Uparrow \downarrow \Downarrow \updownarrow \Updownarrow \nearrow \searrow \swarrow \nwarrow \iff  - @rel
# delimiters
\{ \lbrace \langle \lfloor \lceil \lgroup \lmoustache  - @open
\} \rbrace \rangle \rfloor \rceil \rgroup \rmoustache  - @close
\vert \Vert \arrowvert \Arrowvert \bracevert  - @ord
\lbrack                        - @open
\rbrack                        - @close
# the mark and label hooks of the standard classes (redefined by documents)
\chaptermark \sectionmark \subsectionmark  m
\descriptionlabel              m
