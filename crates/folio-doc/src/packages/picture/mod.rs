//! LaTeX's `picture` environment (SPEC §5.4): `\begin{picture}(w,h)(x0,y0)` is a box of
//! `w`×`h` `\unitlength`, depth 0, with the objects of its `\put(x,y){..}` and
//! `\multiput(x,y)(dx,dy){n}{..}` commands placed at their reference points: text,
//! `\line(a,b){l}`, `\vector(a,b){l}`, `\circle{d}`, `\circle*{d}`, `\oval(w,h)`,
//! `\makebox`/`\framebox`/`\dashbox(w,h)[pos]{..}` and `\qbezier(..)(..)(..)`, with
//! `\thinlines`, `\thicklines` and `\linethickness`. Lines and circles are drawn as
//! filled paths (any slope, unlike the line fonts); dashed frames are solid.
//!
//! Owns the build side (SPEC §5.4). Entry points: `MODULE` (the `picture` environment)
//! lowers the body to a `Picture` tree node; `typeset.rs` (`Engine::picture`, mounted in
//! `typeset/mod.rs`) draws it. The `\put`/`\line`/.. signatures are in `kernel.sig`.

use super::{EnvCall, Module};
use crate::build::Builder;
use crate::tree::{LengthExpr, Node};
use folio_syntax::ast::{Arg, ArgValue};
use folio_syntax::{NodeId, NodeKind};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[],
    environments: &[(&["picture"], picture)],
    ..Module::EMPTY
};

/// A `picture`: its size and origin in `\unitlength`, and its objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Width and height.
    pub size: (f64, f64),
    /// The lower-left corner (the optional `(x0,y0)`).
    pub origin: (f64, f64),
    /// The objects in order.
    pub items: Vec<PicItem>,
}

/// One object at a reference point (in `\unitlength`).
#[derive(Clone, Debug, PartialEq)]
pub struct PicItem {
    /// The reference point.
    pub at: (f64, f64),
    /// The object.
    pub obj: PicObj,
}

/// A picture object.
#[derive(Clone, Debug, PartialEq)]
pub enum PicObj {
    /// Text (an `\hbox` with its reference point at the left of the baseline).
    Text(Vec<Node>),
    /// `\line(a,b){l}` / `\vector`: the slope and the horizontal extent (the vertical
    /// one when `a` is 0).
    Line {
        /// The slope.
        dir: (f64, f64),
        /// The extent.
        len: f64,
        /// `\vector`: an arrow head at the end.
        arrow: bool,
    },
    /// `\circle{d}` / `\circle*{d}`, centred at the point.
    Circle {
        /// The diameter.
        d: f64,
        /// `\circle*`: a disc.
        fill: bool,
    },
    /// `\oval(w,h)`, centred at the point.
    Oval(f64, f64),
    /// `\makebox(w,h)[pos]{..}` (and the framed kinds): a box with its lower-left corner
    /// at the point.
    Box {
        /// The size.
        size: (f64, f64),
        /// `l`, `r`, `t`, `b` (centred when absent).
        pos: String,
        /// `\framebox`/`\dashbox`.
        frame: bool,
        /// The text.
        body: Vec<Node>,
    },
    /// `\qbezier(x1,y1)(x2,y2)(x3,y3)`, absolute coordinates.
    Bezier([(f64, f64); 3]),
    /// `\thinlines` (0.4pt), `\thicklines` (0.8pt), `\linethickness{..}`: the thickness
    /// of the lines that follow.
    Thickness(LengthExpr),
}

/// `(a,b)` → the two numbers.
fn pair(b: &Builder<'_>, a: Option<&Arg>) -> Option<(f64, f64)> {
    let t = b.arg_src(a)?;
    let (x, y) = t.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn num(b: &Builder<'_>, a: Option<&Arg>) -> Option<f64> {
    b.arg_src(a)?.trim().parse().ok()
}

fn picture(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let size = pair(b, e.arg(0)).unwrap_or((0.0, 0.0));
    let origin = pair(b, e.arg(1)).unwrap_or((0.0, 0.0));
    let mut items = Vec::new();
    let body = e.env.body.clone();
    objects(b, &body, (0.0, 0.0), &mut items);
    out.push(Node::Picture(Box::new(Picture {
        size,
        origin,
        items,
    })));
    true
}

/// The objects of picture material `ids`, placed relative to `at`.
fn objects(b: &mut Builder<'_>, ids: &[NodeId], at: (f64, f64), items: &mut Vec<PicItem>) {
    let ast = b.ast;
    for &id in ids {
        let NodeKind::Command(c) = ast.kind(id) else {
            if let NodeKind::Group(g) = ast.kind(id) {
                let g = g.clone();
                objects(b, &g, at, items);
            }
            continue;
        };
        let name = ast.str(c.name);
        let a = |i: usize| c.args.get(i);
        match name {
            "put" => {
                if let Some((x, y)) = pair(b, a(0)) {
                    let p = (at.0 + x, at.1 + y);
                    put(b, a(1), p, items);
                }
            }
            "multiput" => {
                let (Some((x, y)), Some((dx, dy))) = (pair(b, a(0)), pair(b, a(1))) else {
                    continue;
                };
                let n = num(b, a(2)).unwrap_or(0.0).max(0.0) as usize;
                for k in 0..n.min(10_000) {
                    let k = k as f64;
                    put(b, a(3), (at.0 + x + k * dx, at.1 + y + k * dy), items);
                }
            }
            "qbezier" => {
                if let (Some(p1), Some(p2), Some(p3)) =
                    (pair(b, a(1)), pair(b, a(2)), pair(b, a(3)))
                {
                    items.push(PicItem {
                        at,
                        obj: PicObj::Bezier([p1, p2, p3]),
                    });
                }
            }
            "thinlines" | "thicklines" | "linethickness" => {
                let t = match name {
                    "thinlines" => "0.4pt".to_string(),
                    "thicklines" => "0.8pt".to_string(),
                    _ => b.arg_src(a(0)).unwrap_or_default(),
                };
                items.push(PicItem {
                    at,
                    obj: PicObj::Thickness(LengthExpr(t)),
                });
            }
            _ => {
                // anything else (`\color`, `\setlength`, ...) acts as in text: at the
                // reference point of the picture
                let mut nodes = Vec::new();
                b.list(&[id], &mut nodes);
                if !nodes.is_empty() {
                    items.push(PicItem {
                        at,
                        obj: PicObj::Text(nodes),
                    });
                }
            }
        }
    }
}

/// The object of a `\put`'s argument at `p`.
fn put(b: &mut Builder<'_>, arg: Option<&Arg>, p: (f64, f64), items: &mut Vec<PicItem>) {
    let Some(ArgValue::Nodes(ids)) = arg.map(|a| &a.value) else {
        return;
    };
    let ast = b.ast;
    let solid: Vec<NodeId> = ids
        .iter()
        .copied()
        .filter(|&i| !matches!(ast.kind(i), NodeKind::Space | NodeKind::Comment(_)))
        .collect();
    if let [one] = solid[..] {
        if let NodeKind::Command(c) = ast.kind(one) {
            let a = |i: usize| c.args.get(i);
            let obj = match ast.str(c.name) {
                "line" | "vector" => pair(b, a(0)).map(|dir| PicObj::Line {
                    dir,
                    len: num(b, a(1)).unwrap_or(0.0),
                    arrow: ast.str(c.name) == "vector",
                }),
                "circle" => num(b, a(1)).map(|d| PicObj::Circle {
                    d,
                    fill: matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true))),
                }),
                "oval" => pair(b, a(0)).map(|(w, h)| PicObj::Oval(w, h)),
                n @ ("makebox" | "framebox" | "dashbox") => {
                    // \dashbox{dash}(w,h)[pos]{..}: the dash length comes first
                    let off = usize::from(n == "dashbox");
                    pair(b, a(off)).map(|size| PicObj::Box {
                        size,
                        pos: b.arg_text(a(off + 1)).unwrap_or_default(),
                        frame: n != "makebox",
                        body: b.conv_arg(c.args.last()),
                    })
                }
                _ => None,
            };
            if let Some(obj) = obj {
                items.push(PicItem { at: p, obj });
                return;
            }
        }
        if let NodeKind::Group(g) = ast.kind(one) {
            // `\put(x,y){{\line..}}`
            let g = g.clone();
            let mut inner = Vec::new();
            objects(b, &g, p, &mut inner);
            if inner.iter().all(|i| !matches!(i.obj, PicObj::Text(_))) && !inner.is_empty() {
                items.extend(inner);
                return;
            }
        }
    }
    let body = b.conv_arg(arg);
    items.push(PicItem {
        at: p,
        obj: PicObj::Text(body),
    });
}
