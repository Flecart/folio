//! aliascnt (SPEC §5.4, §5.8): `\newaliascnt{alias}{counter}` makes `alias` another name
//! of `counter` (value, resets and `\thealias`), so theorem environments declared with
//! `\newtheorem{lem}[lem]{Lemma}` after `\newaliascnt{lem}{thm}` share the theorem
//! counter; `\aliascntresetthe{alias}` keeps that `\the`. The counters are
//! `counters.rs` (`Counters::alias`).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["aliascnt"],
    commands: &[
        (&["newaliascnt"], newaliascnt),
        (&["aliascntresetthe"], ignore),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/aliascnt.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\newaliascnt  m m @larg=1,2
\aliascntresetthe  m @larg=1
";

/// `\newaliascnt{alias}{counter}`.
fn newaliascnt(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let (Some(alias), Some(counter)) = (call.text(b, 0), call.text(b, 1)) else {
        return true;
    };
    b.counters.alias(&alias, &counter);
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    /// SPEC §5.4: an aliased counter numbers a theorem environment with the counter it
    /// stands for.
    #[test]
    fn s5_4_aliascnt_shares_the_counter() {
        let c = compile(
            "\\documentclass{article}\\usepackage{aliascnt}\
             \\newtheorem{thm}{Theorem}[section]\
             \\newaliascnt{lem}{thm}\\newtheorem{lem}[lem]{Lemma}\\aliascntresetthe{lem}\
             \\begin{document}\\section{A}\\begin{thm}x\\end{thm}\\begin{lem}y\\end{lem}\
             \\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("Lemma 1.2"), "{t}");
        }
    }
}
