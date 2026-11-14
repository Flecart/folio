//! varioref (SPEC §5.5, §5.8): `\vref`, `\vpageref` (and `\Vref`, `\Vpageref`).
//! Each becomes a `Node::Ref` of kind `VRef`/`VPageRef` whose keys are the label and an
//! anchor placed at the call, so the §7 fixpoint knows both pages; the English texts
//! (`\reftextcurrent`, `\reftextfaceafter`, .. alternating with `\reftextvario` on the
//! call count, `on page N` farther away) are chosen by `typeset/inline.rs::vpageref`.
//! The package's `.sty` is not executed. Not modelled: `\vrefrange`/`\vpagerefrange` (their pages are
//! the range's plain `\pageref`s), the other languages, `\fullref`.

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["varioref"],
    commands: &[
        (&["vref", "Vref"], vref),
        (&["vpageref", "Vpageref"], vpageref),
        (&["vrefrange", "vpagerefrange", "fullref"], range),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/varioref.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`):
/// one line per command or `{environment}`, its xparse signature and flags
/// (`folio-syntax/src/sigtable.rs`).
const SIGNATURES: &str = r"\vref \Vref  s o m @targ=all @lenient
\vpageref \Vpageref  s o o m @targ=all @lenient
\vrefrange \vpagerefrange  s o m m @targ=all @lenient
\fullref  m @targ=all @lenient
\reftextfaceafter \reftextfacebefore \reftextafter \reftextbefore \reftextcurrent  -
";

/// The calls so far: each places its own anchor (`\label{\the\c@vrcnt @vr}`).
#[derive(Default)]
struct VarioState {
    calls: u32,
}

fn here_anchor(b: &mut Builder<'_>) -> String {
    b.settings.page_reads = true;
    let st = state::<VarioState>(b);
    st.calls += 1;
    format!("@vr{}", st.calls)
}

/// `\vref{key}`: `~\ref{key}` and, when the label is on another page, the page text.
fn vref(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let key = call.text(b, 2).unwrap_or_default();
    let here = here_anchor(b);
    out.push(Node::Anchor(here.clone()));
    out.push(reference(RefKind::VRef, vec![key, here], None));
    true
}

/// `\vpageref[same][other]{key}`: `same` (default `\reftextcurrent`) when the label is
/// on this page, else `other` and the page text.
fn vpageref(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let key = call.text(b, 3).unwrap_or_default();
    let same = call.given(1).then(|| call.content(b, 1));
    let here = here_anchor(b);
    out.push(Node::Anchor(here.clone()));
    out.push(reference(RefKind::VPageRef, vec![key, here], same));
    true
}

/// `\vrefrange{a}{b}`, `\vpagerefrange`, `\fullref`: the references with their pages.
fn range(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.settings.page_reads = true;
    let keys: Vec<String> = if call.name == "fullref" {
        vec![call.text(b, 0).unwrap_or_default()]
    } else {
        vec![
            call.text(b, 2).unwrap_or_default(),
            call.text(b, 3).unwrap_or_default(),
        ]
    };
    let page = |k: &str| reference(RefKind::PageRef, vec![k.to_string()], None);
    if call.name != "vpagerefrange" {
        out.push(reference(RefKind::Ref, vec![keys[0].clone()], None));
        if let Some(k) = keys.get(1) {
            out.push(Node::Text("\u{2013}".into()));
            out.push(reference(RefKind::Ref, vec![k.clone()], None));
        }
        out.push(Node::Space);
    }
    out.push(Node::Text("on page".into()));
    out.push(Node::Space);
    out.push(page(&keys[0]));
    if let Some(k) = keys.get(1) {
        out.push(Node::Text("\u{2013}".into()));
        out.push(page(k));
    }
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    /// SPEC §5.5: `\vref` to a label on the same page is the number alone; `\vpageref`
    /// on the same page says "on the current page" on an even call (`\reftextvario`);
    /// neither leaks its arguments.
    #[test]
    fn s5_5_varioref_same_page() {
        let c = compile(
            r"\documentclass{article}\usepackage{varioref}\begin{document}
\section{A}\label{s} See \vref{s} and text \vpageref{s}. And \vpageref[\unskip]{s}.
\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("See 1 and"), "{t}");
            assert!(t.contains("text on the current page."), "{t}");
            assert!(t.contains("And."), "{t}");
        }
    }
}
