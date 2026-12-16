//! titlesec (SPEC §5.8): the chapter head of `\titleformat{\chapter}[display]{format}
//! {label}{sep}{before}[after]` and `\titlespacing*{\chapter}{left}{before}{after}`,
//! kept in `Settings::titlesec_chapter` and set by `typeset/blocks.rs::chapter_title`.
//! The levels below (`\section`..`\subparagraph`) keep their format in
//! `Settings::heading_formats` (D-300), set by `typeset/blocks.rs::heading`: shapes
//! `hang`, `block`, `display`, `leftmargin` (`runin` and the others: the class's
//! shape with the format), the label's number, `sep`, `before`/`after`, and
//! `\titlespacing{left}{before}{after}` (unstarred: the next paragraph is indented).
//! `\titlerule[h]` is a vertical rule (in a format's `after` code, which `heading` runs
//! under the title, after the title's closing strut).

use super::{Call, Module};
use crate::build::Builder;
use crate::tree::{LengthExpr, Node, TitlesecChapter};
use folio_syntax::ast::ArgShape;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["titlesec"],
    commands: &[
        (&["titleformat"], titleformat),
        (&["titlespacing"], titlespacing),
        (&["titlerule"], titlerule),
    ],
    ..Module::EMPTY
};

/// The mandatory arguments' sources and the bracket arguments' positions among them.
fn split<'a>(
    call: &'a Call<'_>,
) -> (
    Vec<&'a folio_syntax::ast::Arg>,
    Vec<(usize, &'a folio_syntax::ast::Arg)>,
) {
    let mut m = Vec::new();
    let mut o = Vec::new();
    for a in &call.cmd.args {
        match a.shape {
            ArgShape::Bracket => o.push((m.len(), a)),
            ArgShape::Star => {}
            _ => m.push(a),
        }
    }
    (m, o)
}

/// titlesec's `*n` spacing: `n` times `1ex plus .2ex minus .2ex`.
fn star_skip(s: &str) -> String {
    match s
        .strip_prefix('*')
        .and_then(|n| n.trim().parse::<f64>().ok())
    {
        Some(n) => format!("{n}ex plus {}ex minus {}ex", n * 0.2, n * 0.2),
        None => s.to_string(),
    }
}

/// The level of a sectioning command below the chapter (`\section` 1 ..).
fn level(b: &Builder<'_>, a: Option<&folio_syntax::ast::Arg>) -> Option<i32> {
    Some(match b.arg_src(a)?.trim().trim_start_matches('\\') {
        "section" => 1,
        "subsection" => 2,
        "subsubsection" => 3,
        "paragraph" => 4,
        "subparagraph" => 5,
        _ => return None,
    })
}

/// `\titleformat{\section}[shape]{format}{label}{sep}{before}[after]`.
fn section_format(b: &mut Builder<'_>, call: &Call<'_>) -> bool {
    let (m, o) = split(call);
    let Some(lv) = level(b, m.first().copied()) else {
        return false;
    };
    if m.len() < 5 {
        return false;
    }
    let shape = o
        .iter()
        .find(|(i, _)| *i == 1)
        .and_then(|(_, a)| b.arg_text(Some(a)))
        .unwrap_or_default();
    let format = b.conv_arg(Some(m[1]));
    let label = b.arg_src(Some(m[2])).unwrap_or_default();
    let sep = b.arg_text(Some(m[3])).unwrap_or_default();
    // keep: a `before` code ending with a one-argument command takes the title as its argument
    let before_src = b.arg_src(Some(m[4])).unwrap_or_default();
    let upper = ["\\MakeUppercase", "\\MakeTextUppercase", "\\uppercase"]
        .iter()
        .any(|c| before_src.trim_end().ends_with(c));
    let before = if upper {
        Vec::new()
    } else {
        b.conv_arg(Some(m[4]))
    };
    let after = o
        .iter()
        .find(|(i, _)| *i == 5)
        .map(|(_, a)| b.conv_arg(Some(a)))
        .unwrap_or_default();
    let f = b.settings.heading_formats.entry(lv).or_default();
    f.shape = shape.trim().to_string();
    f.reset = true;
    f.format = format;
    f.label = !label.trim().is_empty();
    f.sep = (!sep.trim().is_empty()).then(|| LengthExpr(sep.trim().to_string()));
    f.before = before;
    f.after = after;
    f.upper = upper;
    true
}

fn is_chapter(b: &Builder<'_>, a: Option<&folio_syntax::ast::Arg>) -> bool {
    b.arg_src(a)
        .is_some_and(|s| s.trim().trim_start_matches('\\') == "chapter")
}

/// `\titleformat{\chapter}[display]{format}{label}{sep}{before}[after]`.
fn titleformat(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    if section_format(b, call) {
        return true;
    }
    let (m, o) = split(call);
    if m.len() < 5 || !is_chapter(b, m.first().copied()) {
        return false;
    }
    let shape = o
        .iter()
        .find(|(i, _)| *i == 1)
        .and_then(|(_, a)| b.arg_text(Some(a)))
        .unwrap_or_default();
    if shape.trim() != "display" {
        return false;
    }
    let format = b.conv_arg(Some(m[1]));
    let label = b.arg_src(Some(m[2])).unwrap_or_default();
    let sep = b.arg_text(Some(m[3])).unwrap_or_default();
    let title = b.conv_arg(Some(m[4]));
    let spacing = b
        .settings
        .titlesec_chapter
        .as_ref()
        .and_then(|c| c.spacing.clone());
    b.settings.titlesec_chapter = Some(TitlesecChapter {
        format,
        label_name: label.contains("chaptertitlename") || label.contains("chaptername"),
        sep: sep.trim().to_string(),
        title,
        spacing,
    });
    true
}

/// `\titlerule[h]` (`.4pt`): in vertical mode, as in a format's `after` code, `\titleline`
/// of `\leaders\hrule height h\hfill`: a rule across the line with no interline glue
/// around it. The starred form (a row of material) is not handled.
fn titlerule(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if call.cmd.args.iter().any(|a| {
        a.shape == ArgShape::Star && matches!(a.value, folio_syntax::ast::ArgValue::Bool(true))
    }) {
        return false;
    }
    let h = call
        .cmd
        .args
        .iter()
        .find(|a| a.shape == ArgShape::Bracket)
        .and_then(|a| b.arg_src(Some(a)))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.4pt".into());
    out.push(Node::Rule {
        raise: None,
        width: LengthExpr(String::new()),
        height: LengthExpr(h),
    });
    true
}

/// `\titlespacing*{\chapter}{left}{before}{after}`: the skips around the chapter head.
fn titlespacing(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let (m, _) = split(call);
    if let (Some(lv), true) = (level(b, m.first().copied()), m.len() >= 4) {
        let t = |b: &Builder<'_>, i: usize| {
            LengthExpr(star_skip(b.arg_text(Some(m[i])).unwrap_or_default().trim()))
        };
        let sp = (t(b, 1), t(b, 2), t(b, 3));
        let star = call.cmd.args.iter().any(|a| {
            a.shape == ArgShape::Star && matches!(a.value, folio_syntax::ast::ArgValue::Bool(true))
        });
        let f = b.settings.heading_formats.entry(lv).or_default();
        f.spacing = Some(sp);
        f.indent_after = !star;
        return true;
    }
    if m.len() < 4 || !is_chapter(b, m.first().copied()) {
        return false;
    }
    let before = b.arg_text(Some(m[2])).unwrap_or_default();
    let after = b.arg_text(Some(m[3])).unwrap_or_default();
    let c = b
        .settings
        .titlesec_chapter
        .get_or_insert_with(Default::default);
    c.spacing = Some((
        LengthExpr(before.trim().to_string()),
        LengthExpr(after.trim().to_string()),
    ));
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    /// SPEC §5.8 (D-300): `\titleformat{\section}` with an empty label prints no number;
    /// `\titlespacing` is read for the level.
    #[test]
    fn s5_8_titlesec_section_format() {
        let c = compile(
            "\\documentclass{article}\\usepackage{titlesec}\
             \\titleformat{\\section}[block]{\\Large}{}{0pt}{}\
             \\titlespacing*{\\section}{0pt}{10pt}{5pt}\
             \\begin{document}\\section{Alpha}Text.\\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("Alpha"), "{t}");
            assert!(!t.contains("1Alpha") && !t.contains("1 Alpha"), "{t}");
        }
    }

    /// SPEC §5.8 (D-300): titlesec's label keeps the number with the format's `sep`.
    #[test]
    fn s5_8_titlesec_section_label() {
        let c = compile(
            "\\documentclass{article}\\usepackage{titlesec}\
             \\titleformat{\\subsection}[hang]{\\bfseries}{\\thesubsection}{1em}{}\
             \\begin{document}\\section{A}\\subsection{Beta}Text.\\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("1.1"), "{t}");
        }
    }

    /// SPEC §4.4: `\csname X\endcsname`/`\csname endX\endcsname` in an environment
    /// definition are `\begin{X}`/`\end{X}`, also before amsmath defines `X`.
    #[test]
    fn s4_4_csname_environment_wrapper() {
        let c = compile(
            "\\documentclass{article}\
             \\newenvironment{eqx*}{\\csname equation*\\endcsname}{\\csname endequation*\\endcsname}\
             \\usepackage{amsmath}\\begin{document}Text\
             \\begin{eqx*} a_1 = b^2 \\end{eqx*}\\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        assert!(c.tree().contains("DisplayMath"), "{}", c.tree());
    }

    /// SPEC §5.7: a `titlepage` is a group: `\centering` in it ends with it.
    #[test]
    fn s5_7_titlepage_is_a_group() {
        let c = compile(
            "\\documentclass{article}\\begin{document}\
             \\begin{titlepage}\\centering T\\end{titlepage}Body\\end{document}",
        );
        assert!(c.tree().contains("Group"), "{}", c.tree());
    }

    /// SPEC §5.8 (D-300): KOMA-Script's `\setkomafont{section}` and a `\sectionformat`
    /// with the number in a zero-width box are read for the level.
    #[test]
    fn s5_8_koma_section_format() {
        let c = compile(concat!(
            "\\documentclass{scrbook}\n\\usepackage{xcolor}\n",
            "\\setkomafont{section}{\\color{blue}\\normalfont\\LARGE}\n",
            "\\renewcommand*{\\sectionformat}{\\makebox[0pt][r]{\\color{black}",
            "\\thesection\\hspace*{10pt}}}\n",
            "\\begin{document}\\chapter{C}\\section{S}Text.\\end{document}\n"
        ));
        let f = c
            .doc
            .settings
            .heading_formats
            .get(&1)
            .cloned()
            .unwrap_or_default();
        assert!(!f.format.is_empty(), "{f:?}");
        assert_eq!(f.margin_number.map(|l| l.0), Some("10pt".into()));
    }

    /// SPEC §5.8: package code's `\begingroup..\endgroup` scopes its `\let`s, and
    /// xkeyval's `\define@boolkey[prefix]{fam}{key}` is the switch `\ifprefix@fam@key`.
    #[test]
    fn s5_8_package_group_and_boolkey() {
        let c = compile(concat!(
            "\\documentclass{article}\n",
            "\\FolioPackage{mypkg}{}\n",
            "\\RequirePackage{xkeyval}\n",
            "\\define@boolkey[ct]{fam}{flag}[true]{}\n",
            "\\setkeys[ct]{fam}{flag=true}\n",
            "\\ifct@fam@flag\\newcommand\\res{YES}\\else\\newcommand\\res{NO}\\fi\n",
            "\\begingroup\\let\\res\\relax\\endgroup\n",
            "\\FolioEndPackage{mypkg}\n",
            "\\begin{document}\\res\\end{document}\n"
        ));
        let t = c.plain();
        assert!(t.contains("YES"), "{t}");
    }

    /// SPEC §5.6: a `\tag` with a formula prints its characters, not its source.
    #[test]
    fn s5_6_tag_with_math() {
        let c = compile(
            "\\documentclass{article}\\usepackage{amsmath}\\begin{document}\
             \\begin{align} a &= b \\tag{by $\\mathsf{loop}$}\\end{align}\\end{document}",
        );
        if let Some(t) = c.text() {
            assert!(t.contains("(by loop)"), "{t}");
        }
    }

    /// SPEC §6.1: setspace's `\setstretch` in the preamble is `\baselinestretch`.
    #[test]
    fn s6_1_setstretch() {
        let c = compile(
            "\\documentclass{article}\\usepackage{setspace}\\setstretch{1.2}\
             \\begin{document}x\\end{document}",
        );
        assert_eq!(
            c.doc
                .settings
                .names
                .get("baselinestretch")
                .map(String::as_str),
            Some("1.2")
        );
    }
}
