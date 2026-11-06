//! Table packages (SPEC §5.8): array's `\newcolumntype`, multirow and makecell (the
//! tables themselves are the kernel's `tabular`; layout in `typeset/table.rs`).

use super::{Call, Module};
use crate::build::Builder;
use crate::tree::{BoxKind, FontDecl, LengthExpr, Node, Size};
use folio_syntax::ast::ArgValue;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["array", "multirow", "makecell"],
    commands: &[
        (&["newcolumntype"], newcolumntype),
        (&["multirow"], multirow),
        (&["makecell", "thead", "makehead"], makecell),
        (
            &[
                "theadfont",
                "cellalign",
                "theadalign",
                "makegapedcells",
                "nomakegapedcells",
                "setcellgapes",
                "theadset",
                "cellset",
                "Xhline",
                "Xcline",
            ],
            super::ignore,
        ),
    ],
    ..Module::EMPTY
};

fn newcolumntype(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let key = b.arg_text(a(0)).unwrap_or_default();
    let n = b.arg_text(a(1)).and_then(|s| s.parse().ok()).unwrap_or(0);
    if let (Some(k), Some(ArgValue::Nodes(body))) = (key.chars().next(), a(2).map(|x| &x.value)) {
        b.column_types.insert(k, (n, body.clone()));
    }
    true
}

fn multirow(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let rows = b
        .arg_text(a(1))
        .and_then(|t| t.trim().parse::<i32>().ok())
        .unwrap_or(1);
    let w = b.arg_src(a(3)).unwrap_or_default();
    let width = (!matches!(w.trim(), "*" | "=" | "")).then_some(LengthExpr(w));
    let body = b.conv_arg(args.last());
    out.push(Node::Box {
        kind: BoxKind::MultiRow { rows, width },
        body,
    });
    true
}

fn makecell(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    // makecell: the lines stacked and centred (`[pos]`: t, b or c; SPEC §5.8);
    // \thead in \theadfont (\footnotesize)
    let pos = b
        .arg_text(a(0))
        .and_then(|s| s.chars().find(|c| matches!(c, 't' | 'b' | 'c')))
        .unwrap_or('c');
    let mut body = b.conv_arg(args.last());
    if name != "makecell" {
        body.insert(0, Node::Font(FontDecl::Size(Size::Footnote)));
    }
    out.push(Node::Box {
        kind: BoxKind::Stack(pos),
        body,
    });
    true
}
