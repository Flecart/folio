# algorithm2e (SPEC §5.8): its keywords and blocks are folio's TeX layer (folio-doc
# packages/algorithmic/algorithm2e.tex); these are the float, the layout primitives
# and the setting commands (accepted; the switches are read natively)
{algorithm} {algorithm*}       o @targ=all @optspace
\FolioAlgLine \FolioAlgOpen \FolioAlgClose \FolioAlgStop \FolioAlgBlank
\FolioAlgItem \FolioAlgEnd     m
\DontPrintSemicolon \PrintSemicolon \LinesNumbered \LinesNumberedHidden \LinesNotNumbered
\SetAlgoNoEnd \SetAlgoVlined \SetAlgoLined \SetAlgoNoLine \SetAlgoShortEnd \SetAlgoLongEnd
\ResetInOut \SetAlgoHangIndent \SetAlgoNoHangIndent \nl \Indp \Indm \listofalgorithmes
\SetKwSty \SetFuncSty \SetArgSty \SetDataSty \SetCommentSty \SetProgSty \SetNlSty  m @targ=all @lenient
\SetAlCapFnt \SetAlCapNameFnt \SetAlCapSty \SetAlCapNameSty \SetAlFnt \SetAlTitleFnt m @targ=all @lenient
\SetAlgoNlRelativeSize \SetAlgoCaptionSeparator \SetAlgoSkip \SetAlgoInsideSkip m @targ=all @lenient
\SetNlSkip \IncMargin \DecMargin \SetVlineSkip \RestyleAlgo \SetEndCharOfAlgoLine m @targ=all @lenient
\SetVline                      m @targ=all @lenient
\SetInd \SetAlgoRefName        m m @targ=all @lenient
\SetAlgorithmName              m m m @targ=all @lenient
\SetKwInOut \SetKwInput \SetKw \SetKwData \SetKwFunction m m @targ=all @lenient
\SetKwProg                     m m m m @targ=all @lenient
\SetKwBlock                    m m m @targ=all @lenient
\SetKwIF                       m m m m m m m m @targ=all @lenient
\SetKwFor                      m m m m @targ=all @lenient
\SetKwRepeat                   m m m @targ=all @lenient
\SetKwSwitch                   m m m m m m m m m @targ=all @lenient
\tcp \tcc                      s o m @targ=3
