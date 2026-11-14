//! cleveref (SPEC §5.5): `\cref`, `\Cref`, `\cpageref`, `\crefrange`, `\namecref`,
//! `\labelcref` and their capitalised forms. Each becomes a `Node::Ref` of its
//! `RefKind`; the name and number are filled in by the §7 fixpoint from the label's
//! counter (`typeset/inline.rs`, the reference names of `crefname` defaults). The
//! kernel keeps `\ref`, `\pageref`, `\eqref`; hyperref's `\autoref` and `\nameref` are
//! the kernel's too (one arm).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["cleveref"],
    commands: &[(
        &[
            "cref",
            "Cref",
            "cpageref",
            "Cpageref",
            "crefrange",
            "Crefrange",
            "namecref",
            "nameCref",
            "labelcref",
        ],
        cref,
    )],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/cleveref.sig` (generated from here, ADR-0016).
const SIGNATURES: &str = r"\cref \Cref \cpageref \Cpageref \labelcref \namecref \nameCref \lcnamecref  s m @targ=all @lenient
\crefrange \Crefrange \cpagerefrange \Cpagerefrange  s m m @targ=all @lenient
\crefname \Crefname            m m m @targ=1
\crefformat \Crefformat \crefalias  m m @targ=1
\creflabelformat               m m @targ=1
";

/// `\cref{a,b}`, `\crefrange{a}{b}`, ...: a reference to every key of every braced
/// argument.
fn cref(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let kind = match call.name {
        "cref" => RefKind::Cref,
        "Cref" => RefKind::CrefCap,
        "cpageref" | "Cpageref" => RefKind::CPageRef,
        "crefrange" | "Crefrange" => RefKind::CrefRange,
        "namecref" | "nameCref" => RefKind::NameCref,
        _ => RefKind::LabelCref,
    };
    b.settings.page_reads |= kind == RefKind::CPageRef;
    let mut keys = Vec::new();
    for (i, a) in call.args().iter().enumerate() {
        if a.shape == ArgShape::Brace {
            keys.extend(call.keys(b, i));
        }
    }
    out.push(reference(kind, keys, None));
    true
}
