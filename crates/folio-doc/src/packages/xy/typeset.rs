//! xy-pic matrices in the typesetter (SPEC §5.8): the layout of an `\xymatrix`
//! (`Node::XyMatrix`), lowered to an hbox of `Whatsit::Stroke` paths and placed formula
//! boxes (ADR-0006, ADR-0015). Entry points: `Engine::xy_matrix` (the node's arm in
//! `typeset/blocks.rs`) and `Engine::xy_on_axis` (a matrix in a formula, from
//! `math.rs::math_texts`). The builder side is `packages/xy/mod.rs`.
//!
//! The sizes are xy-pic's (`xymatrix.tex`, checked against pdflatex): an entry is its
//! formula in `\textstyle` with the object margin (3pt) around it, its reference point
//! on the formula's math axis; column `j` is `W_j/2 + C + W_{j+1}/2` right of column
//! `j-1` (`W` the widest entry of the column, `C` = `@C`, 2pc) and row `i` likewise
//! `H_{i-1}/2 + R + H_i/2` below (`H` the row's tallest height plus deepest depth).
//! An arrow joins the entries' centres, cut at their edges; labels are `\scriptstyle`
//! formulas with the same margin, touching the arrow at their position. The box spans
//! the entries and labels (not the arrows or curves), with its baseline at the first
//! entry's reference point (in a formula: the math axis). Geometry is in points, y up.

use super::{hbox_nat, Engine, HItem};
use crate::packages::xy::{Arrow, CellShape, Matrix, Pos, Side};
use folio_layout::{
    BoxNode, Color, LineCap, LineJoin, Node as LNode, PathSeg, Scaled, StrokePath, Whatsit,
};

type Pt = (f64, f64);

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
        (a.0 / l, a.1 / l)
    }
}
/// The left normal (`^` side) of a direction.
fn left(u: Pt) -> Pt {
    (-u.1, u.0)
}
fn pt(s: Scaled) -> f64 {
    f64::from(s.0) / 65536.0
}
fn sp(v: f64) -> Scaled {
    #[allow(clippy::cast_possible_truncation)]
    Scaled((v * 65536.0).round() as i32)
}

/// The object margin (`\objectmargin`, `\jot`) and label margin, in points.
const MARGIN: f64 = 3.0;
/// The default row and column separation (2pc).
const SEP: f64 = 24.0;
/// The line width of arrows (xy-pic's rule thickness).
const LINE: f64 = 0.4;
/// Half the distance of the two lines of `=`.
const DOUBLE: f64 = 1.0;

/// An entry's edge: extents from its reference point.
#[derive(Clone, Copy, Debug, Default)]
struct Rect {
    c: Pt,
    l: f64,
    r: f64,
    u: f64,
    d: f64,
}

impl Rect {
    fn lo(&self) -> Pt {
        (self.c.0 - self.l, self.c.1 - self.d)
    }
    fn hi(&self) -> Pt {
        (self.c.0 + self.r, self.c.1 + self.u)
    }
    /// The parameter interval of `a + t(b-a)` inside the rectangle.
    fn clip(&self, a: Pt, b: Pt) -> Option<(f64, f64)> {
        let (lo, hi) = (self.lo(), self.hi());
        let d = sub(b, a);
        let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
        for (p, dp, l, h) in [(a.0, d.0, lo.0, hi.0), (a.1, d.1, lo.1, hi.1)] {
            if dp.abs() < 1e-12 {
                if p < l - 1e-9 || p > h + 1e-9 {
                    return None;
                }
            } else {
                let (mut s0, mut s1) = ((l - p) / dp, (h - p) / dp);
                if s0 > s1 {
                    std::mem::swap(&mut s0, &mut s1);
                }
                t0 = t0.max(s0);
                t1 = t1.min(s1);
            }
        }
        (t0 <= t1).then_some((t0, t1))
    }
}

/// What is drawn: stroked paths and placed boxes.
enum Paint {
    Stroke {
        segs: Vec<PathSeg>,
        dash: Vec<f64>,
        cap: LineCap,
    },
    Text(BoxNode, Pt),
}

/// A label box as a rectangle about its centre, and the box.
struct LabelBox {
    b: BoxNode,
    /// Half its width with the margin.
    hw: f64,
    /// Its extents above and below the reference point (the formula's axis).
    u: f64,
    d: f64,
}

/// The picture being built.
struct Pic {
    paints: Vec<Paint>,
    lo: Pt,
    hi: Pt,
}

impl Pic {
    fn grow(&mut self, lo: Pt, hi: Pt) {
        self.lo = (self.lo.0.min(lo.0), self.lo.1.min(lo.1));
        self.hi = (self.hi.0.max(hi.0), self.hi.1.max(hi.1));
    }
    fn line(&mut self, pts: &[Pt], dash: &[f64]) {
        let mut segs = Vec::new();
        for (i, p) in pts.iter().enumerate() {
            let (x, y) = (sp(p.0), sp(p.1));
            segs.push(if i == 0 {
                PathSeg::MoveTo(x, y)
            } else {
                PathSeg::LineTo(x, y)
            });
        }
        self.stroke(segs, dash);
    }
    fn stroke(&mut self, segs: Vec<PathSeg>, dash: &[f64]) {
        let cap = if dash.first() == Some(&0.0) || dash.is_empty() {
            LineCap::Round
        } else {
            LineCap::Butt
        };
        self.paints.push(Paint::Stroke {
            segs,
            dash: dash.to_vec(),
            cap,
        });
    }
    /// A quadratic Bézier `a`, control `c`, `b`, as a cubic.
    fn quad(&mut self, a: Pt, c: Pt, b: Pt, dash: &[f64]) {
        let c1 = add(a, mul(sub(c, a), 2.0 / 3.0));
        let c2 = add(b, mul(sub(c, b), 2.0 / 3.0));
        let p = |q: Pt| (sp(q.0), sp(q.1));
        let segs = vec![
            PathSeg::MoveTo(sp(a.0), sp(a.1)),
            PathSeg::CurveTo([p(c1), p(c2), p(b)]),
        ];
        self.stroke(segs, dash);
    }
}

/// A point of the quadratic Bézier `a`, `c`, `b` at `t`.
fn quad_at(a: Pt, c: Pt, b: Pt, t: f64) -> Pt {
    let s = 1.0 - t;
    add(add(mul(a, s * s), mul(c, 2.0 * s * t)), mul(b, t * t))
}

/// The tangent of the quadratic Bézier at `t`.
fn quad_dir(a: Pt, c: Pt, b: Pt, t: f64) -> Pt {
    unit(add(mul(sub(c, a), 1.0 - t), mul(sub(b, c), t)))
}

/// The setup `@C=3pc@R+1pc@!..`: (row sep, column sep, margin, equal rows, columns).
struct Setup {
    row: f64,
    col: f64,
    margin: f64,
    fix_rows: bool,
    fix_cols: bool,
}

impl Engine<'_> {
    /// An `\xymatrix` in text: its box.
    pub(crate) fn xy_matrix(&mut self, m: &Matrix) {
        let b = self.xy_box(m);
        self.push_node(b.into_hlist());
        self.push_item(HItem::Sf(1000));
    }

    /// A matrix box raised so that its reference point is on the math axis (xy-pic in
    /// math mode).
    pub(crate) fn xy_on_axis(&mut self, b: BoxNode) -> BoxNode {
        let axis = self
            .math_box(&[], folio_math::Style::Text)
            .map_or(Scaled::ZERO, |(_, a)| a);
        let mut b = b;
        b.shift = -axis;
        hbox_nat(vec![b.into_hlist()])
    }

    fn xy_setup(&mut self, spec: &str) -> Setup {
        let mut s = Setup {
            row: SEP,
            col: SEP,
            margin: MARGIN,
            fix_rows: false,
            fix_cols: false,
        };
        for part in spec.split('@').map(str::trim).filter(|p| !p.is_empty()) {
            if let Some(f) = part.strip_prefix('!') {
                match f.trim() {
                    "R" => s.fix_rows = true,
                    "C" => s.fix_cols = true,
                    _ => {
                        s.fix_rows = true;
                        s.fix_cols = true;
                    }
                }
                continue;
            }
            let (which, rest) = match part.chars().next() {
                Some(c @ ('R' | 'C' | 'M')) => (Some(c), &part[1..]),
                _ => (None, part),
            };
            let rest = rest.trim();
            let (op, dim) = match rest.chars().next() {
                Some(c @ ('=' | '+' | '-')) => (c, rest[1..].trim_start_matches('=').trim()),
                _ => continue,
            };
            if dim.is_empty() {
                continue;
            }
            let v = pt(self.dimen_of(dim));
            let apply = |x: &mut f64| match op {
                '=' => *x = v,
                '+' => *x += v,
                _ => *x -= v,
            };
            match which {
                Some('R') => apply(&mut s.row),
                Some('C') => apply(&mut s.col),
                Some(_) => apply(&mut s.margin),
                None => {
                    apply(&mut s.row);
                    apply(&mut s.col);
                }
            }
        }
        s
    }

    /// A formula's box in `style`, and the axis.
    fn xy_formula(
        &mut self,
        body: &[folio_syntax::NodeId],
        style: folio_math::Style,
    ) -> (BoxNode, f64) {
        let blank = body.iter().all(|&n| {
            matches!(
                self.ast.kind(n),
                folio_syntax::NodeKind::Space | folio_syntax::NodeKind::Comment(_)
            )
        });
        let (b, a) = if blank {
            let a = self.math_box(&[], style).map_or(Scaled::ZERO, |(_, a)| a);
            (BoxNode::default(), a)
        } else {
            self.math_box(body, style)
                .unwrap_or_else(|| (BoxNode::default(), Scaled::ZERO))
        };
        (b, pt(a))
    }

    /// The matrix's box (its reference point at the first entry's).
    #[allow(clippy::too_many_lines)] // the layout steps in order
    pub(crate) fn xy_box(&mut self, m: &Matrix) -> BoxNode {
        let set = self.xy_setup(&m.spec);
        let nrows = m.rows.len();
        let ncols = m.rows.iter().map(Vec::len).max().unwrap_or(0);
        if nrows == 0 || ncols == 0 {
            return BoxNode::default();
        }
        // the entries' boxes and edges about their reference points
        let mut boxes: Vec<Vec<(BoxNode, Rect)>> = Vec::with_capacity(nrows);
        for row in &m.rows {
            let mut v = Vec::with_capacity(row.len());
            for cell in row {
                let (b, a) = self.xy_formula(&cell.body, folio_math::Style::Text);
                let mg = if cell.bare { 0.0 } else { set.margin };
                let (w, h, d) = (pt(b.width), pt(b.height), pt(b.depth));
                let (wf, mut u, mut dd) = if cell.bare {
                    (w, h, d)
                } else {
                    (w + 2.0 * mg, h - a + mg, d + a + mg)
                };
                let (mut l, mut r) = (wf / 2.0, wf / 2.0);
                if cell.shape != CellShape::Center {
                    let half = (u + dd) / 2.0;
                    u = half;
                    dd = half;
                    if wf / 2.0 > half {
                        let (big, small) = (wf - half, half);
                        (l, r) = if cell.shape == CellShape::Left {
                            (big, small)
                        } else {
                            (small, big)
                        };
                    }
                }
                v.push((
                    b,
                    Rect {
                        c: (0.0, 0.0),
                        l,
                        r,
                        u,
                        d: dd,
                    },
                ));
            }
            boxes.push(v);
        }
        // column widths and row heights (the halign's), then the positions
        let mut wcol = vec![0.0f64; ncols];
        let mut hrow = vec![0.0f64; nrows];
        for (i, row) in boxes.iter().enumerate() {
            let (mut u, mut d) = (0.0f64, 0.0f64);
            for (j, (_, r)) in row.iter().enumerate() {
                wcol[j] = wcol[j].max(r.l + r.r);
                u = u.max(r.u);
                d = d.max(r.d);
            }
            hrow[i] = u + d;
        }
        let wmax = wcol.iter().copied().fold(0.0, f64::max);
        let hmax = hrow.iter().copied().fold(0.0, f64::max);
        if set.fix_rows && set.fix_cols {
            let x = wmax.max(hmax);
            wcol.iter_mut().for_each(|w| *w = x);
            hrow.iter_mut().for_each(|h| *h = x);
        } else if set.fix_rows {
            hrow.iter_mut().for_each(|h| *h = hmax);
        } else if set.fix_cols {
            wcol.iter_mut().for_each(|w| *w = wmax);
        }
        let mut xs = vec![0.0f64; ncols];
        for j in 1..ncols {
            xs[j] = xs[j - 1] + wcol[j - 1] / 2.0 + set.col + wcol[j] / 2.0;
        }
        let mut ys = vec![0.0f64; nrows];
        for i in 1..nrows {
            ys[i] = ys[i - 1] - (hrow[i - 1] / 2.0 + set.row + hrow[i] / 2.0);
        }
        let mut pic = Pic {
            paints: Vec::new(),
            lo: (f64::INFINITY, f64::INFINITY),
            hi: (f64::NEG_INFINITY, f64::NEG_INFINITY),
        };
        for (i, row) in boxes.iter_mut().enumerate() {
            for (j, (b, r)) in row.iter_mut().enumerate() {
                r.c = (xs[j], ys[i]);
                pic.grow(r.lo(), r.hi());
                if b.width != Scaled::ZERO || b.height != Scaled::ZERO {
                    // the formula: its left edge after the margin, its axis on the point
                    let cell = &m.rows[i][j];
                    let mg = if cell.bare { 0.0 } else { set.margin };
                    let x = r.c.0 - r.l + mg;
                    let y = if cell.shape == CellShape::Center {
                        if cell.bare {
                            r.c.1
                        } else {
                            r.c.1 + r.u - mg - pt(b.height)
                        }
                    } else {
                        r.c.1 - r.d + mg + pt(b.depth)
                    };
                    pic.paints.push(Paint::Text(b.clone(), (x, y)));
                }
            }
        }
        // the arrows
        let rects: Vec<Vec<Rect>> = boxes
            .iter()
            .map(|row| row.iter().map(|(_, r)| *r).collect())
            .collect();
        for (i, row) in m.rows.iter().enumerate() {
            for (j, cell) in row.iter().enumerate() {
                for a in &cell.arrows {
                    #[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
                    let (ti, tj) = (i as i32 + a.to.0, j as i32 + a.to.1);
                    let Ok(ti) = usize::try_from(ti) else {
                        continue;
                    };
                    let Ok(tj) = usize::try_from(tj) else {
                        continue;
                    };
                    let Some(t) = rects.get(ti).and_then(|r| r.get(tj)) else {
                        continue;
                    };
                    let s = rects[i][j];
                    if a.twocell.is_some() {
                        self.xy_twocell(a, s, *t, m.curves, &mut pic);
                    } else {
                        self.xy_arrow(a, s, *t, &mut pic);
                    }
                }
            }
        }
        // the box: its origin at the left edge, its baseline at entry (1,1)'s point
        let (lo, hi) = (pic.lo, pic.hi);
        let p = |q: Pt| (sp(q.0 - lo.0), sp(q.1));
        let mut list = Vec::new();
        let black = Color::Gray(0);
        for paint in pic.paints {
            match paint {
                Paint::Stroke { segs, dash, cap } => {
                    let segs = segs
                        .into_iter()
                        .map(|s| match s {
                            PathSeg::MoveTo(x, y) => PathSeg::MoveTo(x - sp(lo.0), y),
                            PathSeg::LineTo(x, y) => PathSeg::LineTo(x - sp(lo.0), y),
                            PathSeg::CurveTo(c) => {
                                PathSeg::CurveTo(c.map(|(x, y)| (x - sp(lo.0), y)))
                            }
                            PathSeg::Close => PathSeg::Close,
                        })
                        .collect();
                    list.push(LNode::Whatsit(Box::new(Whatsit::Stroke(Box::new(
                        StrokePath {
                            color: black,
                            width: sp(LINE),
                            cap,
                            join: LineJoin::Round,
                            dash: dash.iter().map(|d| sp(*d)).collect(),
                            dash_phase: Scaled::ZERO,
                            segments: segs,
                        },
                    )))));
                }
                Paint::Text(mut b, at) => {
                    let (x, y) = p(at);
                    let w = b.width;
                    b.shift = -y;
                    list.push(LNode::kern(x));
                    list.push(b.into_hlist());
                    list.push(LNode::kern(-x - w));
                }
            }
        }
        let b = BoxNode {
            width: sp(hi.0 - lo.0),
            height: sp(hi.1.max(0.0)),
            depth: sp((-lo.1).max(0.0)),
            list,
            ..BoxNode::default()
        };
        if std::env::var_os("FOLIO_DBG_XY").is_some() {
            eprintln!(
                "xy: {}x{} wd={:.5}pt ht={:.5}pt dp={:.5}pt",
                nrows,
                ncols,
                pt(b.width),
                pt(b.height),
                pt(b.depth)
            );
        }
        b
    }

    /// A label's box in `\scriptstyle` with its margin.
    fn xy_label(&mut self, body: &[folio_syntax::NodeId], side: Side) -> LabelBox {
        let (b, a) = self.xy_formula(body, folio_math::Style::Script);
        // a `|` label is an object of its own size; `^`/`_` labels have the margin
        let m = if side == Side::Break { 0.0 } else { MARGIN };
        LabelBox {
            hw: pt(b.width) / 2.0 + m,
            u: pt(b.height) - a + m,
            d: pt(b.depth) + a + m,
            b,
        }
    }

    /// Places a label at `p` on the `side` of direction `u` (xy-pic's `^`/`_`: the
    /// label's edge facing the arrow at `p`, by the direction's sup-norm components);
    /// returns its rectangle.
    fn xy_place(lb: LabelBox, p: Pt, u: Pt, side: Side, pic: &mut Pic) -> (Pt, Pt) {
        let n = match side {
            Side::Above => left(u),
            Side::Below => mul(left(u), -1.0),
            Side::Break => (0.0, 0.0),
        };
        let big = n.0.abs().max(n.1.abs());
        let off = if big < 1e-9 {
            (0.0, 0.0)
        } else {
            let (nx, ny) = (n.0 / big, n.1 / big);
            (nx * lb.hw, ny * if ny > 0.0 { lb.d } else { lb.u })
        };
        let c = add(p, off);
        let (lo, hi) = ((c.0 - lb.hw, c.1 - lb.d), (c.0 + lb.hw, c.1 + lb.u));
        pic.grow(lo, hi);
        // the formula: its axis on the reference point
        let axis = lb.d - pt(lb.b.depth) - if side == Side::Break { 0.0 } else { MARGIN };
        let at = (c.0 - pt(lb.b.width) / 2.0, c.1 - axis);
        if lb.b.width != Scaled::ZERO {
            pic.paints.push(Paint::Text(lb.b, at));
        }
        (lo, hi)
    }

    /// One `\ar`.
    #[allow(clippy::too_many_lines)] // straight and curved arrows, their labels and tips
    fn xy_arrow(&mut self, a: &Arrow, s: Rect, t: Rect, pic: &mut Pic) {
        let (mut c1, mut c2) = (s.c, t.c);
        let u0 = unit(sub(c2, c1));
        if len(sub(c2, c1)) < 1e-6 {
            return;
        }
        if let Some(sh) = &a.shift {
            let d = pt(self.dimen_of(sh));
            let n = mul(left(u0), d);
            c1 = add(c1, n);
            c2 = add(c2, n);
        }
        let dash = match a.stem.as_str() {
            "--" | "==" => vec![5.0, 2.5],
            "." | ":" | ".." => vec![0.0, 2.5],
            _ => Vec::new(),
        };
        let double = a.stem.starts_with('=') || a.stem.starts_with(':');
        if let Some((up, d)) = &a.curve {
            let dd = if d.is_empty() {
                6.0
            } else {
                pt(self.dimen_of(d))
            };
            let n = mul(left(u0), if *up { dd } else { -dd });
            let mid = mul(add(c1, c2), 0.5);
            let ctl = add(mid, mul(n, 2.0));
            // cut at the edges along the tangents
            let start = s
                .clip(c1, ctl)
                .map_or(c1, |(_, t1)| add(c1, mul(sub(ctl, c1), t1.clamp(0.0, 1.0))));
            let end = t.clip(ctl, c2).map_or(c2, |(t0, _)| {
                add(ctl, mul(sub(c2, ctl), t0.clamp(0.0, 1.0)))
            });
            // the clipped curve keeps the control point (its ends move along the tangents)
            if !a.stem.is_empty() {
                if double {
                    let sh = |p: Pt, k: f64| add(p, mul(left(u0), k));
                    pic.quad(sh(start, DOUBLE), sh(ctl, DOUBLE), sh(end, DOUBLE), &dash);
                    pic.quad(
                        sh(start, -DOUBLE),
                        sh(ctl, -DOUBLE),
                        sh(end, -DOUBLE),
                        &dash,
                    );
                } else {
                    pic.quad(start, ctl, end, &dash);
                }
            }
            let ud = unit(sub(end, ctl));
            let us = unit(sub(ctl, start));
            draw_tip(&a.head, end, ud, double, pic);
            draw_tip_tail(&a.tail, start, us, double, pic);
            for l in &a.labels {
                let (p, u) = match l.pos {
                    Pos::Frac(f) => (quad_at(c1, ctl, c2, f), quad_dir(c1, ctl, c2, f)),
                    Pos::Mid => (
                        quad_at(start, ctl, end, 0.5),
                        quad_dir(start, ctl, end, 0.5),
                    ),
                    #[allow(clippy::cast_precision_loss)]
                    Pos::Start(k) => (add(start, mul(us, 3.0 * f64::from(k - 1))), us),
                    #[allow(clippy::cast_precision_loss)]
                    Pos::End(k) => (sub(end, mul(ud, 3.0 * f64::from(k - 1))), ud),
                };
                let lb = self.xy_label(&l.body, l.side);
                Self::xy_place(lb, p, u, l.side, pic);
            }
            return;
        }
        let (start, end) = {
            let t1 = s.clip(c1, c2).map_or(0.0, |(_, t1)| t1.clamp(0.0, 1.0));
            let t0 = t.clip(c1, c2).map_or(1.0, |(t0, _)| t0.clamp(0.0, 1.0));
            let d = sub(c2, c1);
            (add(c1, mul(d, t1)), add(c1, mul(d, t0.max(t1))))
        };
        let u = u0;
        // labels first: a `|` label breaks the line
        let mut gaps: Vec<(f64, f64)> = Vec::new();
        let seg_len = len(sub(end, start));
        for l in &a.labels {
            let p = match l.pos {
                Pos::Frac(f) => add(c1, mul(sub(c2, c1), f)),
                Pos::Mid => mul(add(start, end), 0.5),
                #[allow(clippy::cast_precision_loss)]
                Pos::Start(k) => add(start, mul(u, 3.0 * f64::from(k - 1))),
                #[allow(clippy::cast_precision_loss)]
                Pos::End(k) => sub(end, mul(u, 3.0 * f64::from(k - 1))),
            };
            let lb = self.xy_label(&l.body, l.side);
            let (lo, hi) = Self::xy_place(lb, p, u, l.side, pic);
            if l.side == Side::Break && seg_len > 0.0 {
                // the line stops a little before the label
                let g = 1.5;
                let r = Rect {
                    c: ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0),
                    l: (hi.0 - lo.0) / 2.0 + g,
                    r: (hi.0 - lo.0) / 2.0 + g,
                    u: (hi.1 - lo.1) / 2.0 + g,
                    d: (hi.1 - lo.1) / 2.0 + g,
                };
                if let Some((t0, t1)) = r.clip(start, end) {
                    gaps.push((t0.max(0.0), t1.min(1.0)));
                }
            }
        }
        if !a.stem.is_empty() && seg_len > 0.0 {
            // the visible pieces of the line
            gaps.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut pieces = Vec::new();
            let mut from = 0.0;
            for (g0, g1) in gaps {
                if g0 > from {
                    pieces.push((from, g0));
                }
                from = from.max(g1);
            }
            if from < 1.0 {
                pieces.push((from, 1.0));
            }
            let at = |t: f64| add(start, mul(sub(end, start), t));
            for (p0, p1) in pieces {
                let (a0, a1) = (at(p0), at(p1));
                if double {
                    let n = mul(left(u), DOUBLE);
                    pic.line(&[add(a0, n), add(a1, n)], &dash);
                    pic.line(&[sub(a0, n), sub(a1, n)], &dash);
                } else {
                    pic.line(&[a0, a1], &dash);
                }
            }
        }
        draw_tip(&a.head, end, u, double, pic);
        draw_tip_tail(&a.tail, start, u, double, pic);
    }

    /// A 2-cell: two curves from `s` to `t` with their labels and the 2-cell arrow.
    fn xy_twocell(&mut self, a: &Arrow, s: Rect, t: Rect, curves: bool, pic: &mut Pic) {
        let Some(tc) = &a.twocell else {
            return;
        };
        let (c1, c2) = (s.c, t.c);
        if len(sub(c2, c1)) < 1e-6 {
            return;
        }
        let u = unit(sub(c2, c1));
        let n = left(u);
        let k = tc.curvature.unwrap_or(3.5) * 5.0;
        let mid = mul(add(c1, c2), 0.5);
        for (sign, side) in [(1.0, Side::Above), (-1.0, Side::Below)] {
            // the control point counts in the box
            let ctl = add(mid, mul(n, k * sign));
            pic.grow(ctl, ctl);
            let start = s
                .clip(c1, ctl)
                .map_or(c1, |(_, t1)| add(c1, mul(sub(ctl, c1), t1.clamp(0.0, 1.0))));
            let end = t.clip(ctl, c2).map_or(c2, |(t0, _)| {
                add(ctl, mul(sub(c2, ctl), t0.clamp(0.0, 1.0)))
            });
            if curves {
                pic.quad(start, ctl, end, &[]);
                draw_tip(">", end, unit(sub(end, ctl)), false, pic);
            }
            for l in a.labels.iter().filter(|l| l.side == side) {
                let p = quad_at(c1, ctl, c2, 0.5);
                let lb = self.xy_label(&l.body, l.side);
                Self::xy_place(lb, p, u, side, pic);
            }
        }
        // the 2-cell arrow across the middle, its label on its left
        let (dir, lab) = match &tc.label {
            Some((Side::Above, l)) => (n, Some(l)),
            Some((_, l)) => (mul(n, -1.0), Some(l)),
            None => (mul(n, -1.0), None),
        };
        let h = 4.5;
        let (p0, p1) = (sub(mid, mul(dir, h)), add(mid, mul(dir, h)));
        let e = mul(left(dir), DOUBLE);
        pic.line(&[add(p0, e), add(sub(p1, mul(dir, 1.0)), e)], &[]);
        pic.line(&[sub(p0, e), sub(sub(p1, mul(dir, 1.0)), e)], &[]);
        draw_tip(">", p1, dir, true, pic);
        if let Some(l) = lab {
            let lb = self.xy_label(l, Side::Above);
            Self::xy_place(lb, mid, dir, Side::Above, pic);
        }
    }
}

/// A computer-modern arrow head at `e` pointing along `u` (`>`, `>>`, `<`, `|`).
fn draw_tip(head: &str, e: Pt, u: Pt, double: bool, pic: &mut Pic) {
    let mut at = e;
    for c in head.chars() {
        match c {
            '>' => {
                barb(at, u, double, pic);
                at = sub(at, mul(u, 3.0));
            }
            '<' => {
                let b = sub(at, mul(u, if double { 3.0 } else { 2.4 }));
                barb(b, mul(u, -1.0), double, pic);
                at = sub(at, mul(u, 3.0));
            }
            '|' => {
                let n = mul(left(u), 2.5);
                pic.line(&[add(at, n), sub(at, n)], &[]);
            }
            _ => {}
        }
    }
}

/// A tail at `s` of an arrow starting along `u` (`<`, `>`, `|`, hooks).
fn draw_tip_tail(tail: &str, s: Pt, u: Pt, double: bool, pic: &mut Pic) {
    match tail {
        "" => {}
        "^(" | "_(" | "(" | "^)" | "_)" | ")" => {
            // a hook: a half circle behind the start, on the `^` or `_` side
            let sign = if tail.starts_with('_') { -1.0 } else { 1.0 };
            let r = 2.0;
            let n = mul(left(u), sign * r);
            let c = add(s, n);
            let k = 0.552_284_75 * r;
            let back = mul(u, -1.0);
            let p1 = add(c, mul(back, r));
            let top = add(s, mul(n, 2.0));
            let pp = |q: Pt| (sp(q.0), sp(q.1));
            let segs = vec![
                PathSeg::MoveTo(sp(s.0), sp(s.1)),
                PathSeg::CurveTo([
                    pp(add(s, mul(back, k))),
                    pp(sub(p1, mul(unit(n), k))),
                    pp(p1),
                ]),
                PathSeg::CurveTo([
                    pp(add(p1, mul(unit(n), k))),
                    pp(add(top, mul(back, k))),
                    pp(top),
                ]),
            ];
            pic.stroke(segs, &[]);
        }
        t => {
            // a tail of tips read from the start: `>` points along the arrow
            let mut at = s;
            for c in t.chars() {
                match c {
                    '>' => {
                        barb(add(at, mul(u, 2.4)), u, double, pic);
                        at = add(at, mul(u, 3.0));
                    }
                    '<' => {
                        barb(at, mul(u, -1.0), double, pic);
                        at = add(at, mul(u, 3.0));
                    }
                    '|' => {
                        let n = mul(left(u), 2.5);
                        pic.line(&[add(at, n), sub(at, n)], &[]);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The two curved barbs of an arrow head with its point at `e`, along `u`.
fn barb(e: Pt, u: Pt, double: bool, pic: &mut Pic) {
    let (l, w) = if double { (3.2, 3.4) } else { (2.4, 2.6) };
    for sgn in [1.0, -1.0] {
        let n = mul(left(u), sgn);
        let end = add(sub(e, mul(u, l)), mul(n, w));
        let ctl = add(sub(e, mul(u, l * 0.55)), mul(n, w * 0.2));
        pic.quad(e, ctl, end, &[]);
    }
}
