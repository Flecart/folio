//! fancyhdr (SPEC §6.4): the head and foot fields of the `fancy` page style.

use super::{Call, Load, Module};
use crate::build::Builder;
use crate::tree::{FontDecl, Node, PageVar};
use folio_syntax::ast::Command;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["fancyhdr"],
    load: Some(load),
    commands: &[
        (
            &[
                "fancyhead",
                "fancyfoot",
                "lhead",
                "chead",
                "rhead",
                "lfoot",
                "cfoot",
                "rfoot",
                "fancyhf",
            ],
            fields,
        ),
        (&["fancyplain"], fancyplain),
        (&["nouppercase"], nouppercase),
    ],
    ..Module::EMPTY
};

/// `\fancyplain{plain}{normal}` (the old interface): the normal pages' material; folio's
/// `plain` pages keep LaTeX's plain style (SPEC §6.4).
fn fancyplain(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.extend(b.conv_arg(call.cmd.args.get(1)));
    true
}

/// `\nouppercase{..}`: folio's marks are uppercased when they are set, so a no-op.
fn nouppercase(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.extend(b.conv_arg(call.cmd.args.first()));
    true
}

fn fields(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    let name = call.name;
    fancy(b, name, c);
    true
}

fn fancy(b: &mut Builder<'_>, name: &str, c: &Command) {
    let args = &c.args;
    let (sel, content) = match name {
        "fancyhf" => {
            b.settings.fancy.head.clear();
            b.settings.fancy.foot.clear();
            return;
        }
        "lhead" | "chead" | "rhead" | "lfoot" | "cfoot" | "rfoot" => {
            let s = name[..1].to_uppercase();
            // keep: `\lhead[even]{odd}`: the optional argument is the even pages' field
            if let Some(even) = args.first().filter(|_| args.len() > 1) {
                if matches!(even.value, folio_syntax::ast::ArgValue::Nodes(_)) {
                    let even = b.conv_arg(Some(even));
                    let odd = b.conv_arg(args.last());
                    let foot = name.ends_with("foot");
                    let target = if foot {
                        &mut b.settings.fancy.foot
                    } else {
                        &mut b.settings.fancy.head
                    };
                    target.push((format!("E{s}"), even));
                    target.push((format!("O{s}"), odd));
                    return;
                }
            }
            (s, b.conv_arg(args.last()))
        }
        _ => {
            let sel = b.arg_text(args.first()).unwrap_or_default();
            (
                if sel.is_empty() { "LRC".into() } else { sel },
                b.conv_arg(args.last()),
            )
        }
    };
    let foot = name.ends_with("foot");
    let target = if foot {
        &mut b.settings.fancy.foot
    } else {
        &mut b.settings.fancy.head
    };
    for s in sel.split(',') {
        target.push((s.trim().to_uppercase(), content.clone()));
    }
}

/// fancyhdr's `\f@nch@initialise`, run when the package is loaded (SPEC §5.8):
/// `\fancyhead[l]{\slshape\rightmark}`, `\fancyhead[r]{\slshape\leftmark}`
/// (`[el,or]` and `[er,ol]` with `twoside`) and `\fancyfoot[c]{\rmfamily\thepage}`.
fn defaults(b: &mut Builder<'_>) {
    let sl = |v: PageVar| {
        vec![Node::Group(vec![
            Node::Font(FontDecl::Shape(crate::tree::Shape::Slanted)),
            Node::PageVar(v),
        ])]
    };
    let (right_sel, left_sel): (&[&str], &[&str]) = if b.class.twoside {
        (&["EL", "OR"], &["ER", "OL"])
    } else {
        (&["L"], &["R"])
    };
    let f = &mut b.settings.fancy;
    f.head.clear();
    f.foot.clear();
    for s in right_sel {
        f.head.push(((*s).into(), sl(PageVar::RightMark)));
    }
    for s in left_sel {
        f.head.push(((*s).into(), sl(PageVar::LeftMark)));
    }
    f.foot.push((
        "C".into(),
        vec![Node::Group(vec![
            Node::Font(FontDecl::Family(crate::tree::Family::Roman)),
            Node::PageVar(PageVar::Page),
        ])],
    ));
}

/// `\usepackage{fancyhdr}`: its default head rule, and on the first load its
/// `\f@nch@initialise` fields.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    // keep: fancyhdr's defaults: \fancyhead[LE,RO]{\slshape\rightmark} etc. are only used
    // with \pagestyle{fancy}; start from its default head rule
    b.settings
        .fancy
        .head_rule
        .get_or_insert_with(|| "0.4pt".into());
    if l.first {
        defaults(b);
    }
}
