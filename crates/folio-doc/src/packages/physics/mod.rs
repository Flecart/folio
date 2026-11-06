//! Physics notation (SPEC §5.8): the `physics` and `braket` packages as folio's own TeX
//! (`physics.tex`, `braket.tex`, spliced after the `\usepackage` by
//! [`Module::preludes`]). Their commands are math macros over amsmath (`\left..\right`
//! delimiters, `\frac`, `\mathrm`, matrices), defined with `\NewDocumentCommand` so the
//! star and the `(..)`/`[..]`/`{..}` argument forms of physics work; the packages'
//! `.sty` files (expl3-style token loops) are never executed. Not modelled: physics'
//! `\sin(x)`-style auto-parenthesised functions, `\tensor`-like index notation, the
//! `[arrowdel]`/`[notrig]` options (D-061).

use super::Module;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["physics", "braket"],
    preludes: &[
        ("physics", include_str!("physics.tex")),
        ("braket", include_str!("braket.tex")),
    ],
    ..Module::EMPTY
};
