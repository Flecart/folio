# silence (SPEC §5.8): filters LaTeX warnings and errors, nothing visible; not executed
# (a style's `\WarningFilter`s exceeded the package expansion limits). The commands take
# their arguments and do nothing.
\WarningFilter \ErrorFilter     s o m m @larg=all
\WarningsOn \ErrorsOn           o
\WarningsOff \ErrorsOff         s o
\ActivateWarningFilters \DeactivateWarningFilters \ActivateErrorFilters \DeactivateErrorFilters \ActivateFilters \DeactivateFilters  o
\SafeMode \BoldMode
