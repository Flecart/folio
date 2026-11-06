//! graphicx (SPEC §6.1): `\includegraphics`, `\graphicspath` and the box transformations
//! (`\scalebox`, `\reflectbox`, `\rotatebox`, `\resizebox`), lowered to `Node::Image`
//! and `Node::Box`.

use super::{Call, Module};
use crate::build::Builder;
use crate::keyval;
use crate::tree::{BoxKind, LengthExpr, Node};
use folio_syntax::ast::ArgValue;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["graphicx", "graphics"],
    commands: &[
        (&["includegraphics"], includegraphics),
        (&["graphicspath"], graphicspath),
        (&["scalebox"], scalebox),
        (&["reflectbox"], reflectbox),
        (&["rotatebox"], rotatebox),
        (&["resizebox"], resizebox),
    ],
    ..Module::EMPTY
};

fn includegraphics(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let opts = b.arg_src(a(1)).unwrap_or_default();
    let path = b.arg_text(args.last()).unwrap_or_default();
    out.push(Node::Image {
        path,
        opts: keyval::pairs(&opts),
    });
    true
}

fn graphicspath(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let s = b.arg_src(a(0)).unwrap_or_default();
    let mut depth = 0;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '{' => {
                depth += 1;
                if depth == 1 {
                    cur.clear();
                }
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    b.settings.graphics_path.push(cur.clone());
                }
            }
            _ => cur.push(ch),
        }
    }
    true
}

fn scalebox(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    // \scalebox{h}[v]{..} (SPEC §6.1)
    let f = |s: Option<String>| {
        (s.and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(1.0) * 1000.0) as i32
    };
    let h = f(b.arg_text(a(0)));
    let v = match a(1).map(|x| &x.value) {
        Some(ArgValue::Nodes(_)) => f(b.arg_text(a(1))),
        _ => h,
    };
    let body = b.conv_arg(args.last());
    out.push(Node::Box {
        kind: BoxKind::Scale(h, v),
        body,
    });
    true
}

fn reflectbox(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let body = b.conv_arg(args.last());
    out.push(Node::Box {
        kind: BoxKind::Scale(-1000, 1000),
        body,
    });
    true
}

fn rotatebox(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let deg = b
        .arg_text(args.get(args.len().saturating_sub(2)))
        .unwrap_or_default();
    let body = b.conv_arg(args.last());
    out.push(Node::Box {
        kind: BoxKind::Rotate(LengthExpr(deg)),
        body,
    });
    true
}

fn resizebox(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    // \resizebox{w}{h}{..}: `!` keeps the aspect ratio (SPEC §5.8)
    let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
    let w = b
        .arg_src(args.get(args.len().saturating_sub(3)))
        .unwrap_or_default();
    let h = b
        .arg_src(args.get(args.len().saturating_sub(2)))
        .unwrap_or_default();
    let len = |s: &str| (s.trim() != "!").then(|| LengthExpr(s.to_string()));
    let spec = crate::tree::AdjustSpec {
        width: len(&w),
        height: len(&h),
        total: star,
        ..Default::default()
    };
    let body = b.conv_arg(args.last());
    out.push(Node::Box {
        kind: BoxKind::Adjust(Box::new(spec)),
        body,
    });
    true
}
