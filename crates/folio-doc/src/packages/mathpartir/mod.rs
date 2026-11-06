//! mathpartir (SPEC §5.8): `\inferrule` and the `mathpar` display as folio's own TeX
//! (`mathpartir.tex`, spliced after the `\usepackage` by [`Module::preludes`]): a rule is
//! a `\dfrac` of its premises over its conclusion, `mathpar` a display whose rules are
//! separated by `\and` (a `\qquad` in math, `folio-math`). The rule's options
//! (`[right=$\Pi$]`) go to `\FolioGobble`, a lenient argument that prints nothing, so
//! the `$` in them is no error. The package's `.sty` (box-measuring line packing) is
//! never executed; premises are stacked, not packed side by side, and rule names are not
//! printed (D-083).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["mathpartir"],
    preludes: &[("mathpartir", include_str!("mathpartir.tex"))],
    commands: &[(&["FolioGobble"], gobble)],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/mathpartir.sig`, generated from here (ADR-0016).
const SIGNATURES: &str = r"\FolioGobble  m @lenient
";

/// `\FolioGobble{options}`: nothing.
fn gobble(_b: &mut Builder<'_>, _call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    true
}
