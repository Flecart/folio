//! titlesec (SPEC §5.8): the chapter head of `\titleformat{\chapter}[display]{format}
//! {label}{sep}{before}[after]` and `\titlespacing*{\chapter}{left}{before}{after}`,
//! kept in `Settings::titlesec_chapter` and set by `typeset/blocks.rs::chapter_title`.
//! The other levels and shapes are accepted and print nothing (their headings keep the
//! class's style).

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

fn is_chapter(b: &Builder<'_>, a: Option<&folio_syntax::ast::Arg>) -> bool {
    b.arg_src(a)
        .is_some_and(|s| s.trim().trim_start_matches('\\') == "chapter")
}

/// `\titleformat{\chapter}[display]{format}{label}{sep}{before}[after]`.
fn titleformat(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let (m, o) = split(call);
    if m.len() < 5 || !is_chapter(b, m.first().copied()) {
        return false;
    }
    // the shape is the bracket argument after the command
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

/// `\titlespacing*{\chapter}{left}{before}{after}`: the skips around the chapter head.
fn titlespacing(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let (m, _) = split(call);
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
