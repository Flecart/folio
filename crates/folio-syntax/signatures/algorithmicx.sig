# algorithmicx, algpseudocode, algcompatible (SPEC §5.8): their commands are folio's TeX
# layer (folio-doc packages/algorithmic/*.tex); these are the native layout primitives
# and the definers
{algorithmic}                  o
\FolioAlgLine \FolioAlgOpen \FolioAlgClose
\FolioAlgItem \FolioAlgEnd     m
\algnewcommand                 - @def=newcommand
\algrenewcommand               - @def=renewcommand
\algstore \algrestore          s m @targ=all @lenient
\alglanguage \algnewlanguage   m @targ=all @lenient
\algnotext                     o m @targ=all @lenient
\algtext                       s o m @targ=all @lenient
\algrenewtext                  o m o m @targ=all @lenient
