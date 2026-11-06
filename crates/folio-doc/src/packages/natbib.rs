//! natbib (SPEC §5.8, §7.1): the author–year and numeric citation commands (`\citet`,
//! `\citep`, `\citeauthor`, ...). Each becomes a `Node::Cite` that keeps its command
//! name; the citation text is made by the bibliography stage (`bib.rs`, the `.bbl`
//! from `folio-bib`), which keys on the name. The kernel keeps `\cite` and `\nocite`
//! (and biblatex's names, which have no module).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["natbib"],
    commands: &[(
        &[
            "citep",
            "citet",
            "citeauthor",
            "citeyear",
            "citealt",
            "citealp",
            "Citet",
            "Citep",
            "citenum",
        ],
        citation,
    )],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/natbib.sig` (generated from here, ADR-0016).
const SIGNATURES: &str = r"\citet \citep \citealt \citealp \citeauthor \citeyear \citeyearpar \citenum \citetext  s o o m @targ=all @lenient
\Citet \Citep \Citealt \Citealp \Citeauthor  s o o m @targ=all
\setcitestyle \bibpunct        o m @targ=all
\bibsection \bibfont \bibhang \bibsep
";

/// `\citet[pre][post]{keys}` and the rest: one citation node.
fn citation(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(cite(b, call));
    true
}
