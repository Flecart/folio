//! Small packages, one handler each (SPEC §5.8): todonotes, siunitx, pifont, microtype's
//! `\textls`, multicol, placeins, makeidx/imakeidx and nextpage.

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{LengthExpr, Node};
use folio_syntax::ast::ArgShape;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[
        "todonotes",
        "siunitx",
        "pifont",
        "microtype",
        "multicol",
        "placeins",
        "makeidx",
        "imakeidx",
        "nextpage",
        "marginnote",
    ],
    commands: &[
        (&["todo", "missingfigure"], todo),
        (
            &[
                "SI",
                "qty",
                "num",
                "si",
                "unit",
                "ang",
                "numlist",
                "qtyrange",
                "numrange",
                "complexnum",
                "SIrange",
            ],
            siunitx,
        ),
        (&["ding", "Pisymbol"], ding),
        (&["textls"], textls),
        (&["columnbreak"], columnbreak),
        (&["FloatBarrier"], float_barrier),
        (&["marginnote"], marginnote),
        (
            &[
                "cleartooddpage",
                "movetooddpage",
                "cleartoevenpage",
                "movetoevenpage",
            ],
            next_page,
        ),
        (&["index"], index),
        (&["printindex"], printindex),
        (&["todostyle", "presetkeys", "listoftodos"], super::ignore),
    ],
    environments: &[(&["multicols", "multicols*"], multicols)],
    ..Module::EMPTY
};

/// marginnote's `\marginnote{text}[offset]`: a margin note like `\marginpar` (SPEC
/// §5.4); the vertical offset is not applied.
fn marginnote(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let body = b.conv_arg(call.cmd.args.first());
    out.push(Node::MarginNote { left: None, body });
    true
}

/// nextpage (SPEC §5.8): `\cleartooddpage` is `\cleardoublepage` in one- and two-sided
/// documents alike, `\cleartoevenpage` its mirror (a blank page when the next one would
/// be odd); the `\moveto..` forms are the same (floats are flushed). The optional material
/// for the blank page (`\thispagestyle{empty}`) is dropped.
fn next_page(_b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::ClearTo {
        odd: call.name.contains("odd"),
    });
    true
}

/// todonotes: the notes are not drawn.
fn todo(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let span = call.span;
    b.warn_once(
        "todonotes",
        span,
        "todonotes' notes are not drawn (SPEC §5.8)".into(),
    );
    true
}

fn siunitx(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    let name = call.name;
    let inner = super::siunitx::siunitx(b, name, c);
    out.push(Node::Group(inner));
    true
}

fn ding(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    // pifont (SPEC §5.3): \ding{n} = \Pisymbol{pzd}{n}
    let (fam, num) = if name == "ding" {
        (Some("pzd".to_string()), b.arg_text(a(0)))
    } else {
        (b.arg_text(a(0)), b.arg_text(a(1)))
    };
    let n = num.and_then(|s| s.trim().parse::<u8>().ok());
    if let (Some("pzd"), Some(n)) = (fam.as_deref().map(str::trim), n) {
        b.push_text(out, &crate::encoding::ding(n).to_string());
    }
    true
}

/// microtype letterspacing: `\textls[amount]{text}`, amount in 1/1000 em.
fn textls(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    // keep: microtype letterspacing: \textls[amount]{text}, amount in 1/1000 em
    let amount = b
        .arg_text(args.iter().find(|x| matches!(x.shape, ArgShape::Bracket)))
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(100);
    let body = b.conv_arg(args.last());
    let mut v = Vec::new();
    for n in body {
        match n {
            Node::Text(t) => {
                for (i, ch) in t.chars().enumerate() {
                    if i > 0 {
                        v.push(Node::Kern(LengthExpr(format!(
                            "{}em",
                            f64::from(amount) / 1000.0
                        ))));
                    }
                    v.push(Node::Text(ch.to_string()));
                }
            }
            other => v.push(other),
        }
    }
    out.push(Node::Group(v));
    true
}

fn columnbreak(_b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::ColumnBreak);
    true
}

fn float_barrier(_b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::FloatBarrier);
    true
}

fn index(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    // keep: imakeidx/memoir `\index[name]{entry}`: one index
    let raw = b.arg_src(c.args.last()).unwrap_or_default();
    let anchor = b.new_anchor();
    out.push(Node::Anchor(anchor.clone()));
    let e = b.index_entry(&raw, anchor);
    b.index.push(e);
    true
}

fn printindex(b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.settings.page_reads = true;
    out.push(Node::Index);
    true
}

fn multicols(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    let name = call.name;
    let n = b
        .arg_text(e.args.first())
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    let pre = b.conv_arg(e.args.get(1));
    let mut body = Vec::new();
    b.list(&e.body, &mut body);
    out.push(Node::MultiCols {
        n,
        pre,
        body,
        star: name.ends_with('*'),
    });
    true
}
