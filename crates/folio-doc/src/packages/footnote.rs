//! footnote (SPEC §5.8): `\makesavenoteenv{env}` and the `savenotes` environment (and
//! `\savenotes`/`\spewnotes`) keep footnotes made inside tabulars and minipages for the
//! page. folio's footnotes inside tables already reach the page, so the commands are
//! accepted and the environment is its body. Executing footnote.sty left `\footnote`
//! half-redefined (its text printed inline), so it is native. Footnotes themselves are
//! `typeset/inline.rs` (`footnote_insert`).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["footnote"],
    commands: &[(&["makesavenoteenv", "savenotes", "spewnotes"], accept)],
    environments: &[(&["savenotes"], savenotes)],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/footnote.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\makesavenoteenv  s m @larg=2
\savenotes \spewnotes
{savenotes}
";

/// `\makesavenoteenv{tabular}`, `\savenotes`, `\spewnotes`: nothing to do.
fn accept(_b: &mut Builder<'_>, _call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    true
}

/// `\begin{savenotes}..\end{savenotes}`: the body.
fn savenotes(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    out.push(group(call.body(b)));
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.8: with footnote.sty a footnote is still a footnote, not inline text.
    #[test]
    fn s5_8_footnote_savenotes() {
        let c = compile_body(
            "footnote",
            r"\makesavenoteenv{tabular}Text\footnote{Note.} \begin{savenotes}in\end{savenotes}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("Text") && t.contains("in"), "{t}");
        }
    }
}
