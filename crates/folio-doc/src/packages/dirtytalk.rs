//! dirtytalk (SPEC §5.8): `\say{text}` quotes its argument, in double quotes, and in
//! single quotes inside another `\say`; the `left`, `right`, `leftsub` and `rightsub`
//! options replace them. The package-author guide's example (`docs/PACKAGES.md`).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["dirtytalk"],
    load: Some(load),
    commands: &[(&["say"], say)],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/dirtytalk.sig`, generated from here (ADR-0016).
const SIGNATURES: &str = r"\say  m @targ=all
";

/// The quotes (outer left/right, inner left/right) and the nesting depth.
#[derive(Default)]
struct Quotes {
    marks: Option<[String; 4]>,
    depth: u32,
}

/// The package's quotes: TeX's quote ligatures.
const DEFAULT: [&str; 4] = ["``", "''", "`", "'"];

/// `\usepackage[left=..,right=..,leftsub=..,rightsub=..]{dirtytalk}`.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let opt = |k: &str, d: &str| {
        l.value(k)
            .filter(|v| !v.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    state::<Quotes>(b).marks = Some([
        opt("left", DEFAULT[0]),
        opt("right", DEFAULT[1]),
        opt("leftsub", DEFAULT[2]),
        opt("rightsub", DEFAULT[3]),
    ]);
}

/// `\say{text}`.
fn say(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let s = state::<Quotes>(b);
    let marks = s
        .marks
        .clone()
        .unwrap_or_else(|| DEFAULT.map(str::to_string));
    let (open, close) = if s.depth == 0 {
        (&marks[0], &marks[1])
    } else {
        (&marks[2], &marks[3])
    };
    s.depth += 1;
    let body = call.content(b, 0);
    state::<Quotes>(b).depth -= 1;
    text(b, out, open);
    out.extend(body);
    text(b, out, close);
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::{compile, compile_body};

    /// SPEC §5.8: double quotes outside, single quotes inside a nested `\say`.
    #[test]
    fn s5_8_dirtytalk_nests() {
        let c = compile_body("dirtytalk", r"\say{a \say{b} c}");
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        assert_eq!(c.plain(), "``a `b' c''");
    }

    /// SPEC §5.8: the options set the quotes.
    #[test]
    fn s5_8_dirtytalk_options() {
        let c = compile(
            "\\documentclass{article}\\usepackage[left=<<,right=>>]{dirtytalk}\
             \\begin{document}\\say{x}\\end{document}",
        );
        assert_eq!(c.plain(), "<<x>>");
    }
}
