# kvoptions (SPEC §5.8): key=value package options, executed by the expander
# (`expand/package.rs`): boolean options are `\newif` switches `\if<prefix><key>`,
# string options macros `\<prefix><key>`, set from the package's options by
# `\ProcessKeyvalOptions`.
\SetupKeyvalOptions             m @lenient
\DeclareBoolOption              o m
\DeclareComplementaryOption     m m
\DeclareStringOption            o m o @lenient
\DeclareVoidOption              m m
\DeclareDefaultOption           m
\DisableKeyvalOption            o m m
\ProcessKeyvalOptions \ProcessLocalKeyvalOptions  s g
