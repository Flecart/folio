//! soul (SPEC §5.8, D-092): the commands as folio's own TeX (`soul.tex`, spliced
//! after the `\usepackage` by [`Module::preludes`]). soul.sty typesets its argument
//! syllable by syllable (a token loop outside the class-author subset); folio sets the
//! text, so it breaks across lines like ordinary text: `\hl`, `\ul`, `\st` keep the text
//! without the highlight, underline or strike, `\so` without the letter spacing,
//! `\caps` in small capitals; the colour and setup commands are accepted.

use super::Module;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["soul"],
    preludes: &[("soul", include_str!("soul.tex"))],
    ..Module::EMPTY
};
