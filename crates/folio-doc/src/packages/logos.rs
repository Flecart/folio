//! Logo packages (SPEC §5.8): hologo's `\hologo{name}`/`\Hologo{name}` and mflogo's
//! `\MF`/`\MP`. Their `.sty` files (hologo's expl3-like token loops, mflogo's font
//! setup) are not executed: they blow the package expansion limits, which drops every
//! package executed with them. The TeX-family logos are the kernel's `\TeX`/`\LaTeX`
//! with their prefixes as text (`Xe`, `Lua`, `pdf`, `ε-`); other names, and mflogo's
//! logos (`METAFONT`, `METAPOST`), are their letters in the current font (D-212).

use super::api::prelude::*;
use crate::tree::Logo;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["hologo", "mflogo"],
    commands: &[
        (&["hologo", "Hologo"], hologo),
        (&["MF", "MP"], mflogo),
        (&["textlogo"], textlogo),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/logos.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\hologo \Hologo  m @targ=all
\hologoSetup \hologoLogoSetup  o m @targ=all
\MF \MP
\textlogo  m @targ=all
";

/// The nodes of logo `name` (hologo's names).
fn logo(name: &str) -> Vec<Node> {
    let t = |s: &str| Node::Text(s.into());
    let tex = Node::Logo(Logo::TeX);
    let latex = Node::Logo(Logo::LaTeX);
    match name {
        "TeX" | "plainTeX" => vec![tex],
        "LaTeX" => vec![latex],
        "LaTeX2e" | "LaTeXe" => vec![latex, t("2ε")],
        "LaTeX3" => vec![latex, t("3")],
        "XeTeX" => vec![t("Xe"), tex],
        "XeLaTeX" => vec![t("Xe"), latex],
        "LuaTeX" => vec![t("Lua"), tex],
        "LuaLaTeX" => vec![t("Lua"), latex],
        "pdfTeX" => vec![t("pdf"), tex],
        "pdfLaTeX" => vec![t("pdf"), latex],
        "eTeX" => vec![t("ε-"), tex],
        "ConTeXt" => vec![t("Con"), tex, t("t")],
        "AmSTeX" => vec![t("AMS-"), tex],
        "AmSLaTeX" => vec![t("AMS-"), latex],
        "BibTeX" => vec![t("BibTeX")],
        "METAFONT" => vec![t("METAFONT")],
        "METAPOST" => vec![t("METAPOST")],
        other => vec![t(other)],
    }
}

/// `\hologo{name}`.
fn hologo(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let name = call.text_or(b, 0, "");
    out.push(group(logo(name.trim())));
    true
}

/// mflogo's `\MF`, `\MP`.
fn mflogo(_b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let s = if call.name == "MF" {
        "METAFONT"
    } else {
        "METAPOST"
    };
    out.push(Node::Text(s.into()));
    true
}

/// mflogo's `\textlogo{text}`.
fn textlogo(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let body = call.content(b, 0);
    out.push(group(body));
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.8: hologo and mflogo logos are set without executing the packages.
    #[test]
    fn s5_8_logos() {
        let c = compile_body("hologo,mflogo", r"\hologo{XeTeX} and \MF.");
        assert!(
            !c.codes().iter().any(|c| c.starts_with("W0")),
            "{:?}",
            c.codes()
        );
        if let Some(t) = c.text() {
            assert!(t.contains("METAFONT"), "{t}");
        }
    }
}
