# xkeyval (SPEC §5.8): boolean keys of package options, executed by the expander
# (`expand/package.rs`): `\define@boolkey{fam}[mp]{key}[default]{code}` declares the
# switch `\if<mp><key>` (false), set from the package's options by `\ProcessOptionsX`.
\define@boolkey                 o m o m o m
\define@choicekey               s o m m o m o m @lenient
\define@boolkeys                o m o m o
\ProcessOptionsX                s o
