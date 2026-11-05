//! Typesetting for the box packages of P5e (SPEC §5.8): tcolorbox, adjustbox and the
//! graphicx transformations (through the `Save`/`SetMatrix`/`Restore` whatsits,
//! SPEC §6.1), wrapfig, nicefrac and the caption package's options.

use super::{hbox_nat, hbox_to, vbox_nat, Engine, VItem};
use crate::tree::{AdjustSpec, FloatKind, FontDecl, Node, Series, Shape, Size, TcBox, WrapFloat};
use folio_layout::{BoxNode, Color, ColorOp, Glue, Node as LNode, NodeList, Rule, Scaled, Whatsit};

/// The paragraph shape of a wrapped paragraph, and the figure (with wrapfig's
/// `\WF@size` and the minimum room) to place before its first line.
pub(crate) type WrapShape = (Vec<(Scaled, Scaled)>, Option<(BoxNode, Scaled, Scaled)>);

/// A `wrapfigure` waiting for or shaping the following paragraphs.
#[derive(Debug, Clone)]
pub(crate) struct WrapState {
    /// The figure, not yet placed (it goes before the first line of the next paragraph).
    pub figure: Option<BoxNode>,
    /// Lines still to narrow.
    pub lines: u32,
    /// The width taken from each narrowed line.
    pub cut: Scaled,
    /// `true`: the figure is on the left.
    pub left: bool,
    /// wrapfig's `\WF@size`: the room the figure needs on the page.
    pub size: Scaled,
    /// Below this much room the figure moves to the next page (`2.5\baselineskip`).
    pub min_room: Scaled,
    /// The figure's top below the zero-size line placed before the first wrapped line
    /// (the first baseline, lowered by `\intextsep` as wrapfig does).
    pub drop: Scaled,
}

/// The caption options in effect for a caption (SPEC §5.8).
#[derive(Debug, Default)]
pub(crate) struct CaptionOpts {
    /// `skip`
    pub skip: Option<Glue>,
    /// `font` (and `labelfont`/`textfont` approximated as the whole caption)
    pub font: Vec<FontDecl>,
    /// The caption is above the float body (`position=auto` with nothing before it,
    /// or `position=top`): the skips swap.
    pub top: bool,
}

/// A 16.16 fixed-point ratio `a / b`.
fn ratio(a: Scaled, b: Scaled) -> i32 {
    if b.0 == 0 {
        return 65_536;
    }
    let r = i64::from(a.0) * 65_536 / i64::from(b.0);
    r.clamp(-(1 << 30), 1 << 30) as i32
}

/// `x × f` for a 16.16 factor.
fn mul(x: Scaled, f: i32) -> Scaled {
    let v = i64::from(x.0) * i64::from(f) / 65_536;
    Scaled(v.clamp(
        -i64::from(Scaled::MAX_DIMEN.0),
        i64::from(Scaled::MAX_DIMEN.0),
    ) as i32)
}

/// graphicx's `\Gscale@box` with pdftex.def: the result has the scaled dimensions and
/// draws the original box through a transformation matrix (SPEC §6.1).
pub(crate) fn scaled_box(b: BoxNode, sx: i32, sy: i32) -> BoxNode {
    if sx == 65_536 && sy == 65_536 {
        return b;
    }
    let (w, h, d) = (b.width, b.height, b.depth);
    // \rlap{box}: a zero-width box holding the original
    let lap = BoxNode {
        width: Scaled::ZERO,
        height: h,
        depth: d,
        list: vec![b.into_hlist()],
        ..BoxNode::default()
    };
    // a negative x factor mirrors about the right edge of the result (\reflectbox)
    let wd = mul(w, sx);
    let mut list = Vec::new();
    if wd < Scaled::ZERO {
        list.push(LNode::kern(-wd));
    }
    let (h2, d2) = if sy < 0 {
        (mul(d, -sy), mul(h, -sy))
    } else {
        (mul(h, sy), mul(d, sy))
    };
    list.extend([
        LNode::Whatsit(Box::new(Whatsit::Save)),
        LNode::Whatsit(Box::new(Whatsit::SetMatrix {
            a: sx,
            b: 0,
            c: 0,
            d: sy,
        })),
        lap.into_hlist(),
        LNode::Whatsit(Box::new(Whatsit::Restore)),
    ]);
    BoxNode {
        width: wd.abs(),
        height: h2,
        depth: d2,
        list,
        ..BoxNode::default()
    }
}

/// graphicx's `\Grot@box` with pdftex.def: rotation by `deg` degrees anticlockwise
/// about the reference point; the result is the bounding box of the rotated box
/// (SPEC §6.1).
pub(crate) fn rotated_box(b: BoxNode, deg: f64) -> BoxNode {
    let r = deg.to_radians();
    let (sin, cos) = (r.sin(), r.cos());
    let fx = |v: f64| (v * 65_536.0).round() as i32;
    let (w, h, d) = (
        f64::from(b.width.0),
        f64::from(b.height.0),
        f64::from(-b.depth.0),
    );
    let pts = [(0.0, h), (w, h), (0.0, d), (w, d)];
    let xs: Vec<f64> = pts.iter().map(|(x, y)| x * cos - y * sin).collect();
    let ys: Vec<f64> = pts.iter().map(|(x, y)| x * sin + y * cos).collect();
    let fold = |v: &[f64], f: fn(f64, f64) -> f64, init: f64| v.iter().copied().fold(init, f);
    let (minx, maxx) = (fold(&xs, f64::min, f64::MAX), fold(&xs, f64::max, f64::MIN));
    let (miny, maxy) = (fold(&ys, f64::min, f64::MAX), fold(&ys, f64::max, f64::MIN));
    let (bh, bd) = (b.height, b.depth);
    let lap = BoxNode {
        width: Scaled::ZERO,
        height: bh,
        depth: bd,
        list: vec![b.into_hlist()],
        ..BoxNode::default()
    };
    BoxNode {
        width: Scaled((maxx - minx).round() as i32),
        height: Scaled(maxy.round() as i32),
        depth: Scaled((-miny).round() as i32),
        list: vec![
            LNode::kern(Scaled((-minx).round() as i32)),
            LNode::Whatsit(Box::new(Whatsit::Save)),
            LNode::Whatsit(Box::new(Whatsit::SetMatrix {
                a: fx(cos),
                b: fx(sin),
                c: fx(-sin),
                d: fx(cos),
            })),
            lap.into_hlist(),
            LNode::Whatsit(Box::new(Whatsit::Restore)),
        ],
        ..BoxNode::default()
    }
}

impl Engine<'_> {
    /// The adjustbox (and `\resizebox`) result for a typeset box (SPEC §5.8).
    pub(crate) fn adjust(&mut self, b: BoxNode, k: &AdjustSpec) -> BoxNode {
        let (w, total) = (b.width, b.height + b.depth);
        let mut sx: Option<i32> = k.scale;
        let mut sy: Option<i32> = k.scale;
        if let Some(t) = &k.width {
            let tw = self.dimen_of(&t.0);
            sx = Some(ratio(tw, w));
        }
        if let Some(t) = &k.height {
            let th = self.dimen_of(&t.0);
            sy = Some(ratio(th, if k.total { total } else { b.height }));
        }
        // keep the aspect ratio when only one dimension is given
        let (mut sx, mut sy) = match (sx, sy) {
            (Some(x), None) => (x, x),
            (None, Some(y)) => (y, y),
            (Some(x), Some(y)) => (x, y),
            (None, None) => (65_536, 65_536),
        };
        if let Some(m) = &k.max_width {
            let mw = self.dimen_of(&m.0);
            if mul(w, sx) > mw {
                let f = ratio(mw, w);
                sy = if sx == sy { f } else { sy };
                sx = f;
            }
        }
        if let Some(m) = &k.max_height {
            let mh = self.dimen_of(&m.0);
            if mul(total, sy) > mh {
                let f = ratio(mh, total);
                sx = if sx == sy { f } else { sx };
                sy = f;
            }
        }
        let out = scaled_box(b, sx, sy);
        if k.center {
            let lw = self.line_width();
            if out.width < lw {
                return hbox_to(
                    vec![LNode::glue(fil()), out.into_hlist(), LNode::glue(fil())],
                    lw,
                );
            }
        }
        out
    }

    /// multirow's `\@xmultirow` (vpos `c`): the text centred over `rows` rows of
    /// `\@arstrutbox` height, in a box of no height or depth (SPEC §5.1).
    pub(crate) fn multirow(
        &mut self,
        rows: i32,
        width: Option<&crate::tree::LengthExpr>,
        body: &[Node],
    ) -> BoxNode {
        let stretch = self.register("@arraystretch").map_or(65_536, |g| g.width.0);
        let bs = self.baselineskip().width;
        let sh = mul(bs.xn_over_d(7, 10), stretch);
        let sd = mul(bs.xn_over_d(3, 10), stretch);
        let n = rows.abs().max(1);
        let big_h = (sh + sd).mul_int(n);
        let b = if let Some(w) = width {
            {
                let w = self.dimen_of(&w.0);
                self.push_state();
                self.st_mut().align = crate::tree::ParDecl::RaggedRight;
                let list = self.vlist_of(body, w, false);
                self.pop_state();
                let mut v = vbox_nat(list);
                v.width = w;
                // \vtop: the height is the first line's
                let first = v
                    .list
                    .iter()
                    .find_map(|n| match n {
                        LNode::HList(x) | LNode::VList(x) => Some(x.height),
                        _ => None,
                    })
                    .unwrap_or(Scaled::ZERO)
                    .max(sh);
                let total = (v.height + v.depth).max(sh + sd);
                v.height = first;
                v.depth = total - first;
                hbox_nat(vec![v.into_vlist()])
            }
        } else {
            let mut h = self.hbox_of(body);
            h.height = h.height.max(sh);
            h.depth = h.depth.max(sd);
            h
        };
        let total = b.height + b.depth;
        let mut b = b;
        let w = b.width;
        b.shift = -sh + (big_h - total).div_int(2) + b.height;
        BoxNode {
            width: w,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
            list: vec![b.into_hlist()],
            ..BoxNode::default()
        }
    }

    /// The caption options for a caption of `kind` (SPEC §5.8).
    pub(crate) fn caption_opts(&mut self, kind: FloatKind) -> CaptionOpts {
        let mut o = CaptionOpts::default();
        let loaded = self.doc.settings.packages.contains_key("caption")
            || self.doc.settings.packages.contains_key("subcaption");
        if !loaded {
            return o;
        }
        let kname = match kind {
            FloatKind::Figure => "figure",
            FloatKind::Table => "table",
            FloatKind::Listing => "lstlisting",
        };
        let mut position = String::from("auto");
        let opts = self.doc.settings.caption.clone();
        for (k, key, val) in &opts {
            if !(k.is_empty() || k == kname) {
                continue;
            }
            match key.as_str() {
                "skip" | "aboveskip" => o.skip = Some(self.glue_of(val)),
                "font" | "font+" | "labelfont" | "textfont" => {
                    for f in val.split(',') {
                        if let Some(d) = caption_font(f.trim()) {
                            o.font.push(d);
                        }
                    }
                }
                "position" => position = val.clone(),
                _ => {}
            }
        }
        o.top = match position.as_str() {
            "top" | "above" | "t" => true,
            "bottom" | "below" | "b" => false,
            // position=auto: \prevdepth > -1pt means material precedes the caption
            _ => !self.has_material(),
        };
        o
    }

    /// `true` if the current vertical list holds a box or rule (TeX's `\prevdepth`
    /// is then not the `-1000pt` of an empty list).
    fn has_material(&self) -> bool {
        self.ctx.last().is_some_and(|c| {
            c.par.is_some()
                || c.v.items.iter().any(|i| {
                    matches!(
                        i,
                        VItem::N(LNode::HList(_) | LNode::VList(_) | LNode::Rule(_))
                    )
                })
        })
    }

    /// `\nicefrac{a}{b}`: nicefrac's `\NF@nkern`/`\NF@dkern` layout in the script size.
    pub(crate) fn nicefrac(&mut self, num: &[Node], den: &[Node]) {
        let one = self.hbox_of(&[Node::Text("1".into())]).height;
        self.push_state();
        let small = match self.st().size {
            Size::Normal | Size::Small => Size::Script,
            Size::Footnote | Size::Script | Size::Tiny => Size::Tiny,
            _ => Size::Footnote,
        };
        self.font_decl(FontDecl::Size(small));
        let mut n = self.hbox_of(num);
        let one_small = self.hbox_of(&[Node::Text("1".into())]).height;
        let d = self.hbox_of(den);
        self.pop_state();
        n.shift = -(one - one_small);
        let em = self.em();
        let slash = self.hbox_of(&[Node::Text("/".into())]);
        let b = hbox_nat(vec![
            n.into_hlist(),
            LNode::kern(-em.xn_over_d(1, 10)),
            slash.into_hlist(),
            LNode::kern(-em.xn_over_d(15, 100)),
            d.into_hlist(),
        ]);
        self.push_node(b.into_hlist());
    }

    // ------------------------------------------------------------ tcolorbox

    /// A `tcolorbox` (standard skin, unbreakable) (SPEC §5.8).
    pub(crate) fn tcbox(&mut self, b: &TcBox) {
        let width = match &b.width {
            Some(w) => self.dimen_of(&w.0),
            None => self.line_width(),
        };
        let rule = self.dimen_of(&b.boxrule.0);
        let trule = b.titlerule.as_ref().map_or(rule, |t| self.dimen_of(&t.0));
        let sep = self.dimen_of(&b.boxsep.0);
        let pad: Vec<Scaled> = b.pad.iter().map(|p| self.dimen_of(&p.0)).collect();
        let padt: Vec<Scaled> = b.pad_title.iter().map(|p| self.dimen_of(&p.0)).collect();
        let inner = width - rule.mul_int(2);
        // before skip
        self.par_end();
        let bs = self.baselineskip().width;
        let parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let before = self.glue_of(&b.skips.0 .0);
        let after = self.glue_of(&b.skips.1 .0);
        let started = self.has_material();
        if started && self.is_main() {
            let mut g = sub(before, parskip);
            if b.balanced {
                let pd = self.ctx_prev_depth();
                let tenth3 = bs.xn_over_d(3, 10);
                if let Some(pd) = pd.filter(|&d| d >= Scaled::ZERO && d <= tenth3) {
                    g.width += tenth3 - pd;
                }
            }
            self.addvspace(g);
        } else if started {
            let g = sub(before, parskip);
            self.addvspace(g);
        }
        // colours (SPEC §5.9): frame, title background and text, upper background
        let colour = |e: &Self, x: &str| e.doc.settings.colors.eval(x).ok();
        let c_frame = colour(self, &b.colframe);
        let c_back = colour(self, &b.colback);
        let c_title = colour(self, &b.coltitle);
        let c_backtitle = b
            .colbacktitle
            .as_deref()
            .and_then(|x| colour(self, x))
            .or(c_frame);
        let c_text = b.coltext.as_deref().and_then(|x| colour(self, x));
        // a part: `kern above, [left kern, content], kern below` on a background
        let part = |content: BoxNode,
                    left: Scaled,
                    above: Scaled,
                    below: Scaled,
                    bg: Option<Color>,
                    fg: Option<Color>|
         -> LNode {
            let mut row = Vec::new();
            if let Some(c) = fg {
                row.push(cop(ColorOp::Push(c)));
            }
            row.extend([LNode::kern(left), content.into_vlist()]);
            if fg.is_some() {
                row.push(cop(ColorOp::Pop));
            }
            row.push(LNode::glue(fil()));
            let mut v = vbox_nat(vec![
                LNode::kern(above),
                hbox_to(row, inner).into_hlist(),
                LNode::kern(below),
            ]);
            v.width = inner;
            let mut line = Vec::new();
            if let Some(c) = bg {
                line.extend(super::color::backdrop(
                    c,
                    inner,
                    Some(v.height),
                    Some(v.depth),
                ));
            }
            line.push(v.into_vlist());
            hbox_nat(line).into_hlist()
        };
        let mut col: NodeList = Vec::new();
        if let Some(t) = &b.title {
            let wt = inner - sep.mul_int(2) - padt[0] - padt[1];
            self.push_state();
            let list = self.vlist_of(t, wt, true);
            self.pop_state();
            let mut tb = vbox_nat(list);
            tb.width = wt;
            col.push(part(
                tb,
                sep + padt[0],
                sep + padt[2],
                padt[3] + sep,
                c_backtitle,
                c_title,
            ));
            col.push(self.frame_rule(Some(inner), Some(trule), c_frame));
        }
        let wu = inner - sep.mul_int(2) - pad[0] - pad[1];
        self.push_state();
        if b.center {
            self.st_mut().align = crate::tree::ParDecl::Centering;
        }
        let list = self.vlist_of(&b.body, wu, true);
        self.pop_state();
        let list: NodeList = list
            .into_iter()
            .skip_while(|n| matches!(n, LNode::Glue(_) | LNode::Penalty(_)))
            .collect();
        let mut ub = vbox_nat(list);
        ub.width = wu;
        col.push(part(
            ub,
            sep + pad[0],
            sep + pad[2],
            pad[3] + sep,
            c_back,
            c_text,
        ));
        let mut colbox = vbox_nat(col);
        colbox.width = inner;
        // the frame: rules around the column in the frame colour
        let (ch, cd) = (colbox.height, colbox.depth);
        let vr = |e: &Self| e.frame_side(rule, ch, cd, c_frame);
        let mid = hbox_nat(vec![vr(self), colbox.into_vlist(), vr(self)]);
        let hr = |e: &Self| {
            let r = e.frame_rule(Some(width), Some(rule), c_frame);
            hbox_nat(vec![r]).into_hlist()
        };
        let mut outer = vbox_nat(vec![hr(self), mid.into_hlist(), hr(self)]);
        outer.width = width;
        // the box is set like a \noindent paragraph of one line at the left margin
        let left = self.left_margin();
        let line = hbox_nat(vec![LNode::kern(left), outer.into_vlist()]);
        let bskip = self.baselineskip();
        self.set_ctx_prev_depth(None);
        self.append_box(line, bskip);
        // after skip
        if b.balanced {
            self.set_ctx_prev_depth(Some(bs.xn_over_d(3, 10)));
        }
        if self.is_main() || started {
            self.addvspace(sub(after, parskip));
        }
    }

    /// A vertical rule of the frame, `w × (h + d)`, in its colour.
    fn frame_side(&self, w: Scaled, h: Scaled, d: Scaled, c: Option<Color>) -> LNode {
        let r = LNode::Rule(Rule {
            width: Some(w),
            height: Some(h),
            depth: Some(d),
        });
        let Some(c) = c else { return r };
        BoxNode {
            width: w,
            height: h,
            depth: d,
            list: vec![cop(ColorOp::Push(c)), r, cop(ColorOp::Pop)],
            ..BoxNode::default()
        }
        .into_hlist()
    }

    /// A rule of the frame in its colour: `width` `None` and `height` given is a
    /// horizontal rule of the enclosing width, `width` given and `height` `None` a
    /// vertical rule of the enclosing height.
    fn frame_rule(&self, width: Option<Scaled>, height: Option<Scaled>, c: Option<Color>) -> LNode {
        let r = LNode::Rule(Rule {
            width,
            height,
            depth: if height.is_some() {
                Some(Scaled::ZERO)
            } else {
                None
            },
        });
        let Some(c) = c else { return r };
        if width.is_some() && height.is_none() {
            // in an hlist: colour around the rule
            let w = width.unwrap_or_default();
            let b = BoxNode {
                width: w,
                list: vec![cop(ColorOp::Push(c)), r, cop(ColorOp::Pop)],
                ..BoxNode::default()
            };
            return b.into_hlist();
        }
        // a horizontal rule in a vlist: an hbox of the rule's colour
        let h = height.unwrap_or_default();
        let w = width.unwrap_or_default();
        let inner = LNode::Rule(Rule {
            width: Some(w),
            height: Some(h),
            depth: Some(Scaled::ZERO),
        });
        let b = BoxNode {
            width: w,
            height: h,
            list: vec![cop(ColorOp::Push(c)), inner, cop(ColorOp::Pop)],
            ..BoxNode::default()
        };
        b.into_hlist()
    }

    // ------------------------------------------------------------ wrapfig

    /// `wrapfigure`: typesets the figure and narrows the following lines (SPEC §5.8).
    pub(crate) fn wrap_float(&mut self, w: &WrapFloat) {
        self.par_end();
        let width = self.dimen_of(&w.width.0);
        let width = if width <= Scaled::ZERO {
            self.line_width().div_int(2)
        } else {
            width
        };
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.font_decl(FontDecl::Size(Size::Normal));
        let list = self.vlist_of(&w.body, width, false);
        self.pop_state();
        let mut b = vbox_nat(list);
        b.width = width;
        let col_sep = self
            .register("columnsep")
            .map_or(Scaled::pt(10), |g| g.width);
        let over = w
            .overhang
            .as_ref()
            .map_or(Scaled::ZERO, |o| self.dimen_of(&o.0));
        let bs = self.baselineskip().width;
        let isep = self
            .register("intextsep")
            .map_or(Scaled::pt(12), |g| g.width);
        // wrapfig's \WF@startwrapping: `[n]` wraps n lines; otherwise one less than
        // (total + 1.5\baselineskip + 2\intextsep + 1.1\baselineskip) / \baselineskip
        let lines = w.lines.map_or_else(
            || {
                let h = b.height + b.depth + bs.xn_over_d(26, 10) + isep.mul_int(2);
                if bs.0 > 0 {
                    (h.0 / bs.0 - 1).max(1) as u32
                } else {
                    1
                }
            },
            // `\c@WF@wrappedlines` is n + 1, and wrapfig's empty `\@@par` before the
            // first wrapped paragraph uses one of them: n lines are narrowed
            |n| n,
        );
        if !self.is_main() {
            // inside a box: set in place
            self.vpush(b.into_vlist());
            return;
        }
        self.wrap = Some(WrapState {
            size: b.height + b.depth + bs.xn_over_d(15, 10) + isep.mul_int(2),
            min_room: bs.xn_over_d(25, 10),
            drop: bs.xn_over_d(7, 10) + isep,
            figure: Some(b),
            lines,
            cut: width + col_sep - over,
            left: matches!(w.side, 'l' | 'L' | 'i' | 'I'),
        });
    }

    /// The paragraph shape of a wrapped paragraph and the figure to place before its
    /// first line (called by `par_end`).
    pub(crate) fn wrap_shape(&mut self, hsize: Scaled, left: Scaled) -> Option<WrapShape> {
        let ws = self.wrap.as_mut()?;
        if ws.lines == 0 {
            self.wrap = None;
            return None;
        }
        let narrowed = hsize - ws.cut;
        let indent = if ws.left { left + ws.cut } else { left };
        let mut shape: Vec<(Scaled, Scaled)> = (0..ws.lines).map(|_| (indent, narrowed)).collect();
        shape.push((left, hsize));
        let fig = ws.figure.take().map(|f| {
            // a zero-size line holding the figure, its top at the next line's top
            let x = if ws.left {
                left
            } else {
                left + hsize - f.width
            };
            let mut fb = f;
            fb.shift = fb.height + ws.drop;
            BoxNode {
                width: Scaled::ZERO,
                height: Scaled::ZERO,
                depth: Scaled::ZERO,
                list: vec![LNode::kern(x), fb.into_vlist()],
                ..BoxNode::default()
            }
        });
        let fig = fig.map(|f| (f, ws.size, ws.min_room));
        Some((shape, fig))
    }

    /// Records that `n` lines of a wrapped paragraph were set.
    pub(crate) fn wrap_consume(&mut self, n: usize) {
        if let Some(ws) = self.wrap.as_mut() {
            ws.lines = ws.lines.saturating_sub(n as u32);
            if ws.lines == 0 {
                self.wrap = None;
            }
        }
    }
}

fn cop(o: ColorOp) -> LNode {
    super::color::op(o)
}

fn fil() -> Glue {
    Glue {
        stretch: Scaled::pt(1),
        stretch_order: folio_layout::Order::Fil,
        ..Glue::ZERO
    }
}

fn sub(a: Glue, b: Glue) -> Glue {
    Glue {
        width: a.width - b.width,
        stretch: a.stretch - b.stretch,
        shrink: a.shrink - b.shrink,
        ..a
    }
}

/// A caption `font=` value as declarations.
fn caption_font(v: &str) -> Option<FontDecl> {
    Some(match v {
        "scriptsize" => FontDecl::Size(Size::Script),
        "footnotesize" => FontDecl::Size(Size::Footnote),
        "small" => FontDecl::Size(Size::Small),
        "normalsize" => FontDecl::Size(Size::Normal),
        "large" => FontDecl::Size(Size::Large1),
        "Large" => FontDecl::Size(Size::Large2),
        "it" => FontDecl::Shape(Shape::Italic),
        "sl" => FontDecl::Shape(Shape::Slanted),
        "sc" => FontDecl::Shape(Shape::SmallCaps),
        "up" => FontDecl::Shape(Shape::Upright),
        "bf" => FontDecl::Series(Series::Bold),
        "md" => FontDecl::Series(Series::Medium),
        "sf" => FontDecl::Family(crate::tree::Family::Sans),
        "tt" => FontDecl::Family(crate::tree::Family::Mono),
        "rm" => FontDecl::Family(crate::tree::Family::Roman),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_1_scaled_box_dimensions_and_matrix() {
        // SPEC §6.1: a transformed box has the scaled dimensions and a zero-width core
        let b = BoxNode {
            width: Scaled::pt(100),
            height: Scaled::pt(10),
            depth: Scaled::pt(4),
            ..BoxNode::default()
        };
        let s = scaled_box(b, 32_768, 32_768);
        assert_eq!(s.width, Scaled::pt(50));
        assert_eq!(s.height, Scaled::pt(5));
        assert_eq!(s.depth, Scaled::pt(2));
        assert!(
            matches!(&s.list[1], LNode::Whatsit(w) if matches!(**w, Whatsit::SetMatrix { a: 32_768, d: 32_768, .. }))
        );
        assert!(matches!(&s.list[2], LNode::HList(c) if c.width == Scaled::ZERO));
    }

    #[test]
    fn s6_1_rotated_box_bounding_box() {
        // SPEC §6.1: \rotatebox{90} of a 100pt × (10pt + 4pt) box
        let b = BoxNode {
            width: Scaled::pt(100),
            height: Scaled::pt(10),
            depth: Scaled::pt(4),
            ..BoxNode::default()
        };
        let r = rotated_box(b, 90.0);
        assert_eq!(r.width, Scaled::pt(14));
        assert_eq!(r.height, Scaled::pt(100));
        assert_eq!(r.depth, Scaled::ZERO);
        assert!(matches!(&r.list[0], LNode::Kern(k) if k.width == Scaled::pt(10)));
    }

    #[test]
    fn s5_8_adjust_ratio() {
        assert_eq!(ratio(Scaled::pt(50), Scaled::pt(100)), 32_768);
        assert_eq!(ratio(Scaled::pt(1), Scaled::ZERO), 65_536);
    }
}
