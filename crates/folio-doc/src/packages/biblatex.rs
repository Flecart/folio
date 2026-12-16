//! biblatex (SPEC §7.1, D-211): the argument signatures of its document commands, so
//! that `\printbibliography[heading=none]` or `\textcite[p.~3]{key}` parse as commands.
//! The bibliography itself is the document's biblatex `.bbl` read by `biblatex.rs`
//! (spliced at the first `\printbibliography`, `build/bib.rs`); citations are the
//! kernel's (`build/bib.rs::is_cite_command`). Style customisation (`\DeclareFieldFormat`,
//! `\renewbibmacro`, ...) is accepted and ignored.

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["biblatex"],
    commands: &[(
        &[
            "ExecuteBibliographyOptions",
            "DeclareFieldFormat",
            "DeclareNameAlias",
            "renewbibmacro",
            "AtEveryBibitem",
            "defbibheading",
            "DeclareLanguageMapping",
            "DefineBibliographyStrings",
        ],
        ignore,
    )],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/biblatex.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\printbibliography  o
\printbibheading  o
\addbibresource  o m @targ=all
\textcite \parencite \autocite \footcite \smartcite \supercite \Textcite \Parencite \Autocite \fullcite  s o o m @targ=all @lenient
\ExecuteBibliographyOptions  o m @targ=all
\DeclareFieldFormat  o m m @targ=all
\DeclareNameAlias  m m @targ=all
\renewbibmacro  s m m @targ=all
\AtEveryBibitem  m @targ=all
\defbibheading  m o m @targ=all
\DeclareLanguageMapping  m m @targ=all
\DefineBibliographyStrings  m m @targ=all
\bibitemsep \bibnamesep \bibinitsep \bibparsep \biblabelsep
";

/// Style customisation: accepted, no output.
fn ignore(_b: &mut Builder<'_>, _call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    true
}
