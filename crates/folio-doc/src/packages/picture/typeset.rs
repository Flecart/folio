//! Typesetting of the `picture` environment (SPEC §5.4): an `\hbox` of the picture's
//! size whose objects are boxes of no width placed at their reference points.
//! Entry point: `Engine::picture`, called for `Node::Picture` from `typeset/blocks.rs`.

use super::{hbox_nat, hbox_to, Engine, HItem};
use crate::packages::picture::{PicObj, Picture};
use folio_layout::{BoxNode, Color, FillPath, Glue, Node as LNode, PathSeg, Scaled, Whatsit};
use std::sync::Arc;

/// `x` units of `ul`, rounded to scaled points.
fn sp(x: f64, ul: Scaled) -> Scaled {
    Scaled((x * f64::from(ul.0)).round() as i32)
}

fn fill(segments: Vec<PathSeg>, even_odd: bool) -> LNode {
    LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(FillPath {
        color: Color::Gray(0),
        even_odd,
        segments,
    }))))
}

/// A stroke of width `t` from `a` to `b` as a filled quadrilateral.
fn segment(a: (f64, f64), b: (f64, f64), t: f64) -> Vec<PathSeg> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy);
    if l == 0.0 {
        return Vec::new();
    }
    let (nx, ny) = (-dy / l * t / 2.0, dx / l * t / 2.0);
    let p = |x: f64, y: f64| (Scaled(x.round() as i32), Scaled(y.round() as i32));
    let q = [
        p(a.0 + nx, a.1 + ny),
        p(b.0 + nx, b.1 + ny),
        p(b.0 - nx, b.1 - ny),
        p(a.0 - nx, a.1 - ny),
    ];
    vec![
        PathSeg::MoveTo(q[0].0, q[0].1),
        PathSeg::LineTo(q[1].0, q[1].1),
        PathSeg::LineTo(q[2].0, q[2].1),
        PathSeg::LineTo(q[3].0, q[3].1),
        PathSeg::Close,
    ]
}

/// A circle of radius `r` (scaled points) about the origin, four Bézier quarters.
fn circle(r: f64) -> Vec<PathSeg> {
    let k = r * 0.552_284_7;
    let s = |v: f64| Scaled(v.round() as i32);
    vec![
        PathSeg::MoveTo(s(r), s(0.0)),
        PathSeg::CurveTo([(s(r), s(k)), (s(k), s(r)), (s(0.0), s(r))]),
        PathSeg::CurveTo([(s(-k), s(r)), (s(-r), s(k)), (s(-r), s(0.0))]),
        PathSeg::CurveTo([(s(-r), s(-k)), (s(-k), s(-r)), (s(0.0), s(-r))]),
        PathSeg::CurveTo([(s(k), s(-r)), (s(r), s(-k)), (s(r), s(0.0))]),
        PathSeg::Close,
    ]
}

/// A box of no size holding `n`, with its reference point moved by `(x, y)`.
fn at(n: LNode, x: Scaled, y: Scaled) -> LNode {
    let n = match n {
        LNode::HList(mut b) => {
            Arc::make_mut(&mut b).shift = -y;
            LNode::HList(b)
        }
        LNode::VList(mut b) => {
            Arc::make_mut(&mut b).shift = -y;
            LNode::VList(b)
        }
        other => {
            let mut b = hbox_nat(vec![other]);
            b.shift = -y;
            LNode::HList(Arc::new(b))
        }
    };
    LNode::HList(Arc::new(BoxNode {
        list: vec![LNode::kern(x), n],
        ..BoxNode::default()
    }))
}

impl Engine<'_> {
    /// `\begin{picture}(w,h)(x0,y0)`: an `\hbox` of `w`×`h` `\unitlength`, depth 0.
    pub(crate) fn picture(&mut self, p: &Picture) {
        let ul = self.dimen_of("1\\unitlength");
        let (w, h) = (sp(p.size.0, ul), sp(p.size.1, ul));
        let mut thick = f64::from(Scaled::pt(1).0) * 0.4;
        let mut list = Vec::new();
        for it in &p.items {
            let x = it.at.0 - p.origin.0;
            let y = it.at.1 - p.origin.1;
            let (px, py) = (sp(x, ul), sp(y, ul));
            let u = f64::from(ul.0);
            match &it.obj {
                PicObj::Thickness(t) => thick = f64::from(self.dimen_of(&t.0).0),
                PicObj::Text(nodes) => {
                    let b = self.hbox_of(nodes);
                    list.push(at(b.into_hlist(), px, py));
                }
                PicObj::Line { dir, len, arrow } => {
                    let (a, b) = *dir;
                    let (ex, ey) = if a == 0.0 {
                        (0.0, len * b.signum())
                    } else {
                        (len * a.signum(), len * a.signum() * b / a)
                    };
                    let end = (ex * u, ey * u);
                    let mut segs = segment((0.0, 0.0), end, thick);
                    if *arrow {
                        // an arrow head of about 4pt
                        let l = end.0.hypot(end.1).max(1.0);
                        let (ux, uy) = (end.0 / l, end.1 / l);
                        let hl = f64::from(Scaled::pt(4).0).min(l);
                        let hw = hl * 0.4;
                        let base = (end.0 - ux * hl, end.1 - uy * hl);
                        let s = |v: f64| Scaled(v.round() as i32);
                        segs.extend([
                            PathSeg::MoveTo(s(end.0), s(end.1)),
                            PathSeg::LineTo(s(base.0 - uy * hw), s(base.1 + ux * hw)),
                            PathSeg::LineTo(s(base.0 + uy * hw), s(base.1 - ux * hw)),
                            PathSeg::Close,
                        ]);
                    }
                    list.push(at(fill(segs, false), px, py));
                }
                PicObj::Circle { d, fill: disc } => {
                    let r = d * u / 2.0;
                    let segs = if *disc {
                        circle(r)
                    } else {
                        let mut s = circle(r + thick / 2.0);
                        s.extend(circle((r - thick / 2.0).max(0.0)));
                        s
                    };
                    list.push(at(fill(segs, !*disc), px, py));
                }
                PicObj::Oval(ow, oh) => {
                    let (hw, hh) = (ow * u / 2.0, oh * u / 2.0);
                    let r = hw.min(hh).min(f64::from(Scaled::pt(20).0));
                    let ring = |grow: f64| {
                        let s = |v: f64| Scaled(v.round() as i32);
                        let rr = (r + grow).max(0.0);
                        let (a, b) = ((s(-hw - grow), s(-hh - grow)), (s(hw + grow), s(hh + grow)));
                        super::boxes::rounded_rect(a, b, [s(rr); 4])
                    };
                    let mut segs = ring(thick / 2.0);
                    segs.extend(ring(-thick / 2.0));
                    list.push(at(fill(segs, true), px, py));
                }
                PicObj::Box {
                    size,
                    pos,
                    frame,
                    body,
                } => {
                    let (bw, bh) = (sp(size.0, ul), sp(size.1, ul));
                    let text = self.hlist_of(body);
                    let fil = Glue::fil();
                    let mut row = Vec::new();
                    if !pos.contains('l') {
                        row.push(LNode::glue(fil));
                    }
                    row.extend(text);
                    if !pos.contains('r') {
                        row.push(LNode::glue(fil));
                    }
                    let line = hbox_to(row, bw);
                    // vertical: top, bottom, or the text's middle at the box's middle
                    let (th, td) = (line.height, line.depth);
                    let ty = if pos.contains('t') {
                        bh - th
                    } else if pos.contains('b') {
                        td
                    } else {
                        (bh - th + td).div_int(2)
                    };
                    list.push(at(line.into_hlist(), px, py + ty));
                    if *frame {
                        let t = thick;
                        let (fw, fh) = (f64::from(bw.0), f64::from(bh.0));
                        let mut segs = Vec::new();
                        for (a, b) in [
                            ((0.0, 0.0), (fw, 0.0)),
                            ((fw, 0.0), (fw, fh)),
                            ((fw, fh), (0.0, fh)),
                            ((0.0, fh), (0.0, 0.0)),
                        ] {
                            segs.extend(segment(a, b, t));
                        }
                        list.push(at(fill(segs, false), px, py));
                    }
                }
                PicObj::Bezier(pts) => {
                    // the points are relative to the item's reference point
                    let pt = |k: usize| (pts[k].0 * u, pts[k].1 * u);
                    let (a, b, c) = (pt(0), pt(1), pt(2));
                    let mut segs = Vec::new();
                    let n = 24;
                    let q = |t: f64| {
                        let m = 1.0 - t;
                        (
                            m * m * a.0 + 2.0 * m * t * b.0 + t * t * c.0,
                            m * m * a.1 + 2.0 * m * t * b.1 + t * t * c.1,
                        )
                    };
                    for k in 0..n {
                        let t0 = f64::from(k) / f64::from(n);
                        let t1 = f64::from(k + 1) / f64::from(n);
                        segs.extend(segment(q(t0), q(t1), thick));
                    }
                    list.push(at(fill(segs, false), px, py));
                }
            }
        }
        let mut b = hbox_nat(list);
        b.width = w;
        b.height = h;
        b.depth = Scaled::ZERO;
        self.ensure_par();
        self.push_node(b.into_hlist());
        self.push_item(HItem::Sf(1000));
    }
}
