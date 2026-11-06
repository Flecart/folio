//! natbib (SPEC §5.8, §7.1): the author–year and numeric citation commands (`\citet`,
//! `\citep`, `\citeauthor`, ...). Each becomes a `Node::Cite` that keeps its command
//! name; the citation text is made by the bibliography stage (`bib.rs`, the `.bbl`
//! from `folio-bib`), which keys on the name. The kernel keeps `\cite` and `\nocite`
//! (and biblatex's names, which have no module).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["natbib"],
    commands: &[
        (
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
        ),
        (&["setcitestyle"], setcitestyle),
        (&["bibpunct"], bibpunct),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/natbib.sig` (generated from here, ADR-0016).
const SIGNATURES: &str = r"\citet \citep \citealt \citealp \citeauthor \citeyear \citeyearpar \citenum \citetext  s o o m @targ=all @lenient
\Citet \Citep \Citealt \Citealp \Citeauthor  s o o m @targ=all
\setcitestyle  m @targ=all
\bibpunct  o m m m m m m @targ=all
\bibsection \bibfont \bibhang \bibsep
";

/// `\setcitestyle{keys}`: recorded in order; any call makes natbib gobble
/// `\bibliographystyle`'s punctuation (`\NAT@@setcites`, SPEC §7.1).
fn setcitestyle(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let v = call.source(b, 0).unwrap_or_default();
    for (k, v) in crate::keyval::pairs(&v) {
        let v = crate::keyval::strip_braces(&v).to_string();
        b.settings.bib.cite_style.push((k.trim().to_string(), v));
    }
    true
}

/// `\bibpunct[note sep]{open}{close}{sep}{mode}{ay sep}{yy sep}`: the same as the
/// `\setcitestyle` keys `open`, `close`, `citesep`, `mode`, `aysep`, `yysep`.
fn bibpunct(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let keys = ["open", "close", "citesep", "mode", "aysep", "yysep"];
    let vals: Vec<String> = (1..=6)
        .map(|i| call.source(b, i).unwrap_or_default())
        .collect();
    for (k, v) in keys.into_iter().zip(vals) {
        b.settings.bib.cite_style.push((k.to_string(), v));
    }
    true
}

/// `\citet[pre][post]{keys}` and the rest: one citation node.
fn citation(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(cite(b, call));
    true
}
