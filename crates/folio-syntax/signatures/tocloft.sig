# tocloft (SPEC §5.8): the layout of the lists of contents; not executed (folio sets the
# lists natively, typeset/blocks.rs::list_of). The commands take their arguments and set
# nothing; its fonts and skips are not modelled.
\cftsetindents                  m m m
\cftsetpnumwidth \cftsetrmarg   m
\cftpagenumbersoff \cftpagenumberson  m
\cftaddtitleline                m m m m
\cftaddnumtitleline             m m m m m
\cftlocalchange                 m m m
\newlistof                      o m m m
\newlistentry                   o m m m
\cftchapterprecis \cftchapterprecishere \cftchapterprecistoc  m
\listoflistings                 -
