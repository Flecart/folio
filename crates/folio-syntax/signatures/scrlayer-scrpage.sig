# scrlayer-scrpage (SPEC §5.8): KOMA-Script's head and foot fields; not executed. The field
# commands take their arguments and set nothing; `\pagestyle{scrheadings}`/`{scrplain}` are
# KOMA-Script's `headings`/`plain` (typeset/pages.rs).
\ihead \chead \ohead \ifoot \cfoot \ofoot  s o m
\lehead \cehead \rehead \lohead \cohead \rohead  s o m
\lefoot \cefoot \refoot \lofoot \cofoot \rofoot  s o m
\automark  s o m
\manualmark \clearpairofpagestyles \clearscrheadfoot \clearscrheadings \clearscrplain
\setheadsepline \setfootsepline  o m
\setheadtopline \setfootbotline  o m
\deftripstyle  m o o m m m m m m
\pagemark \headmark
