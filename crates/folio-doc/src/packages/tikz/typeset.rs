//! TikZ pictures in the typesetter (SPEC §5.11): coordinates, node boxes and shapes,
//! paths, arrow tips and the bounding box, lowered to an hbox of `Whatsit::Fill` and
//! `Whatsit::Stroke` paths and placed text boxes (ADR-0006, ADR-0015). Entry point:
//! `Engine::tikz_picture` (the `Node::Tikz` arm of the typesetter) and
//! `Engine::place_tikz_overlays` (`overlay` pictures, drawn when their page is composed
//! in `typeset/pages.rs`, D-130).
//!
//! Geometry is in points, y upwards (pgf's canvas). The box is the picture's bounding
//! box as pgf computes it: every path point and Bézier control point, half the line
//! width around a stroked path, and node shapes (without their outer sep); arrow tips
//! do not count.

use super::{hbox_nat, Engine, HItem};
use crate::packages::tikz::math::{self, MathEnv};
use crate::packages::tikz::{
    CalcTerm, Coord, CoordKind, El, Opt, PNode, Path, Picture, Place, Rel, Shape, Stmt, Tip,
    TipKind, UnitVec,
};
use crate::tree::{Node, ParDecl};
use folio_layout::{
    BoxNode, Color, ColorOp, FillPath, LineCap, LineJoin, Node as LNode, PathSeg, Scaled,
    StrokePath, Whatsit,
};
use std::collections::HashMap;
use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

/// Bézier circle constant: 4(√2−1)/3.
const KAPPA: f64 = 0.552_284_75;
const CM: f64 = 72.27 / 2.54;

type Pt = (f64, f64);
/// A segment for nodes along it: from, to and the Bézier controls (none: a line).
type Span = (Pt, Pt, Option<(Pt, Pt)>);
/// A label or pin of a node: its node, position and pin-edge options.
type LabelRef<'a> = (&'a Box<PNode>, &'a String, &'a Option<Vec<Opt>>);

fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}
fn mul(a: Pt, k: f64) -> Pt {
    (a.0 * k, a.1 * k)
}
fn len(a: Pt) -> f64 {
    a.0.hypot(a.1)
}
fn unit(a: Pt) -> Pt {
    let l = len(a);
    if l < 1e-9 {
        (1.0, 0.0)
    } else {
        mul(a, 1.0 / l)
    }
}
fn dir(deg: f64) -> Pt {
    let r = deg.to_radians();
    (r.cos(), r.sin())
}
fn lerp(a: Pt, b: Pt, t: f64) -> Pt {
    add(a, mul(sub(b, a), t))
}
fn angle(a: Pt) -> f64 {
    a.1.atan2(a.0).to_degrees()
}

/// An affine map: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug)]
struct Tf {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Tf {
    const ID: Tf = Tf {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };
    fn apply(&self, p: Pt) -> Pt {
        (
            self.a * p.0 + self.c * p.1 + self.e,
            self.b * p.0 + self.d * p.1 + self.f,
        )
    }
    fn linear(&self, p: Pt) -> Pt {
        (self.a * p.0 + self.c * p.1, self.b * p.0 + self.d * p.1)
    }
    /// `self` after `m` (`m` applied first, in the local frame).
    fn pre(&self, m: Tf) -> Tf {
        Tf {
            a: self.a * m.a + self.c * m.b,
            b: self.b * m.a + self.d * m.b,
            c: self.a * m.c + self.c * m.d,
            d: self.b * m.c + self.d * m.d,
            e: self.a * m.e + self.c * m.f + self.e,
            f: self.b * m.e + self.d * m.f + self.f,
        }
    }
    fn inverse(&self) -> Tf {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return Tf::ID;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Tf {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        }
    }
}

/// The graphics state of a scope (SPEC §5.11: what a key changes).
#[derive(Clone, Debug)]
struct Gs {
    tf: Tf,
    xv: Pt,
    yv: Pt,
    color: Option<Color>,
    stroke: Option<Color>,
    fill: Option<Color>,
    text: Option<Color>,
    draw_on: bool,
    fill_on: bool,
    lw: f64,
    dash: Vec<String>,
    cap: LineCap,
    join: LineJoin,
    tips: (Tip, Tip),
    default_tip: Tip,
    rounded: Option<f64>,
    op: (f64, f64, f64),
    shorten: (f64, f64),
    node_dist: (String, String),
    shape: Shape,
    anchor: Option<String>,
    inner: (Option<String>, Option<String>),
    outer: Option<String>,
    min: (Option<String>, Option<String>),
    text_width: Option<String>,
    align: Option<char>,
    font: Vec<Node>,
    aspect: f64,
    clip: bool,
    bbox_path: bool,
}

impl Gs {
    fn new() -> Gs {
        Gs {
            tf: Tf::ID,
            xv: (CM, 0.0),
            yv: (0.0, CM),
            color: None,
            stroke: None,
            fill: None,
            text: None,
            draw_on: false,
            fill_on: false,
            lw: 0.4,
            dash: Vec::new(),
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            tips: (Tip::NONE, Tip::NONE),
            default_tip: Tip::new(TipKind::To),
            rounded: None,
            op: (1.0, 1.0, 1.0),
            shorten: (0.0, 0.0),
            node_dist: ("1cm".into(), "1cm".into()),
            shape: Shape::Rect,
            anchor: None,
            inner: (None, None),
            outer: None,
            min: (None, None),
            text_width: None,
            align: None,
            font: Vec::new(),
            aspect: 1.0,
            clip: false,
            bbox_path: false,
        }
    }
}

/// A placed node.
#[derive(Clone, Debug)]
struct NodeGeom {
    shape: Shape,
    /// Centre of the shape.
    c: Pt,
    /// Half width and half height of the shape (radii for circles and ellipses),
    /// without the outer sep.
    hw: f64,
    hh: f64,
    outer: f64,
    /// The text baseline's y and the text box's left x.
    base: f64,
    text_x: f64,
    ex: f64,
}

impl NodeGeom {
    fn point(p: Pt) -> NodeGeom {
        NodeGeom {
            shape: Shape::Point,
            c: p,
            hw: 0.0,
            hh: 0.0,
            outer: 0.0,
            base: p.1,
            text_x: p.0,
            ex: 0.0,
        }
    }

    /// The point of the border (outer sep included) in direction `d` from the centre.
    fn border_dir(&self, d: Pt) -> Pt {
        let (hw, hh) = (self.hw + self.outer, self.hh + self.outer);
        if self.shape == Shape::Point || (hw <= 0.0 && hh <= 0.0) {
            return self.c;
        }
        let u = unit(d);
        let k = match self.shape {
            Shape::Circle => hw,
            Shape::Ellipse => 1.0 / ((u.0 / hw).powi(2) + (u.1 / hh).powi(2)).sqrt(),
            Shape::Diamond => 1.0 / (u.0.abs() / hw + u.1.abs() / hh),
            Shape::Rect | Shape::Point | Shape::Split => {
                let kx = if u.0.abs() > 1e-9 {
                    hw / u.0.abs()
                } else {
                    f64::INFINITY
                };
                let ky = if u.1.abs() > 1e-9 {
                    hh / u.1.abs()
                } else {
                    f64::INFINITY
                };
                kx.min(ky)
            }
        };
        add(self.c, mul(u, k))
    }

    /// The border point towards `p`.
    fn border(&self, p: Pt) -> Pt {
        self.border_dir(sub(p, self.c))
    }

    fn anchor(&self, a: &str) -> Pt {
        let (hw, hh) = (self.hw + self.outer, self.hh + self.outer);
        let rect = self.shape == Shape::Rect;
        match a {
            "center" | "" => self.c,
            "base" => (self.c.0, self.base),
            "base east" => (self.c.0 + hw, self.base),
            "base west" => (self.c.0 - hw, self.base),
            "mid" => (self.c.0, self.base + self.ex / 2.0),
            "mid east" => (self.c.0 + hw, self.base + self.ex / 2.0),
            "mid west" => (self.c.0 - hw, self.base + self.ex / 2.0),
            "text" => (self.text_x, self.base),
            "north east" if rect => add(self.c, (hw, hh)),
            "north west" if rect => add(self.c, (-hw, hh)),
            "south east" if rect => add(self.c, (hw, -hh)),
            "south west" if rect => add(self.c, (-hw, -hh)),
            _ => {
                if let Some(d) = crate::packages::tikz::direction(a) {
                    let (dx, dy) = (f64::from(d.0), f64::from(d.1));
                    match self.shape {
                        Shape::Circle | Shape::Ellipse if dx != 0.0 && dy != 0.0 => {
                            // the border at 45°
                            add(self.c, (dx * hw * FRAC_1_SQRT_2, dy * hh * FRAC_1_SQRT_2))
                        }
                        _ => add(self.c, (dx * hw, dy * hh)),
                    }
                } else if let Ok(deg) = a.parse::<f64>() {
                    self.border_dir(dir(deg))
                } else {
                    self.c
                }
            }
        }
    }

    fn bbox(&self) -> [Pt; 2] {
        let (hw, hh) = (self.hw + self.outer, self.hh + self.outer);
        [sub(self.c, (hw, hh)), add(self.c, (hw, hh))]
    }
}

/// What the picture paints, in canvas coordinates.
enum Paint {
    Fill(Color, Vec<Seg>),
    Stroke(Box<StrokeSpec>, Vec<Seg>),
    Text(BoxNode, Pt, Option<Color>),
}

struct StrokeSpec {
    color: Color,
    width: f64,
    dash: Vec<f64>,
    cap: LineCap,
    join: LineJoin,
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    M(Pt),
    L(Pt),
    C(Pt, Pt, Pt),
    Z,
}

/// The picture interpreter.
struct Pic {
    nodes: HashMap<String, NodeGeom>,
    paints: Vec<Paint>,
    bb: Option<[Pt; 2]>,
    /// `\useasboundingbox`: the box is fixed.
    bb_fixed: bool,
}

impl Pic {
    fn grow(&mut self, p: Pt) {
        if self.bb_fixed || !p.0.is_finite() || !p.1.is_finite() {
            return;
        }
        let b = self.bb.get_or_insert([p, p]);
        b[0] = (b[0].0.min(p.0), b[0].1.min(p.1));
        b[1] = (b[1].0.max(p.0), b[1].1.max(p.1));
    }
    fn grow_segs(&mut self, segs: &[Seg]) {
        for s in segs {
            match *s {
                Seg::M(p) | Seg::L(p) => self.grow(p),
                Seg::C(a, b, c) => {
                    self.grow(a);
                    self.grow(b);
                    self.grow(c);
                }
                Seg::Z => {}
            }
        }
    }
}

/// A path being built: segments plus the current point.
struct Builder {
    segs: Vec<Seg>,
    /// Current point (canvas).
    cur: Option<Pt>,
    /// The node the current point is the centre of (lines start at its border).
    cur_node: Option<String>,
    /// The subpath start (for `cycle`).
    start: Option<Pt>,
    /// The last emitted point.
    last: Option<Pt>,
    /// The previous segment, for nodes along it: (from, to, controls).
    prev_seg: Option<Span>,
}

impl Builder {
    fn move_to(&mut self, p: Pt) {
        self.segs.push(Seg::M(p));
        self.start = Some(p);
        self.last = Some(p);
    }
    fn ensure_start(&mut self, p: Pt) {
        if self.last.is_none_or(|l| len(sub(l, p)) > 1e-6) {
            self.move_to(p);
        }
    }
    fn line_to(&mut self, p: Pt) {
        self.segs.push(Seg::L(p));
        self.last = Some(p);
    }
    fn curve_to(&mut self, a: Pt, b: Pt, c: Pt) {
        self.segs.push(Seg::C(a, b, c));
        self.last = Some(c);
    }
}

/// Bézier segments of an ellipse arc about `c` with axis vectors `rx`, `ry`, from
/// `a0` to `a1` degrees.
fn arc_segs(c: Pt, rx: Pt, ry: Pt, a0: f64, a1: f64, out: &mut Vec<Seg>, first: bool) {
    let n = ((a1 - a0).abs() / 90.0).ceil().max(1.0);
    let step = (a1 - a0) / n;
    let at = |deg: f64| -> Pt {
        let r = deg.to_radians();
        add(c, add(mul(rx, r.cos()), mul(ry, r.sin())))
    };
    let tan = |deg: f64| -> Pt {
        let r = deg.to_radians();
        add(mul(rx, -r.sin()), mul(ry, r.cos()))
    };
    if first {
        out.push(Seg::M(at(a0)));
    }
    let k = 4.0 / 3.0 * (step.to_radians() / 4.0).tan();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    for i in 0..n as usize {
        #[allow(clippy::cast_precision_loss)]
        let s = a0 + step * i as f64;
        let e = s + step;
        let p0 = at(s);
        let p3 = at(e);
        out.push(Seg::C(add(p0, mul(tan(s), k)), sub(p3, mul(tan(e), k)), p3));
    }
}

impl Engine<'_> {
    /// A TikZ picture (SPEC §5.11): an inline box.
    pub(crate) fn tikz_picture(&mut self, p: &Picture) {
        let b = self.picture_box(p, None);
        self.push_node(b.into_hlist());
        self.push_item(HItem::Sf(1000));
    }

    /// Draws the `overlay` pictures of a composed page at their places (SPEC §5.11):
    /// pgf's `remember picture, overlay` with the `current page` node, here the media
    /// box in the picture's coordinates. Each picture waited as a
    /// [`PageMarker::TikzOverlay`] marker in an empty box and is typeset now, in the
    /// state it was read in.
    pub(crate) fn place_tikz_overlays(&mut self, pb: &mut folio_layout::PageBox) {
        if self.tikz_overlays.is_empty() {
            return;
        }
        let mut at = Vec::new();
        overlay_marks_v(&pb.content, i64::from(pb.x.0), i64::from(pb.y.0), &mut at);
        let (pw, ph) = (pb.width.to_pt_f64(), pb.height.to_pt_f64());
        let mut boxes = Vec::new();
        for (id, h, v) in at {
            let Some(&super::PageMarker::TikzOverlay(k)) = self.markers.get(id.0 as usize) else {
                continue;
            };
            let Some((pic, st)) = self.tikz_overlays.get(k).cloned() else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)]
            let (x, y) = (h as f64 / 65536.0, ph - v as f64 / 65536.0);
            let page = [(-x, -y), (pw - x, ph - y)];
            let b = self.with_state(st, |e| e.picture_box(&pic, Some(page)));
            boxes.push((id, b));
        }
        replace_marks(&mut pb.content.list, &mut boxes);
    }

    /// `page`: an `overlay` picture placed on its page, whose media box (`current
    /// page`) is at these corners of the picture's coordinates; `None` with `overlay`
    /// defers the picture to the composition of its page.
    fn picture_box(&mut self, p: &Picture, page: Option<[Pt; 2]>) -> BoxNode {
        let mut pic = Pic {
            nodes: HashMap::new(),
            paints: Vec::new(),
            bb: None,
            bb_fixed: false,
        };
        let mut gs = Gs::new();
        let mut overlay = false;
        let mut baseline: Option<Option<Coord>> = None;
        for o in &p.opts {
            match o {
                Opt::Overlay => overlay = true,
                Opt::Baseline(b) => baseline = Some(b.clone()),
                _ => {}
            }
        }
        if overlay && page.is_none() {
            // it takes no room; drawn when the page is composed
            let k = self.tikz_overlays.len();
            self.tikz_overlays.push((p.clone(), self.st().clone()));
            let m = self.marker(super::PageMarker::TikzOverlay(k));
            return BoxNode {
                list: vec![m],
                ..BoxNode::default()
            };
        }
        self.tikz_apply(&mut gs, &p.opts, false, &pic);
        if let Some([lo, hi]) = page {
            pic.nodes.insert("current page".into(), bb_node(lo, hi));
        }
        self.tikz_stmts(&p.body, &gs, &mut pic);
        if page.is_some() {
            // the paints about the picture's origin, in a box of no size
            let mut b = self.tikz_emit(pic.paints, (0.0, 0.0), (0.0, 0.0), 0.0);
            b.width = Scaled::ZERO;
            b.height = Scaled::ZERO;
            b.depth = Scaled::ZERO;
            return b;
        }
        let [lo, hi] = pic.bb.unwrap_or([(0.0, 0.0), (0.0, 0.0)]);
        let base = match baseline {
            None => lo.1,
            Some(None) => 0.0,
            Some(Some(c)) => {
                let cur = None;
                pic.nodes
                    .insert("current bounding box".into(), bb_node(lo, hi));
                self.tikz_point(&c, &gs, &pic, cur).1
            }
        };
        self.tikz_emit(pic.paints, lo, hi, base)
    }

    /// Lowers the paints to an hbox whose origin is the bounding box's left edge at
    /// the baseline `base`.
    fn tikz_emit(&mut self, paints: Vec<Paint>, lo: Pt, hi: Pt, base: f64) -> BoxNode {
        let sp = |v: f64| Scaled((v * 65536.0).round() as i32);
        let pt = |p: Pt| (sp(p.0 - lo.0), sp(p.1 - base));
        let segs = |v: &[Seg]| -> Vec<PathSeg> {
            v.iter()
                .map(|s| match *s {
                    Seg::M(p) => {
                        let (x, y) = pt(p);
                        PathSeg::MoveTo(x, y)
                    }
                    Seg::L(p) => {
                        let (x, y) = pt(p);
                        PathSeg::LineTo(x, y)
                    }
                    Seg::C(a, b, c) => PathSeg::CurveTo([pt(a), pt(b), pt(c)]),
                    Seg::Z => PathSeg::Close,
                })
                .collect()
        };
        let mut list = Vec::new();
        for p in paints {
            match p {
                Paint::Fill(color, v) => {
                    list.push(LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(
                        FillPath {
                            color,
                            even_odd: false,
                            segments: segs(&v),
                        },
                    )))));
                }
                Paint::Stroke(s, v) => {
                    list.push(LNode::Whatsit(Box::new(Whatsit::Stroke(Box::new(
                        StrokePath {
                            color: s.color,
                            width: sp(s.width),
                            cap: s.cap,
                            join: s.join,
                            dash: s.dash.iter().map(|d| sp(*d)).collect(),
                            dash_phase: Scaled::ZERO,
                            segments: segs(&v),
                        },
                    )))));
                }
                Paint::Text(mut b, at, color) => {
                    let (x, y) = pt(at);
                    let w = b.width;
                    b.shift = -y;
                    list.push(LNode::kern(x));
                    if let Some(c) = color {
                        list.push(LNode::Whatsit(Box::new(Whatsit::Color(ColorOp::Push(c)))));
                    }
                    list.push(b.into_hlist());
                    if color.is_some() {
                        list.push(LNode::Whatsit(Box::new(Whatsit::Color(ColorOp::Pop))));
                    }
                    list.push(LNode::kern(-x - w));
                }
            }
        }
        BoxNode {
            width: sp(hi.0 - lo.0),
            height: sp(hi.1 - base).max(Scaled::ZERO),
            depth: sp(base - lo.1).max(Scaled::ZERO),
            list,
            ..BoxNode::default()
        }
    }

    // ------------------------------------------------------------ values

    /// Evaluates an expression: `(value, has a unit)`.
    fn tikz_val(&mut self, s: &str) -> Option<math::Val> {
        let f = self.font();
        let (em, ex) = (
            self.fonts.get(f).quad().to_pt_f64(),
            self.fonts.get(f).x_height().to_pt_f64(),
        );
        let env = Env { e: self, em, ex };
        let v = math::eval(s, &env);
        if v.is_none() && !s.trim().is_empty() {
            self.warn_once(
                &format!("tikz-expr:{s}"),
                format!("cannot evaluate the TikZ expression `{s}`; using 0"),
            );
        }
        v
    }

    /// A length in points (a number without a unit is in points).
    fn tikz_len(&mut self, s: &str) -> f64 {
        self.tikz_val(s).map_or(0.0, |v| v.v)
    }

    fn tikz_num(&mut self, s: &str) -> f64 {
        self.tikz_val(s).map_or(0.0, |v| v.v)
    }

    // ------------------------------------------------------------ options

    /// Applies options to a graphics state (`path`: the options of a path, where
    /// `draw`/`fill` switch painting on).
    #[allow(clippy::too_many_lines)]
    fn tikz_apply(&mut self, gs: &mut Gs, opts: &[Opt], path: bool, pic: &Pic) {
        for o in opts {
            match o {
                Opt::Draw(c) => match c {
                    None => gs.draw_on = false,
                    Some(c) => {
                        gs.draw_on = gs.draw_on || path;
                        if let Some(c) = c {
                            gs.stroke = Some(*c);
                        }
                    }
                },
                Opt::Fill(c) => match c {
                    None => gs.fill_on = false,
                    Some(c) => {
                        gs.fill_on = gs.fill_on || path;
                        if let Some(c) = c {
                            gs.fill = Some(*c);
                        }
                    }
                },
                Opt::Color(c) => {
                    gs.color = Some(*c);
                    gs.stroke = None;
                    gs.fill = None;
                    gs.text = None;
                }
                Opt::Text(c) => gs.text = Some(*c),
                Opt::LineWidth(w) => gs.lw = self.tikz_len(w),
                Opt::Dash(d) => gs.dash.clone_from(d),
                Opt::Opacity(v, which) => {
                    if which.contains('d') {
                        gs.op.0 = *v;
                    }
                    if which.contains('f') {
                        gs.op.1 = *v;
                    }
                    if which.contains('t') {
                        gs.op.2 = *v;
                    }
                }
                Opt::Arrows(a, b) => gs.tips = (*a, *b),
                Opt::DefaultTip(t) => gs.default_tip = *t,
                Opt::Rounded(r) => gs.rounded = r.as_ref().map(|r| self.tikz_len(r)),
                Opt::Cap(c) => gs.cap = *c,
                Opt::Join(j) => gs.join = *j,
                Opt::Scale(s, which) => {
                    let k = self.tikz_num(s);
                    let (sx, sy) = match which {
                        'x' => (k, 1.0),
                        'y' => (1.0, k),
                        _ => (k, k),
                    };
                    gs.tf = gs.tf.pre(Tf {
                        a: sx,
                        d: sy,
                        ..Tf::ID
                    });
                }
                Opt::Shift(s, which) => {
                    let v = self.tikz_len(s);
                    let (dx, dy) = if *which == 'x' { (v, 0.0) } else { (0.0, v) };
                    gs.tf = gs.tf.pre(Tf {
                        e: dx,
                        f: dy,
                        ..Tf::ID
                    });
                }
                Opt::ShiftTo(c) => {
                    // the shift vector in the current frame
                    let local = Gs {
                        tf: Tf::ID,
                        ..gs.clone()
                    };
                    let (dx, dy) = self.tikz_point(c, &local, pic, None);
                    gs.tf = gs.tf.pre(Tf {
                        e: dx,
                        f: dy,
                        ..Tf::ID
                    });
                }
                Opt::Rotate(r) => {
                    let (c, s) = dir(self.tikz_num(r));
                    gs.tf = gs.tf.pre(Tf {
                        a: c,
                        b: s,
                        c: -s,
                        d: c,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                Opt::Unit(axis, u) => {
                    let v = match u {
                        UnitVec::Len(l) => {
                            let l = self.tikz_len(l);
                            if *axis == 'x' {
                                (l, 0.0)
                            } else {
                                (0.0, l)
                            }
                        }
                        UnitVec::Vec(c) => {
                            let local = Gs {
                                tf: Tf::ID,
                                ..gs.clone()
                            };
                            self.tikz_point(c, &local, pic, None)
                        }
                    };
                    if *axis == 'x' {
                        gs.xv = v;
                    } else {
                        gs.yv = v;
                    }
                }
                Opt::Shorten(w, l) => {
                    let v = self.tikz_len(l);
                    if *w == '<' {
                        gs.shorten.0 = v;
                    } else {
                        gs.shorten.1 = v;
                    }
                }
                Opt::Shape(s) => gs.shape = *s,
                Opt::Anchor(a) => gs.anchor = Some(a.clone()),
                Opt::InnerSep(v, w) => {
                    if *w != 'y' {
                        gs.inner.0 = Some(v.clone());
                    }
                    if *w != 'x' {
                        gs.inner.1 = Some(v.clone());
                    }
                }
                Opt::OuterSep(v) => gs.outer = Some(v.clone()),
                Opt::MinSize(v, w) => {
                    if *w != 'h' {
                        gs.min.0 = Some(v.clone());
                    }
                    if *w != 'w' {
                        gs.min.1 = Some(v.clone());
                    }
                }
                Opt::TextWidth(v) => gs.text_width = Some(v.clone()),
                Opt::Align(a) => gs.align = Some(*a),
                Opt::Font(f) => gs.font.clone_from(f),
                Opt::NodeDistance(a, b) => {
                    gs.node_dist = (a.clone(), b.clone().unwrap_or_else(|| a.clone()));
                }
                Opt::Aspect(a) => gs.aspect = *a,
                Opt::Clip => gs.clip = true,
                Opt::BoundingBox => gs.bbox_path = true,
                // node placement and path-operation keys are read where they apply
                Opt::Place(_)
                | Opt::Pos(_)
                | Opt::Sloped
                | Opt::Label(..)
                | Opt::Bend(_)
                | Opt::OutIn(..)
                | Opt::Looseness(_)
                | Opt::Loop(_)
                | Opt::Radius(..)
                | Opt::Angle(..)
                | Opt::Step(..)
                | Opt::Baseline(_)
                | Opt::Overlay
                | Opt::Double
                | Opt::Fit(_)
                | Opt::Name(_)
                | Opt::Background
                | Opt::Hidden
                | Opt::PartFill(_)
                | Opt::Ignored => {}
            }
        }
    }

    // ------------------------------------------------------------ statements

    fn tikz_stmts(&mut self, stmts: &[Stmt], gs: &Gs, pic: &mut Pic) {
        // pgf's `\pgf@relevantforpicturesizefalse` after a clip (and after `use as
        // bounding box`) lasts to the end of the scope: later paths of the scope do
        // not enlarge the picture
        let fixed = pic.bb_fixed;
        for s in stmts {
            match s {
                Stmt::Scope(opts, body) => {
                    let mut g = gs.clone();
                    self.tikz_apply(&mut g, opts, false, pic);
                    if opts.contains(&Opt::Background) {
                        // painted behind what the picture painted so far
                        let front = std::mem::take(&mut pic.paints);
                        self.tikz_stmts(body, &g, pic);
                        pic.paints.extend(front);
                    } else {
                        self.tikz_stmts(body, &g, pic);
                    }
                }
                Stmt::Path(p) => {
                    self.tikz_path(p, gs, pic);
                    if p.opts.contains(&Opt::Clip) && pic.bb.is_some() {
                        pic.bb_fixed = true;
                    }
                }
            }
        }
        pic.bb_fixed = fixed;
    }

    /// The canvas point of a coordinate (`cur`: the current point, for relative
    /// coordinates).
    fn tikz_point(&mut self, c: &Coord, gs: &Gs, pic: &Pic, cur: Option<Pt>) -> Pt {
        let p = self.tikz_abs(&c.kind, gs, pic);
        match (c.rel, cur) {
            (Rel::Abs, _) | (_, None) => p,
            (_, Some(cur)) => {
                // relative: the vector of the coordinate without the translation
                let o = gs.tf.apply((0.0, 0.0));
                add(cur, sub(p, o))
            }
        }
    }

    fn tikz_abs(&mut self, k: &CoordKind, gs: &Gs, pic: &Pic) -> Pt {
        match k {
            CoordKind::Xy(x, y) => {
                let (vx, vy) = (self.tikz_val(x), self.tikz_val(y));
                let comp = |v: Option<math::Val>, u: Pt, axis: Pt| -> Pt {
                    match v {
                        Some(v) if v.dim => mul(axis, v.v),
                        Some(v) => mul(u, v.v),
                        None => (0.0, 0.0),
                    }
                };
                let local = add(comp(vx, gs.xv, (1.0, 0.0)), comp(vy, gs.yv, (0.0, 1.0)));
                gs.tf.apply(local)
            }
            CoordKind::Polar(a, r) => {
                let a = self.tikz_num(a);
                let (rx, ry) = match r.split_once(" and ") {
                    Some((x, y)) => (x.to_string(), y.to_string()),
                    None => (r.clone(), r.clone()),
                };
                let (vx, vy) = (self.tikz_val(&rx), self.tikz_val(&ry));
                let (c, s) = dir(a);
                let comp = |v: Option<math::Val>, u: Pt, axis: Pt, k: f64| -> Pt {
                    match v {
                        Some(v) if v.dim => mul(axis, v.v * k),
                        Some(v) => mul(u, v.v * k),
                        None => (0.0, 0.0),
                    }
                };
                let local = add(
                    comp(vx, gs.xv, (1.0, 0.0), c),
                    comp(vy, gs.yv, (0.0, 1.0), s),
                );
                gs.tf.apply(local)
            }
            CoordKind::Node(name, anchor) => {
                if let Some(n) = pic.nodes.get(name) {
                    return n.anchor(anchor.as_deref().unwrap_or("center"));
                }
                self.warn_once(
                    &format!("tikz-node:{name}"),
                    format!("TikZ node `{name}` is not defined; (0,0) is used"),
                );
                gs.tf.apply((0.0, 0.0))
            }
            CoordKind::Perp(a, b, xfirst) => {
                let pa = self.tikz_point(a, gs, pic, None);
                let pb = self.tikz_point(b, gs, pic, None);
                if *xfirst {
                    (pa.0, pb.1)
                } else {
                    (pb.0, pa.1)
                }
            }
            CoordKind::Calc(terms) => self.tikz_calc(terms, gs, pic),
            CoordKind::Opts(opts, c) => {
                let mut g = gs.clone();
                self.tikz_apply(&mut g, opts, false, pic);
                let p = self.tikz_point(c, &g, pic, None);
                // a node's anchor is not transformed: the options' shift moves it
                if matches!(c.kind, CoordKind::Xy(..) | CoordKind::Polar(..)) {
                    p
                } else {
                    add(p, (g.tf.e - gs.tf.e, g.tf.f - gs.tf.f))
                }
            }
        }
    }

    fn tikz_calc(&mut self, terms: &[CalcTerm], gs: &Gs, pic: &Pic) -> Pt {
        let mut acc = (0.0, 0.0);
        for t in terms {
            let mut p = self.tikz_point(&t.base, gs, pic, None);
            for (f, target) in &t.partway {
                let q = self.tikz_point(target, gs, pic, None);
                match self.tikz_val(f) {
                    Some(v) if v.dim => p = add(p, mul(unit(sub(q, p)), v.v)),
                    Some(v) => p = lerp(p, q, v.v),
                    None => {}
                }
            }
            if let Some(f) = &t.factor {
                p = mul(p, self.tikz_num(f));
            }
            acc = if t.neg { sub(acc, p) } else { add(acc, p) };
        }
        acc
    }

    /// A coordinate as a path point: its canvas position and the node it names (a
    /// bare node name: lines to it stop at its border).
    fn tikz_target(
        &mut self,
        c: &Coord,
        gs: &Gs,
        pic: &Pic,
        cur: Option<Pt>,
    ) -> (Pt, Option<String>) {
        let p = self.tikz_point(c, gs, pic, cur);
        let n = match &c.kind {
            CoordKind::Node(name, None) if c.rel == Rel::Abs => pic
                .nodes
                .get(name)
                .filter(|n| n.shape != Shape::Point)
                .map(|_| name.clone()),
            _ => None,
        };
        (p, n)
    }

    // ------------------------------------------------------------ paths

    #[allow(clippy::too_many_lines)]
    fn tikz_path(&mut self, p: &Path, parent: &Gs, pic: &mut Pic) {
        let covered;
        let p = if !p.hidden && p.opts.contains(&Opt::Hidden) {
            covered = Path {
                hidden: true,
                ..p.clone()
            };
            &covered
        } else {
            p
        };
        let mut gs = parent.clone();
        gs.draw_on = false;
        gs.fill_on = false;
        gs.clip = false;
        gs.bbox_path = false;
        self.tikz_apply(&mut gs, &p.opts, true, pic);
        let mut b = Builder {
            segs: Vec::new(),
            cur: None,
            cur_node: None,
            start: None,
            last: None,
            prev_seg: None,
        };
        // nodes are drawn after the path; edges are paths of their own
        let mut later: Vec<(PNode, Pt)> = Vec::new();
        let mut edges: Vec<(Gs, Vec<Seg>)> = Vec::new();
        let mut pending: Vec<&PNode> = Vec::new();
        for (i, el) in p.items.iter().enumerate() {
            match el {
                El::Move(c) => {
                    let (pt, n) = self.tikz_target(c, &gs, pic, b.cur);
                    if c.rel != Rel::Plus {
                        b.cur = Some(pt);
                        b.cur_node = n;
                    }
                    b.last = None;
                    b.start = Some(pt);
                }
                El::Line(c) | El::Vh(c) | El::Hv(c) => {
                    let (t, tn) = self.tikz_target(c, &gs, pic, b.cur);
                    let Some(s) = b.cur else {
                        b.cur = Some(t);
                        b.cur_node = tn;
                        continue;
                    };
                    let corner = match el {
                        El::Vh(_) => Some((s.0, t.1)),
                        El::Hv(_) => Some((t.0, s.1)),
                        _ => None,
                    };
                    let towards_s = corner.unwrap_or(t);
                    let towards_t = corner.unwrap_or(s);
                    let a = match &b.cur_node {
                        Some(n) => pic.nodes[n].border(towards_s),
                        None => s,
                    };
                    let e = match &tn {
                        Some(n) => pic.nodes[n].border(towards_t),
                        None => t,
                    };
                    b.ensure_start(a);
                    if let Some(k) = corner {
                        b.line_to(k);
                    }
                    b.line_to(e);
                    b.prev_seg = Some((a, e, corner.map(|k| (k, k))));
                    if c.rel != Rel::Plus {
                        b.cur = Some(t);
                        b.cur_node = tn;
                    }
                    for n in pending.drain(..) {
                        later.push((n.clone(), pos_on(b.prev_seg, node_pos(n).unwrap_or(0.5))));
                    }
                }
                El::Curve(c1, c2, c) => {
                    let s = b.cur.unwrap_or((0.0, 0.0));
                    let k1 = self.tikz_point(c1, &gs, pic, Some(s));
                    let (t, tn) = self.tikz_target(c, &gs, pic, Some(s));
                    let k2 = match c2 {
                        Some(c2) => self.tikz_point(c2, &gs, pic, Some(t)),
                        None => k1,
                    };
                    let a = match &b.cur_node {
                        Some(n) => pic.nodes[n].border(k1),
                        None => s,
                    };
                    let e = match &tn {
                        Some(n) => pic.nodes[n].border(k2),
                        None => t,
                    };
                    b.ensure_start(a);
                    b.curve_to(k1, k2, e);
                    b.prev_seg = Some((a, e, Some((k1, k2))));
                    b.cur = Some(t);
                    b.cur_node = tn;
                }
                El::To {
                    edge,
                    opts,
                    target,
                    nodes,
                } => {
                    let s = b.cur.unwrap_or((0.0, 0.0));
                    let (t, tn) = self.tikz_target(target, &gs, pic, Some(s));
                    let mut g2 = gs.clone();
                    if *edge {
                        g2.draw_on = true;
                        g2.fill_on = false;
                        g2.tips = gs.tips;
                    }
                    self.tikz_apply(&mut g2, opts, true, pic);
                    let all: Vec<Opt> = p.opts.iter().chain(opts).cloned().collect();
                    let (a, k, e) =
                        self.tikz_to(&all, s, b.cur_node.as_deref(), t, tn.as_deref(), pic);
                    let seg = (a, e, k);
                    if *edge {
                        let mut v = vec![Seg::M(a)];
                        match k {
                            Some((k1, k2)) => v.push(Seg::C(k1, k2, e)),
                            None => v.push(Seg::L(e)),
                        }
                        edges.push((g2, v));
                    } else {
                        b.ensure_start(a);
                        match k {
                            Some((k1, k2)) => b.curve_to(k1, k2, e),
                            None => b.line_to(e),
                        }
                        b.prev_seg = Some(seg);
                    }
                    for n in nodes {
                        later.push((n.clone(), pos_on(Some(seg), node_pos(n).unwrap_or(0.5))));
                    }
                    if !*edge {
                        b.cur = Some(t);
                        b.cur_node = tn;
                    }
                }
                El::Rect(c) => {
                    let s = b.cur.unwrap_or((0.0, 0.0));
                    let t = self.tikz_point(c, &gs, pic, Some(s));
                    let inv = gs.tf.inverse();
                    let (ls, lt) = (inv.apply(s), inv.apply(t));
                    let corners = [ls, (lt.0, ls.1), lt, (ls.0, lt.1)].map(|q| gs.tf.apply(q));
                    b.move_to(corners[0]);
                    for q in &corners[1..] {
                        b.line_to(*q);
                    }
                    b.segs.push(Seg::Z);
                    b.prev_seg = Some((s, t, None));
                    b.cur = Some(t);
                    b.cur_node = None;
                    b.last = None;
                }
                El::Circle(o, _) | El::Ellipse(o, _) => {
                    let (rx, ry) = self.tikz_radii(o, el, &gs);
                    let c = b.cur.unwrap_or_else(|| gs.tf.apply((0.0, 0.0)));
                    arc_segs(c, rx, ry, 0.0, 360.0, &mut b.segs, true);
                    b.segs.push(Seg::Z);
                    b.last = None;
                }
                El::Arc(o, spec) => {
                    let s = b.cur.unwrap_or((0.0, 0.0));
                    let (mut a0, mut a1, mut d) = (0.0, 90.0, None);
                    let mut r = (String::from("1"), String::from("1"));
                    if let Some([x, y, z]) = spec {
                        a0 = self.tikz_num(x);
                        a1 = self.tikz_num(y);
                        r = match z.split_once(" and ") {
                            Some((p, q)) => (p.trim().into(), q.trim().into()),
                            None => (z.clone(), z.clone()),
                        };
                    }
                    for op in o {
                        match op {
                            Opt::Angle(v, 's') => a0 = self.tikz_num(v),
                            Opt::Angle(v, 'e') => a1 = self.tikz_num(v),
                            Opt::Angle(v, _) => d = Some(self.tikz_num(v)),
                            Opt::Radius(v, 'x') => r.0.clone_from(v),
                            Opt::Radius(v, 'y') => r.1.clone_from(v),
                            Opt::Radius(v, _) => r = (v.clone(), v.clone()),
                            _ => {}
                        }
                    }
                    if let Some(d) = d {
                        a1 = a0 + d;
                    }
                    let (rx, ry) = self.tikz_radius_vecs(&r.0, &r.1, &gs);
                    let start_off = add(
                        mul(rx, a0.to_radians().cos()),
                        mul(ry, a0.to_radians().sin()),
                    );
                    let c = sub(s, start_off);
                    if b.last.is_none() {
                        b.move_to(s);
                    }
                    arc_segs(c, rx, ry, a0, a1, &mut b.segs, false);
                    let e = add(
                        c,
                        add(
                            mul(rx, a1.to_radians().cos()),
                            mul(ry, a1.to_radians().sin()),
                        ),
                    );
                    b.last = Some(e);
                    b.cur = Some(e);
                    b.cur_node = None;
                }
                El::Grid(o, c) => {
                    let s = b.cur.unwrap_or((0.0, 0.0));
                    let t = self.tikz_point(c, &gs, pic, Some(s));
                    self.tikz_grid(o, s, t, &gs, &mut b.segs);
                    b.last = None;
                    b.cur = Some(t);
                }
                El::Cycle => {
                    if b.start.is_some() {
                        b.segs.push(Seg::Z);
                        b.cur = b.start;
                        b.last = None;
                    }
                }
                El::Node(n, inside) => {
                    if *inside {
                        pending.push(n);
                    } else if b.prev_seg.is_some() && node_pos(n).is_some() {
                        let at = pos_on(b.prev_seg, node_pos(n).unwrap_or(1.0));
                        later.push(((**n).clone(), at));
                    } else if i == 0 {
                        // `\node`: placed now, so that later coordinates can name it
                        let at = b.cur.unwrap_or_else(|| gs.tf.apply((0.0, 0.0)));
                        let name = self.tikz_node(n, &gs, at, p.hidden, pic);
                        if let Some(name) = name {
                            b.cur = Some(pic.nodes[&name].c);
                            b.cur_node = Some(name);
                        }
                    } else if b.cur.is_none() {
                        pending.push(n);
                    } else {
                        let at = b.cur.unwrap_or((0.0, 0.0));
                        later.push(((**n).clone(), at));
                    }
                }
                El::Coordinate(name) => {
                    let at = b.cur.unwrap_or((0.0, 0.0));
                    pic.nodes.insert(name.clone(), NodeGeom::point(at));
                }
            }
        }
        // nodes still waiting (`node` before any coordinate)
        for n in pending {
            let at = b.cur.unwrap_or((0.0, 0.0));
            later.push((n.clone(), at));
        }
        self.tikz_paint(&gs, b.segs, p.hidden, pic);
        for (g, segs) in edges {
            self.tikz_paint(&g, segs, p.hidden, pic);
        }
        for (n, at) in later {
            self.tikz_node(&n, &gs, at, p.hidden, pic);
        }
    }

    /// The radius vectors of `circle`/`ellipse` (canvas, along the transformed axes).
    fn tikz_radii(&mut self, o: &[Opt], el: &El, gs: &Gs) -> (Pt, Pt) {
        let mut r = (String::from("1pt"), String::from("1pt"));
        match el {
            El::Circle(_, Some(s)) => r = (s.clone(), s.clone()),
            El::Ellipse(_, Some((a, b))) => r = (a.clone(), b.clone()),
            _ => {}
        }
        for op in o {
            match op {
                Opt::Radius(v, 'x') => r.0.clone_from(v),
                Opt::Radius(v, 'y') => r.1.clone_from(v),
                Opt::Radius(v, _) => r = (v.clone(), v.clone()),
                _ => {}
            }
        }
        self.tikz_radius_vecs(&r.0, &r.1, gs)
    }

    fn tikz_radius_vecs(&mut self, rx: &str, ry: &str, gs: &Gs) -> (Pt, Pt) {
        let v = |e: &mut Self, s: &str, u: Pt, axis: Pt| -> Pt {
            match e.tikz_val(s) {
                Some(v) if v.dim => mul(axis, v.v),
                Some(v) => mul(u, v.v),
                None => (0.0, 0.0),
            }
        };
        let a = v(self, rx, gs.xv, (1.0, 0.0));
        let b = v(self, ry, gs.yv, (0.0, 1.0));
        (gs.tf.linear(a), gs.tf.linear(b))
    }

    fn tikz_grid(&mut self, o: &[Opt], s: Pt, t: Pt, gs: &Gs, out: &mut Vec<Seg>) {
        let mut step = (String::from("1"), String::from("1"));
        for op in o {
            match op {
                Opt::Step(v, 'x') => step.0.clone_from(v),
                Opt::Step(v, 'y') => step.1.clone_from(v),
                Opt::Step(v, _) => step = (v.clone(), v.clone()),
                _ => {}
            }
        }
        let inv = gs.tf.inverse();
        let (ls, lt) = (inv.apply(s), inv.apply(t));
        let sx = match self.tikz_val(&step.0) {
            Some(v) if v.dim => v.v,
            Some(v) => v.v * len(gs.xv),
            None => CM,
        };
        let sy = match self.tikz_val(&step.1) {
            Some(v) if v.dim => v.v,
            Some(v) => v.v * len(gs.yv),
            None => CM,
        };
        if sx <= 0.01 || sy <= 0.01 {
            return;
        }
        let (x0, x1) = (ls.0.min(lt.0), ls.0.max(lt.0));
        let (y0, y1) = (ls.1.min(lt.1), ls.1.max(lt.1));
        let mut x = (x0 / sx - 1e-6).ceil() * sx;
        let mut n = 0;
        while x <= x1 + 1e-6 && n < 2000 {
            out.push(Seg::M(gs.tf.apply((x, y0))));
            out.push(Seg::L(gs.tf.apply((x, y1))));
            x += sx;
            n += 1;
        }
        let mut y = (y0 / sy - 1e-6).ceil() * sy;
        while y <= y1 + 1e-6 && n < 4000 {
            out.push(Seg::M(gs.tf.apply((x0, y))));
            out.push(Seg::L(gs.tf.apply((x1, y))));
            y += sy;
            n += 1;
        }
    }

    /// A `to`/`edge` connection: start, Bézier controls (none: a line), end.
    #[allow(clippy::type_complexity)]
    fn tikz_to(
        &mut self,
        opts: &[Opt],
        s: Pt,
        sn: Option<&str>,
        t: Pt,
        tn: Option<&str>,
        pic: &Pic,
    ) -> (Pt, Option<(Pt, Pt)>, Pt) {
        let (mut out, mut inn, mut loose) = (None, None, 1.0);
        let mut lp = None;
        for o in opts {
            match o {
                Opt::Bend(a) => {
                    let th = angle(sub(t, s));
                    out = Some(th + a);
                    inn = Some(th + 180.0 - a);
                }
                Opt::OutIn('o', a) => out = Some(*a),
                Opt::OutIn(_, a) => inn = Some(*a),
                Opt::Looseness(l) => loose = *l,
                Opt::Loop(d) => lp = Some(*d),
                _ => {}
            }
        }
        if let Some(d) = lp {
            out = Some(d + 15.0);
            inn = Some(d - 15.0);
        }
        let bord = |n: Option<&str>, p: Pt, d: Option<Pt>, toward: Pt| -> Pt {
            match n.and_then(|n| pic.nodes.get(n)) {
                Some(g) => match d {
                    Some(d) => g.border_dir(d),
                    None => g.border(toward),
                },
                None => p,
            }
        };
        match (out, inn) {
            (None, None) => {
                let a = bord(sn, s, None, t);
                let e = bord(tn, t, None, s);
                (a, None, e)
            }
            (o, i) => {
                let th = angle(sub(t, s));
                let o = o.unwrap_or(th);
                let i = i.unwrap_or(th + 180.0);
                let a = bord(sn, s, Some(dir(o)), t);
                let e = bord(tn, t, Some(dir(i)), s);
                let mut dist = len(sub(e, a)) * 0.3915 * loose;
                if lp.is_some() {
                    dist = dist.max(5.0 * CM / 10.0 * 1.6);
                }
                (
                    a,
                    Some((add(a, mul(dir(o), dist)), add(e, mul(dir(i), dist)))),
                    e,
                )
            }
        }
    }

    /// Paints a path: fill, then stroke with its arrow tips.
    fn tikz_paint(&mut self, gs: &Gs, mut segs: Vec<Seg>, hidden: bool, pic: &mut Pic) {
        if segs.is_empty() {
            return;
        }
        if gs.bbox_path {
            pic.grow_segs(&segs);
            pic.bb_fixed = true;
            return;
        }
        if let Some(r) = gs.rounded {
            segs = round_corners(&segs, r);
        }
        let black = Color::Gray(0);
        let base = gs.color.unwrap_or(black);
        if gs.fill_on && !gs.clip {
            let c = mix(gs.fill.unwrap_or(base), gs.op.1);
            if !hidden {
                pic.paints.push(Paint::Fill(c, segs.clone()));
            }
        }
        pic.grow_segs(&segs);
        if !gs.draw_on || gs.clip {
            return;
        }
        let color = mix(gs.stroke.unwrap_or(base), gs.op.0);
        let lw = gs.lw;
        // a stroked path counts half its line width around its points' box
        let mut tmp = Pic {
            nodes: HashMap::new(),
            paints: Vec::new(),
            bb: None,
            bb_fixed: false,
        };
        tmp.grow_segs(&segs);
        if let Some([lo, hi]) = tmp.bb {
            pic.grow(sub(lo, (lw / 2.0, lw / 2.0)));
            pic.grow(add(hi, (lw / 2.0, lw / 2.0)));
        }
        let mut tips = Vec::new();
        let (t0, t1) = gs.tips;
        let resolve = |t: Tip| {
            if t.kind == TipKind::Default {
                gs.default_tip
            } else {
                t
            }
        };
        let (t0, t1) = (resolve(t0), resolve(t1));
        let closed = matches!(segs.last(), Some(Seg::Z));
        if !closed {
            if t1.kind != TipKind::None || gs.shorten.1 > 0.0 {
                end_tip(&mut segs, t1, lw, gs.shorten.1, false, &mut tips);
            }
            if t0.kind != TipKind::None || gs.shorten.0 > 0.0 {
                end_tip(&mut segs, t0, lw, gs.shorten.0, true, &mut tips);
            }
        }
        let dash: Vec<f64> = gs
            .dash
            .iter()
            .map(|d| {
                if d == "\\pgflinewidth" {
                    lw
                } else {
                    self.tikz_len(d)
                }
            })
            .collect();
        // only arrows.meta tips count in the bounding box (pgf)
        for (fill, meta, v) in &tips {
            if *meta {
                pic.grow_segs(v);
            }
            if hidden {
                continue;
            }
            if *fill {
                pic.paints.push(Paint::Fill(color, v.clone()));
            } else {
                pic.paints.push(Paint::Stroke(
                    Box::new(StrokeSpec {
                        color,
                        width: lw,
                        dash: Vec::new(),
                        cap: LineCap::Round,
                        join: LineJoin::Round,
                    }),
                    v.clone(),
                ));
            }
        }
        if !hidden {
            // tips first in the list would be painted under the line; keep pgf's order
            let at = pic.paints.len() - tips.len().min(pic.paints.len());
            pic.paints.insert(
                at,
                Paint::Stroke(
                    Box::new(StrokeSpec {
                        color,
                        width: lw,
                        dash,
                        cap: gs.cap,
                        join: gs.join,
                    }),
                    segs,
                ),
            );
        }
    }

    // ------------------------------------------------------------ nodes

    /// Typesets and places a node at `at` (its position on the path), registers
    /// its name and paints it. Returns its name.
    #[allow(clippy::too_many_lines)]
    fn tikz_node(
        &mut self,
        n: &PNode,
        parent: &Gs,
        at: Pt,
        hidden: bool,
        pic: &mut Pic,
    ) -> Option<String> {
        let hidden = hidden || n.opts.contains(&Opt::Hidden);
        let mut gs = parent.clone();
        gs.draw_on = false;
        gs.fill_on = false;
        gs.tips = (Tip::NONE, Tip::NONE);
        gs.shorten = (0.0, 0.0);
        gs.rounded = None;
        gs.dash = parent.dash.clone();
        let translation = (gs.tf.e, gs.tf.f);
        self.tikz_apply(&mut gs, &n.opts, true, pic);
        let shift = (gs.tf.e - translation.0, gs.tf.f - translation.1);
        let mut name = n.name.clone();
        let mut place = None;
        let mut labels = Vec::new();
        let mut fit = None;
        for o in &n.opts {
            match o {
                Opt::Place(p) => place = Some(p.clone()),
                Opt::Label(l, pos, edge) => labels.push((l, pos, edge)),
                Opt::Fit(f) => fit = Some(f),
                Opt::Name(s) => name = Some(s.clone()),
                _ => {}
            }
        }
        if n.point || gs.shape == Shape::Point {
            let p = match &n.at {
                Some(c) => self.tikz_point(c, &gs, pic, None),
                None => add(at, shift),
            };
            if let Some(nm) = &name {
                pic.nodes.insert(nm.clone(), NodeGeom::point(p));
            }
            return name;
        }
        // the text boxes (one per part of a `rectangle split`), in the node's font
        self.push_state();
        for f in &gs.font {
            if let Node::Font(d) = f {
                self.font_decl(*d);
            }
        }
        let em = self.em().to_pt_f64();
        let ex = self.ex().to_pt_f64();
        let mut boxes = Vec::with_capacity(1 + n.parts.len());
        for part in std::iter::once(&n.body).chain(&n.parts) {
            let mut body = gs.font.clone();
            body.extend(part.iter().cloned());
            boxes.push(self.tikz_text(&body, &gs));
        }
        if gs.shape != Shape::Split {
            boxes.truncate(1);
        }
        let ix = gs.inner.0.clone().map_or(em / 3.0, |s| self.tikz_len(&s));
        let iy = gs.inner.1.clone().map_or(em / 3.0, |s| self.tikz_len(&s));
        let minw = gs.min.0.clone().map_or(0.0, |s| self.tikz_len(&s));
        let minh = gs.min.1.clone().map_or(0.0, |s| self.tikz_len(&s));
        let outer = gs.outer.clone().map_or(gs.lw / 2.0, |s| self.tikz_len(&s));
        self.pop_state();
        let pt = Scaled::to_pt_f64;
        let w = boxes.iter().map(|b| pt(b.width)).fold(0.0, f64::max);
        let (h, d) = (pt(boxes[0].height), pt(boxes[0].depth));
        // half sizes of the shape around the text (with inner sep); a split shape
        // stacks its parts, each with its inner sep
        let tall: f64 = boxes
            .iter()
            .map(|b| pt(b.height) + pt(b.depth) + 2.0 * iy)
            .sum();
        let (mut wx, mut wy) = (w / 2.0 + ix, tall / 2.0);
        let size = |wx, wy| (wx, wy, minw, minh, ix, iy);
        if let Some(f) = fit {
            // `fit`: the box of the points and nodes, plus inner sep
            let mut lo = (f64::INFINITY, f64::INFINITY);
            let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for c in f {
                let pts = match &c.kind {
                    CoordKind::Node(nm, None) => pic.nodes.get(nm).map(|g| g.bbox().to_vec()),
                    _ => None,
                }
                .unwrap_or_else(|| vec![self.tikz_point(c, &gs, pic, None)]);
                for p in pts {
                    lo = (lo.0.min(p.0), lo.1.min(p.1));
                    hi = (hi.0.max(p.0), hi.1.max(p.1));
                }
            }
            if lo.0.is_finite() {
                wx = wx.max((hi.0 - lo.0) / 2.0 + ix);
                wy = wy.max((hi.1 - lo.1) / 2.0 + iy);
                let c = lerp(lo, hi, 0.5);
                return self.tikz_finish_node(
                    n,
                    parent,
                    &gs,
                    name,
                    c,
                    size(wx, wy),
                    (outer, ex),
                    &boxes,
                    &labels,
                    hidden,
                    pic,
                );
            }
        }
        let (hw, hh) = shape_half(gs.shape, wx, wy, minw, minh, gs.aspect);
        // where the node goes and which of its anchors sits there
        let mut anchor = gs.anchor.clone();
        let mut pos = match &n.at {
            Some(c) => self.tikz_point(c, &gs, pic, None),
            None => add(at, shift),
        };
        if let Some(pl) = &place {
            // an `anchor=` written after the placement wins over the placement's own
            let last = |f: fn(&Opt) -> bool| n.opts.iter().rposition(f);
            let anchor_after =
                last(|o| matches!(o, Opt::Anchor(_))) > last(|o| matches!(o, Opt::Place(_)));
            let (p, own) = self.tikz_place(pl, &gs, pic, pos, shift);
            pos = p;
            if !anchor_after {
                anchor = Some(own.into());
            }
        }
        // the centre such that `anchor` lands on `pos`
        let probe = NodeGeom {
            shape: gs.shape,
            c: (0.0, 0.0),
            hw,
            hh,
            outer,
            base: if boxes.len() > 1 {
                hh - iy - h
            } else {
                (d - h) / 2.0
            },
            text_x: -w / 2.0,
            ex,
        };
        let off = probe.anchor(anchor.as_deref().unwrap_or("center"));
        let c = sub(pos, off);
        self.tikz_finish_node(
            n,
            parent,
            &gs,
            name,
            c,
            size(wx, wy),
            (outer, ex),
            &boxes,
            &labels,
            hidden,
            pic,
        )
    }

    /// Where a placed node goes (`above=of a`, `right of=b`, `below=2mm`) and the
    /// anchor of it that goes there.
    fn tikz_place(
        &mut self,
        pl: &Place,
        gs: &Gs,
        pic: &Pic,
        pos: Pt,
        shift: Pt,
    ) -> (Pt, &'static str) {
        let (dx, dy) = (f64::from(pl.dir.0), f64::from(pl.dir.1));
        let names = |d: (i8, i8)| match d {
            (0, 1) => ("south", "north"),
            (0, -1) => ("north", "south"),
            (1, 0) => ("west", "east"),
            (-1, 0) => ("east", "west"),
            (1, 1) => ("south west", "north east"),
            (-1, 1) => ("south east", "north west"),
            (1, -1) => ("north west", "south east"),
            _ => ("north east", "south west"),
        };
        let (own, side) = names(pl.dir);
        let Some(of) = &pl.of else {
            let v = pl.dist.as_deref().map_or(0.0, |d| self.tikz_len(d));
            return (add(pos, (dx * v, dy * v)), own);
        };
        let nd = self.tikz_node_dist(gs, pl.dist.as_deref());
        let of = of.trim();
        // `of a`, or `of a.south west` (a point)
        let (target, point) = match pic.nodes.get(of) {
            Some(t) => (Some(t), None),
            None => match of.rsplit_once('.') {
                Some((n, a)) => match pic.nodes.get(n.trim()) {
                    Some(t) => (None, Some(t.anchor(a.trim()))),
                    None => (None, None),
                },
                None => (None, None),
            },
        };
        let k = if pl.border || dx == 0.0 || dy == 0.0 {
            1.0
        } else {
            FRAC_1_SQRT_2
        };
        let step = (dx * nd.0 * k, dy * nd.1 * k);
        match (target, point) {
            (Some(t), _) if pl.border => (add(add(t.anchor(side), step), shift), own),
            // the old `right of=`: centre to centre
            (Some(t), _) => (add(add(t.c, step), shift), "center"),
            (None, Some(p)) => (
                add(add(p, step), shift),
                if pl.border { own } else { "center" },
            ),
            (None, None) => {
                self.warn_once(
                    &format!("tikz-node:{of}"),
                    format!("TikZ node `{of}` is not defined; (0,0) is used"),
                );
                (pos, own)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tikz_finish_node(
        &mut self,
        n: &PNode,
        parent: &Gs,
        gs: &Gs,
        name: Option<String>,
        c: Pt,
        size: (f64, f64, f64, f64, f64, f64),
        (outer, ex): (f64, f64),
        boxes: &[BoxNode],
        labels: &[LabelRef<'_>],
        hidden: bool,
        pic: &mut Pic,
    ) -> Option<String> {
        let (wx, wy, minw, minh, _, iy) = size;
        let (hw, hh) = shape_half(gs.shape, wx, wy, minw, minh, gs.aspect);
        let pt = Scaled::to_pt_f64;
        // each part's text: centred across, from the top down (one part: centred)
        let mut texts = Vec::with_capacity(boxes.len());
        let mut tops = Vec::with_capacity(boxes.len());
        let mut y = if boxes.len() > 1 {
            c.1 + hh
        } else {
            c.1 + (pt(boxes[0].height) + pt(boxes[0].depth)) / 2.0 + iy
        };
        for b in boxes {
            tops.push(y);
            let base = y - iy - pt(b.height);
            texts.push((c.0 - pt(b.width) / 2.0, base));
            y = base - pt(b.depth) - iy;
        }
        let geom = NodeGeom {
            shape: if gs.shape == Shape::Split {
                Shape::Rect
            } else {
                gs.shape
            },
            c,
            hw,
            hh,
            outer,
            base: texts[0].1,
            text_x: texts[0].0,
            ex,
        };
        // the shape: fill and draw
        let mut segs = Vec::new();
        match gs.shape {
            Shape::Circle | Shape::Ellipse => {
                arc_segs(c, (hw, 0.0), (0.0, hh), 0.0, 360.0, &mut segs, true);
                segs.push(Seg::Z);
            }
            Shape::Diamond => {
                segs.push(Seg::M(add(c, (hw, 0.0))));
                segs.push(Seg::L(add(c, (0.0, hh))));
                segs.push(Seg::L(add(c, (-hw, 0.0))));
                segs.push(Seg::L(add(c, (0.0, -hh))));
                segs.push(Seg::Z);
            }
            Shape::Rect | Shape::Point | Shape::Split => {
                segs.push(Seg::M(add(c, (-hw, -hh))));
                segs.push(Seg::L(add(c, (hw, -hh))));
                segs.push(Seg::L(add(c, (hw, hh))));
                segs.push(Seg::L(add(c, (-hw, hh))));
                segs.push(Seg::Z);
            }
        }
        if gs.shape == Shape::Split && !hidden {
            self.tikz_split_fills(gs, &n.opts, c, hw, hh, &tops[1..], pic);
        }
        let mut sg = gs.clone();
        sg.tips = (Tip::NONE, Tip::NONE);
        sg.clip = false;
        sg.bbox_path = false;
        if sg.draw_on || sg.fill_on {
            self.tikz_paint(&sg, segs, hidden, pic);
        }
        // the shape's box without the outer sep (pgf; a drawn border adds its half
        // line width)
        pic.grow(sub(c, (hw, hh)));
        pic.grow(add(c, (hw, hh)));
        if gs.shape == Shape::Split && sg.draw_on && !hidden {
            // the lines between the parts
            let mut v = Vec::new();
            for t in &tops[1..] {
                v.push(Seg::M((c.0 - hw, *t)));
                v.push(Seg::L((c.0 + hw, *t)));
            }
            let mut lg = sg.clone();
            lg.fill_on = false;
            lg.rounded = None;
            self.tikz_paint(&lg, v, hidden, pic);
        }
        if !hidden && !n.body.is_empty() {
            let color = gs.text.or(gs.color).map(|c| mix(c, gs.op.2));
            for (b, at) in boxes.iter().zip(texts) {
                pic.paints.push(Paint::Text(b.clone(), at, color));
            }
        }
        if let Some(nm) = &name {
            pic.nodes.insert(nm.clone(), geom.clone());
        }
        // labels and pins: nodes outside the border in their direction (a pin at
        // `pin distance`, 3ex, with an edge to it)
        for (l, pos, edge) in labels {
            let deg = match crate::packages::tikz::direction(pos) {
                Some(d) => angle((f64::from(d.0), f64::from(d.1))),
                None => pos.parse::<f64>().unwrap_or(90.0),
            };
            let mut at = geom.border_dir(dir(deg));
            if edge.is_some() {
                at = add(at, mul(dir(deg), 3.0 * ex));
            }
            let mut lg = parent.clone();
            lg.draw_on = false;
            lg.fill_on = false;
            lg.shape = Shape::Rect;
            lg.anchor = Some(opposite_anchor(deg));
            lg.min = (None, None);
            lg.text_width = None;
            lg.inner = (None, None);
            lg.tf.e = 0.0;
            lg.tf.f = 0.0;
            const PIN: &str = "\u{0}pin";
            let mut l2 = (**l).clone();
            l2.name = edge.is_some().then(|| PIN.to_string());
            self.tikz_node(&l2, &lg, at, hidden, pic);
            if let (Some(e), Some(p)) = (edge, pic.nodes.remove(PIN)) {
                let mut eg = parent.clone();
                eg.draw_on = false;
                eg.fill_on = false;
                eg.tips = (Tip::NONE, Tip::NONE);
                self.tikz_apply(&mut eg, e, true, pic);
                let a = geom.border(p.c);
                let b = p.border(geom.c);
                self.tikz_paint(&eg, vec![Seg::M(a), Seg::L(b)], hidden, pic);
            }
        }
        name
    }

    /// The part fills of a `rectangle split` (`rectangle split part fill`): filled
    /// behind the parts, the outer corners rounded as the shape's.
    #[allow(clippy::too_many_arguments)]
    fn tikz_split_fills(
        &mut self,
        gs: &Gs,
        opts: &[Opt],
        c: Pt,
        hw: f64,
        hh: f64,
        cuts: &[f64],
        pic: &mut Pic,
    ) {
        let Some(fills) = opts.iter().rev().find_map(|o| match o {
            Opt::PartFill(f) => Some(f),
            _ => None,
        }) else {
            return;
        };
        let mut edges = vec![c.1 + hh];
        edges.extend_from_slice(cuts);
        edges.push(c.1 - hh);
        let r = gs.rounded.unwrap_or(0.0);
        for (i, w) in edges.windows(2).enumerate() {
            let Some(color) = fills.get(i).or(fills.last()).copied().flatten() else {
                continue;
            };
            let (top, bot) = (w[0], w[1]);
            let rt = if i == 0 { r } else { 0.0 };
            let rb = if i + 2 == edges.len() { r } else { 0.0 };
            let segs = rounded_rect((c.0 - hw, bot), (c.0 + hw, top), rt, rb);
            pic.paints.push(Paint::Fill(mix(color, gs.op.1), segs));
        }
    }

    /// `node distance` (or a placement's own distance) as (x, y) in points; a number
    /// without a unit is in the x/y units, as the positioning library reads it.
    fn tikz_node_dist(&mut self, gs: &Gs, own: Option<&str>) -> (f64, f64) {
        let (a, b) = match own {
            Some(s) => match s.split_once(" and ") {
                Some((y, x)) => (x.trim().to_string(), y.trim().to_string()),
                None => (s.to_string(), s.to_string()),
            },
            None => (gs.node_dist.1.clone(), gs.node_dist.0.clone()),
        };
        let x = match self.tikz_val(&a) {
            Some(v) if v.dim => v.v,
            Some(v) => v.v * len(gs.xv),
            None => CM,
        };
        let y = match self.tikz_val(&b) {
            Some(v) if v.dim => v.v,
            Some(v) => v.v * len(gs.yv),
            None => CM,
        };
        (x, y)
    }

    /// The text of a node: an hbox, a paragraph of `text width`, or lines split at
    /// `\\` (with `align`).
    fn tikz_text(&mut self, body: &[Node], gs: &Gs) -> BoxNode {
        if let Some(tw) = &gs.text_width {
            let w = self.tikz_len(tw);
            let w = Scaled((w * 65536.0).round() as i32);
            // a `minipage[t]` with TikZ's text action: `align=left`/`right`/`center` are
            // ragged by at most 2em with fixed interword spaces; no `align` justifies
            let mut b = Vec::new();
            let set = |name: &str, value: &str| Node::SetLength {
                name: name.into(),
                value: crate::tree::LengthExpr(value.into()),
                add: false,
            };
            let (decl, skips): (ParDecl, &[&str]) = match gs.align {
                Some('c') => (ParDecl::Centering, &["leftskip", "rightskip"]),
                Some('r') => (ParDecl::RaggedLeft, &["leftskip"]),
                Some('l') => (ParDecl::RaggedRight, &["rightskip"]),
                _ => (ParDecl::Justified, &[]),
            };
            b.push(Node::Par(decl));
            for s in skips {
                b.push(set(s, "0pt plus 2em"));
            }
            if !skips.is_empty() {
                b.push(set("spaceskip", ".3333em"));
                b.push(set("xspaceskip", ".5em"));
            }
            b.extend(body.iter().cloned());
            let list = self.vlist_of(&b, w, true);
            let mut v = super::vbox_nat(list);
            v.width = w;
            return top_aligned(v);
        }
        let has_break = body.iter().any(|n| matches!(n, Node::LineBreak { .. }));
        if has_break {
            // lines, each aligned, stacked at the baseline skip
            let mut lines: Vec<Vec<Node>> = vec![Vec::new()];
            let mut extra: Vec<Scaled> = vec![Scaled::ZERO];
            let font: Vec<Node> = gs.font.clone();
            for n in body {
                if let Node::LineBreak { space, .. } = n {
                    lines.push(font.clone());
                    extra.push(space.as_ref().map_or(Scaled::ZERO, |s| self.dimen_of(&s.0)));
                } else if let Some(l) = lines.last_mut() {
                    l.push(n.clone());
                }
            }
            let boxes: Vec<BoxNode> = lines.iter().map(|l| self.hbox_of(l)).collect();
            let wmax = boxes.iter().map(|b| b.width).max().unwrap_or(Scaled::ZERO);
            let skip = self.baselineskip().width;
            let mut list = Vec::new();
            let mut prev_depth: Option<Scaled> = None;
            for (b, x) in boxes.into_iter().zip(extra) {
                let pad = wmax - b.width;
                let (l, r) = match gs.align {
                    Some('r') => (pad, Scaled::ZERO),
                    Some('l') | None => (Scaled::ZERO, pad),
                    _ => (pad.div_int(2), pad - pad.div_int(2)),
                };
                if let Some(pd) = prev_depth {
                    let g = skip + x - pd - b.height;
                    list.push(LNode::kern(g.max(Scaled::ZERO)));
                }
                prev_depth = Some(b.depth);
                let line = hbox_nat(vec![LNode::kern(l), b.into_hlist(), LNode::kern(r)]);
                list.push(line.into_hlist());
            }
            // pgf's `\halign` in a `\vbox`: the baseline is the last line's
            return super::vbox_nat(list);
        }
        self.hbox_of(body)
    }
}

/// A rectangle with the top and bottom corners rounded by `rt`, `rb`.
fn rounded_rect(lo: Pt, hi: Pt, rt: f64, rb: f64) -> Vec<Seg> {
    let corner = |a: Pt, p: Pt, b: Pt| Seg::C(lerp(a, p, KAPPA), lerp(b, p, KAPPA), b);
    let (x0, y0, x1, y1) = (lo.0, lo.1, hi.0, hi.1);
    vec![
        Seg::M((x0 + rb, y0)),
        Seg::L((x1 - rb, y0)),
        corner((x1 - rb, y0), (x1, y0), (x1, y0 + rb)),
        Seg::L((x1, y1 - rt)),
        corner((x1, y1 - rt), (x1, y1), (x1 - rt, y1)),
        Seg::L((x0 + rt, y1)),
        corner((x0 + rt, y1), (x0, y1), (x0, y1 - rt)),
        Seg::L((x0, y0 + rb)),
        corner((x0, y0 + rb), (x0, y0), (x0 + rb, y0)),
        Seg::Z,
    ]
}

/// A vbox as a `\vtop`: an hbox whose baseline is the first line's (pgf's text box of
/// a multi-line node).
fn top_aligned(mut v: BoxNode) -> BoxNode {
    let first = first_baseline(&v);
    let total = v.height + v.depth;
    // the vbox's own baseline is its last line's: move it down to put the first line
    // on the hbox's baseline
    v.shift = v.height - first;
    let w = v.width;
    BoxNode {
        width: w,
        height: first,
        depth: total - first,
        list: vec![v.into_vlist()],
        ..BoxNode::default()
    }
}

/// Height of the first line of a vbox above its top (its baseline).
fn first_baseline(v: &BoxNode) -> Scaled {
    let mut y = Scaled::ZERO;
    for n in &v.list {
        match n {
            LNode::HList(b) | LNode::VList(b) => return y + b.height,
            LNode::Kern(k) => y += k.width,
            LNode::Glue(g) => y += g.spec.width,
            _ => {}
        }
    }
    v.height
}

/// The anchor of a label at `deg` around its node: the opposite side.
fn opposite_anchor(deg: f64) -> String {
    let d = deg.rem_euclid(360.0);
    let s = match d {
        x if !(22.5..337.5).contains(&x) => "west",
        x if x < 67.5 => "south west",
        x if x < 112.5 => "south",
        x if x < 157.5 => "south east",
        x if x < 202.5 => "east",
        x if x < 247.5 => "north east",
        x if x < 292.5 => "north",
        _ => "north west",
    };
    s.to_string()
}

/// Half sizes of a shape around a text box with half sizes `wx`, `wy` (inner sep
/// included) and the minimum sizes.
fn shape_half(shape: Shape, wx: f64, wy: f64, minw: f64, minh: f64, aspect: f64) -> (f64, f64) {
    match shape {
        Shape::Circle => {
            let r = wx.hypot(wy).max(minw / 2.0).max(minh / 2.0);
            (r, r)
        }
        Shape::Ellipse => (
            (wx * std::f64::consts::SQRT_2).max(minw / 2.0),
            (wy * std::f64::consts::SQRT_2).max(minh / 2.0),
        ),
        Shape::Diamond => {
            let a = aspect.max(0.01);
            ((wx + wy * a).max(minw / 2.0), (wy + wx / a).max(minh / 2.0))
        }
        Shape::Rect | Shape::Point | Shape::Split => (wx.max(minw / 2.0), wy.max(minh / 2.0)),
    }
}

/// `pos` of a node, if it has one.
fn node_pos(n: &PNode) -> Option<f64> {
    n.opts.iter().rev().find_map(|o| match o {
        Opt::Pos(p) => Some(*p),
        _ => None,
    })
}

/// A point along a segment (`|-` and `-|` corners split the time at 0.5).
fn pos_on(seg: Option<Span>, t: f64) -> Pt {
    let Some((a, e, k)) = seg else {
        return (0.0, 0.0);
    };
    match k {
        Some((k1, k2))
            if len(sub(k1, k2)) < 1e-9 && len(sub(k1, a)) > 1e-9 && is_corner(a, k1, e) =>
        {
            if t <= 0.5 {
                lerp(a, k1, t * 2.0)
            } else {
                lerp(k1, e, t * 2.0 - 1.0)
            }
        }
        Some((k1, k2)) => {
            let u = 1.0 - t;
            add(
                add(mul(a, u * u * u), mul(k1, 3.0 * u * u * t)),
                add(mul(k2, 3.0 * u * t * t), mul(e, t * t * t)),
            )
        }
        None => lerp(a, e, t),
    }
}

fn is_corner(a: Pt, k: Pt, e: Pt) -> bool {
    ((a.0 - k.0).abs() < 1e-9 && (k.1 - e.1).abs() < 1e-9)
        || ((a.1 - k.1).abs() < 1e-9 && (k.0 - e.0).abs() < 1e-9)
}

/// A node standing for the bounding box (`current bounding box`).
fn bb_node(lo: Pt, hi: Pt) -> NodeGeom {
    let c = lerp(lo, hi, 0.5);
    NodeGeom {
        shape: Shape::Rect,
        c,
        hw: (hi.0 - lo.0) / 2.0,
        hh: (hi.1 - lo.1) / 2.0,
        outer: 0.0,
        base: lo.1,
        text_x: lo.0,
        ex: 0.0,
    }
}

/// A colour at opacity `o` over white (folio has no transparency, D-044).
fn mix(c: Color, o: f64) -> Color {
    if o >= 0.999 {
        return c;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let m = |v: u32| -> u32 { (f64::from(v) * o + 65536.0 * (1.0 - o)).round() as u32 };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let s = |v: u32| -> u32 { (f64::from(v) * o).round() as u32 };
    match c {
        Color::Gray(g) => Color::Gray(m(g)),
        Color::Rgb(r, g, b) => Color::Rgb(m(r), m(g), m(b)),
        Color::Cmyk(a, b, cc, k) => Color::Cmyk(s(a), s(b), s(cc), s(k)),
    }
}

/// Shortens the end (or start) of the path for an arrow tip and adds the tip's shape:
/// `(filled, counts in the bounding box, segments)`. Sizes: arrows.meta's defaults
/// (`length` 3pt + 4.5 line widths, `width` 0.75 of it) and pgf's classic tips (an
/// arrow size of 0.28pt + 0.3 line widths).
fn end_tip(
    segs: &mut [Seg],
    tip: Tip,
    lw: f64,
    shorten: f64,
    start: bool,
    out: &mut Vec<(bool, bool, Vec<Seg>)>,
) {
    // the end point and the direction the path arrives from
    let Some((idx, end, from)) = endpoint(segs, start) else {
        return;
    };
    let d = unit(sub(end, from));
    let tip_end = sub(end, mul(d, shorten));
    let size = 0.28 + 0.3 * lw;
    let (dl, dw) = match (tip.kind, tip.meta) {
        (TipKind::None | TipKind::Bar, _) => (0.0, 0.0),
        (TipKind::To | TipKind::Default, true) => (1.6 + 2.2 * lw, 1.6 * (1.6 + 2.2 * lw)),
        (TipKind::To | TipKind::Default, false) => (4.0 * size + lw, 6.0 * size + lw),
        (TipKind::Latex | TipKind::Stealth, true) => (3.0 + 4.5 * lw, 0.75 * (3.0 + 4.5 * lw)),
        (TipKind::Latex, false) => (10.0 * size, 7.5 * size),
        (TipKind::Stealth, false) => (8.0 * size, 8.0 * size),
        (TipKind::Disc | TipKind::Circle, _) => (1.5 + 2.0 * lw, 1.5 + 2.0 * lw),
    };
    let length = tip.length.unwrap_or(dl);
    let w = tip.width.unwrap_or(dw) / 2.0;
    let back = match tip.kind {
        TipKind::None | TipKind::Bar => 0.0,
        TipKind::To | TipKind::Default => 0.5 * lw,
        TipKind::Stealth => length * 0.675,
        TipKind::Latex | TipKind::Disc | TipKind::Circle => length,
    };
    // move the path's end back
    let new_end = sub(tip_end, mul(d, back));
    set_endpoint(segs, idx, start, new_end);
    let n = (-d.1, d.0);
    let at = |x: f64, y: f64| add(tip_end, add(mul(d, x), mul(n, y)));
    let (fill, v) = match tip.kind {
        TipKind::None => return,
        TipKind::To | TipKind::Default => (
            false,
            vec![
                Seg::M(at(-length, w)),
                Seg::C(
                    at(-length * 0.4, w * 0.3),
                    at(-0.1 * length, 0.08 * w),
                    at(0.0, 0.0),
                ),
                Seg::C(
                    at(-0.1 * length, -0.08 * w),
                    at(-length * 0.4, -w * 0.3),
                    at(-length, -w),
                ),
            ],
        ),
        TipKind::Latex => (
            true,
            vec![
                Seg::M(at(0.0, 0.0)),
                Seg::C(
                    at(-length * 0.4, w * 0.2),
                    at(-length * 0.8, w * 0.6),
                    at(-length, w),
                ),
                Seg::L(at(-length, -w)),
                Seg::C(
                    at(-length * 0.8, -w * 0.6),
                    at(-length * 0.4, -w * 0.2),
                    at(0.0, 0.0),
                ),
                Seg::Z,
            ],
        ),
        TipKind::Stealth => (
            true,
            vec![
                Seg::M(at(0.0, 0.0)),
                Seg::L(at(-length, w)),
                Seg::L(at(-length * 0.675, 0.0)),
                Seg::L(at(-length, -w)),
                Seg::Z,
            ],
        ),
        TipKind::Bar => {
            let w = 1.5 + 2.0 * lw;
            (false, vec![Seg::M(at(0.0, w)), Seg::L(at(0.0, -w))])
        }
        TipKind::Disc | TipKind::Circle => {
            let r = length / 2.0;
            let mut v = Vec::new();
            arc_segs(at(-r, 0.0), (r, 0.0), (0.0, r), 0.0, 360.0, &mut v, true);
            v.push(Seg::Z);
            (tip.kind == TipKind::Disc, v)
        }
    };
    out.push((fill, tip.meta, v));
}

/// The index, point and incoming direction point of the path's last (or first) end.
fn endpoint(segs: &[Seg], start: bool) -> Option<(usize, Pt, Pt)> {
    if start {
        let Seg::M(p) = *segs.first()? else {
            return None;
        };
        match segs.get(1)? {
            Seg::L(q) => Some((0, p, *q)),
            Seg::C(a, _, c) => Some((0, p, if len(sub(*a, p)) > 1e-6 { *a } else { *c })),
            _ => None,
        }
    } else {
        let i = segs.len() - 1;
        let prev = |k: usize| -> Option<Pt> {
            match segs.get(k)? {
                Seg::M(p) | Seg::L(p) => Some(*p),
                Seg::C(_, _, c) => Some(*c),
                Seg::Z => None,
            }
        };
        match segs[i] {
            Seg::L(p) => Some((i, p, prev(i.checked_sub(1)?)?)),
            Seg::C(_, b, c) => {
                let from = if len(sub(b, c)) > 1e-6 {
                    b
                } else {
                    prev(i.checked_sub(1)?)?
                };
                Some((i, c, from))
            }
            _ => None,
        }
    }
}

fn set_endpoint(segs: &mut [Seg], i: usize, start: bool, p: Pt) {
    match (&mut segs[i], start) {
        (Seg::M(q), true) | (Seg::L(q), false) => *q = p,
        (Seg::C(_, _, c), false) => *c = p,
        _ => {}
    }
}

/// `rounded corners`: each corner between two straight segments becomes an arc.
fn round_corners(segs: &[Seg], r: f64) -> Vec<Seg> {
    let mut out = Vec::with_capacity(segs.len() * 2);
    let mut k = 0;
    while k < segs.len() {
        // a subpath of moves and lines
        let Seg::M(p0) = segs[k] else {
            out.push(segs[k]);
            k += 1;
            continue;
        };
        let mut pts = vec![p0];
        let mut j = k + 1;
        while let Some(Seg::L(p)) = segs.get(j) {
            pts.push(*p);
            j += 1;
        }
        let closed = matches!(segs.get(j), Some(Seg::Z));
        if closed && pts.len() > 2 && len(sub(pts[0], *pts.last().unwrap_or(&pts[0]))) > 1e-6 {
            // the closing edge is a straight segment too
        } else if closed {
            pts.pop();
        }
        let n = pts.len();
        if n < 3 {
            out.extend_from_slice(&segs[k..j]);
            k = j;
            continue;
        }
        let corner = |i: usize| -> (Pt, Pt, Pt) {
            let p = pts[i];
            let a = pts[(i + n - 1) % n];
            let b = pts[(i + 1) % n];
            let ra = r.min(len(sub(a, p)) / 2.0);
            let rb = r.min(len(sub(b, p)) / 2.0);
            (
                add(p, mul(unit(sub(a, p)), ra)),
                p,
                add(p, mul(unit(sub(b, p)), rb)),
            )
        };
        if closed {
            let (_, _, first_out) = corner(0);
            out.push(Seg::M(first_out));
            for i in 1..=n {
                let (a, p, b) = corner(i % n);
                out.push(Seg::L(a));
                out.push(Seg::C(lerp(a, p, KAPPA), lerp(b, p, KAPPA), b));
            }
            out.push(Seg::Z);
            k = j + 1;
        } else {
            out.push(Seg::M(pts[0]));
            for i in 1..n - 1 {
                let (a, p, b) = corner(i);
                out.push(Seg::L(a));
                out.push(Seg::C(lerp(a, p, KAPPA), lerp(b, p, KAPPA), b));
            }
            out.push(Seg::L(pts[n - 1]));
            k = j;
        }
    }
    out
}

/// Registers and units for pgfmath in the typesetter.
struct Env<'e, 'a> {
    e: &'e Engine<'a>,
    em: f64,
    ex: f64,
}

impl MathEnv for Env<'_, '_> {
    fn register(&self, name: &str) -> Option<f64> {
        self.e.register(name).map(|g| g.width.to_pt_f64())
    }
    fn em(&self) -> f64 {
        self.em
    }
    fn ex(&self) -> f64 {
        self.ex
    }
}

/// Values for tests.
/// The markers of a vbox at `(left, top)` (sp, from the page's top-left corner) with
/// the point where each sits (`vlist_out`'s positions).
fn overlay_marks_v(
    b: &BoxNode,
    left: i64,
    top: i64,
    out: &mut Vec<(folio_layout::MarkerId, i64, i64)>,
) {
    let mut v = top;
    for n in &b.list {
        match n {
            LNode::HList(c) => {
                v += i64::from(c.height.0);
                overlay_marks_h(c, left + i64::from(c.shift.0), v, out);
                v += i64::from(c.depth.0);
            }
            LNode::VList(c) => {
                overlay_marks_v(c, left + i64::from(c.shift.0), v, out);
                v += i64::from((c.height + c.depth).0);
            }
            LNode::Rule(r) => {
                v += i64::from((r.height.unwrap_or_default() + r.depth.unwrap_or_default()).0);
            }
            LNode::Image(i) => v += i64::from((i.height + i.depth).0),
            LNode::Glue(g) => v += i64::from(b.glue_set.set_width(&g.spec).0),
            LNode::Kern(k) => v += i64::from(k.width.0),
            LNode::Whatsit(w) => {
                if let Whatsit::Marker(id) = &**w {
                    out.push((*id, left, v));
                }
            }
            LNode::Glyph(_)
            | LNode::Ligature(_)
            | LNode::Disc(_)
            | LNode::Math(_)
            | LNode::Penalty(_)
            | LNode::Mark(_)
            | LNode::Insert(_) => {}
        }
    }
}

/// [`overlay_marks_v`] for an hbox whose reference point is `(left, base)`.
fn overlay_marks_h(
    b: &BoxNode,
    left: i64,
    base: i64,
    out: &mut Vec<(folio_layout::MarkerId, i64, i64)>,
) {
    let mut h = left;
    for n in &b.list {
        match n {
            LNode::Glyph(g) => h += i64::from(g.width.0),
            LNode::Ligature(l) => h += i64::from(l.glyph.width.0),
            LNode::HList(c) => {
                overlay_marks_h(c, h, base + i64::from(c.shift.0), out);
                h += i64::from(c.width.0);
            }
            LNode::VList(c) => {
                let top = base + i64::from(c.shift.0) - i64::from(c.height.0);
                overlay_marks_v(c, h, top, out);
                h += i64::from(c.width.0);
            }
            LNode::Rule(r) => h += i64::from(r.width.unwrap_or_default().0),
            LNode::Image(i) => h += i64::from(i.width.0),
            LNode::Glue(g) => h += i64::from(b.glue_set.set_width(&g.spec).0),
            LNode::Kern(k) => h += i64::from(k.width.0),
            LNode::Math(m) => h += i64::from(m.width.0),
            LNode::Disc(d) => {
                let tmp = BoxNode {
                    list: d.replace.clone(),
                    glue_set: b.glue_set,
                    ..BoxNode::default()
                };
                overlay_marks_h(&tmp, h, base, out);
            }
            LNode::Whatsit(w) => {
                if let Whatsit::Marker(id) = &**w {
                    out.push((*id, h, base));
                }
            }
            LNode::Penalty(_) | LNode::Mark(_) | LNode::Insert(_) => {}
        }
    }
}

/// Replaces each marker of `boxes` in `list` (recursively) by its picture box.
fn replace_marks(list: &mut [LNode], boxes: &mut Vec<(folio_layout::MarkerId, BoxNode)>) {
    if boxes.is_empty() {
        return;
    }
    for n in list.iter_mut() {
        match n {
            LNode::HList(c) | LNode::VList(c) => replace_marks(&mut Arc::make_mut(c).list, boxes),
            LNode::Whatsit(w) => {
                let Whatsit::Marker(id) = &**w else { continue };
                if let Some(i) = boxes.iter().position(|(m, _)| m == id) {
                    let (_, b) = boxes.swap_remove(i);
                    *n = b.into_hlist();
                }
            }
            LNode::Glyph(_)
            | LNode::Ligature(_)
            | LNode::Rule(_)
            | LNode::Glue(_)
            | LNode::Kern(_)
            | LNode::Penalty(_)
            | LNode::Disc(_)
            | LNode::Math(_)
            | LNode::Mark(_)
            | LNode::Insert(_)
            | LNode::Image(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §5.11: node borders and anchors
    #[test]
    fn s5_11_node_border_and_anchors() {
        let n = NodeGeom {
            shape: Shape::Rect,
            c: (10.0, 0.0),
            hw: 5.0,
            hh: 2.0,
            outer: 0.0,
            base: -1.0,
            text_x: 6.0,
            ex: 4.0,
        };
        assert_eq!(n.border((30.0, 0.0)), (15.0, 0.0));
        assert_eq!(n.anchor("north east"), (15.0, 2.0));
        assert_eq!(n.anchor("base"), (10.0, -1.0));
        let c = NodeGeom {
            shape: Shape::Circle,
            hw: 2.0,
            hh: 2.0,
            ..n
        };
        let p = c.border((10.0, 10.0));
        assert!((p.1 - 2.0).abs() < 1e-9 && (p.0 - 10.0).abs() < 1e-9);
    }

    // SPEC §5.11: rounded corners turn a corner into a curve
    #[test]
    fn s5_11_rounded_corners() {
        let v = round_corners(
            &[
                Seg::M((0.0, 0.0)),
                Seg::L((10.0, 0.0)),
                Seg::L((10.0, 10.0)),
            ],
            2.0,
        );
        assert!(
            matches!(v[2], Seg::C(_, _, (x, y)) if (x - 10.0).abs() < 1e-9 && (y - 2.0).abs() < 1e-9)
        );
    }

    // SPEC §5.11: an affine map and its inverse
    #[test]
    fn s5_11_transforms() {
        let t = Tf::ID.pre(Tf {
            e: 3.0,
            f: 1.0,
            ..Tf::ID
        });
        let r = t.pre(Tf {
            a: 2.0,
            d: 2.0,
            ..Tf::ID
        });
        assert_eq!(r.apply((1.0, 1.0)), (5.0, 3.0));
        let back = r.inverse().apply((5.0, 3.0));
        assert!((back.0 - 1.0).abs() < 1e-9 && (back.1 - 1.0).abs() < 1e-9);
    }
}
