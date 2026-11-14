//! Typesetting for the box packages of P5e (SPEC §5.8): tcolorbox, adjustbox and the
//! graphicx transformations (through the `Save`/`SetMatrix`/`Restore` whatsits,
//! SPEC §6.1), wrapfig, nicefrac and the caption package's options.

use super::{hbox_nat, hbox_to, vbox_nat, Engine, VItem};
use crate::tree::{AdjustSpec, FloatKind, FontDecl, Node, Series, Shape, Size, TcBox, WrapFloat};
use folio_layout::{
    BoxNode, Color, ColorOp, FillPath, Glue, Node as LNode, NodeList, PathSeg, Rule, Scaled,
    Whatsit,
};

/// The paragraph shape of a wrapped paragraph, and the figure (with wrapfig's
/// `\WF@size` and the minimum room) to place before its first line.
pub(crate) type WrapShape = (Vec<(Scaled, Scaled)>, Option<(BoxNode, Scaled, Scaled)>);

/// A `wrapfigure` waiting for or shaping the following paragraphs.
#[derive(Debug, Clone, Hash)]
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
    /// `font` (the whole caption)
    pub font: Vec<FontDecl>,
    /// `labelfont` (the label, `Figure 1`)
    pub label_font: Vec<FontDecl>,
    /// `textfont` (the caption text)
    pub text_font: Vec<FontDecl>,
    /// `color=` in `labelfont` (the label's colour)
    pub label_color: Option<folio_layout::Color>,
    /// `color=` in `textfont` (the caption text's colour)
    pub text_color: Option<folio_layout::Color>,
    /// The caption is above the float body (`position=auto` with nothing before it,
    /// or `position=top`): the skips swap.
    pub top: bool,
    /// `labelsep`: the text after the label (`colon` `:`, `period` `.`, `space`/`none`).
    pub label_sep: Option<&'static str>,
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

    /// multirow's `\@xmultirow` (vpos `c`, SPEC §5.8): the text (`\strut text\strut`, an
    /// hbox, or a ragged-right paragraph of the width) is centred by `\vfill`s in a box
    /// of `|n|` × (`\ht` + `\dp` of `\@arstrutbox`) whose top is at the strut's top
    /// (`n > 0`) or which ends at the `\@arstrutbox` depth (`n < 0`); the result has no
    /// height or depth.
    pub(crate) fn multirow(
        &mut self,
        rows: i32,
        width: Option<&crate::tree::LengthExpr>,
        body: &[Node],
    ) -> BoxNode {
        // the \@arstrutbox of the table being set (outside a table: of the current size)
        let (sh, sd) = super::table::strutbox(self.baselineskip().width);
        let ar_h = self.register("@arstrutht").map_or(sh, |g| g.width);
        let ar_d = self.register("@arstrutdp").map_or(sd, |g| g.width);
        let dima = (ar_h + ar_d).mul_int(rows.abs().max(1));
        let strut = |h: Scaled, d: Scaled| {
            LNode::Rule(Rule {
                width: Some(Scaled::ZERO),
                height: Some(h),
                depth: Some(d),
            })
        };
        // the content's total height (box0 is a \vtop to dima filled by \vfill)
        let (content, w) = if let Some(wexpr) = width {
            let w = self.dimen_of(&wexpr.0);
            self.push_state();
            self.st_mut().align = crate::tree::ParDecl::RaggedRight;
            let list = self.vlist_of(body, w, false);
            self.pop_state();
            let mut v = vbox_nat(list);
            v.width = w;
            // \strut at both ends of the paragraph: the first line at least .7, the last
            // at least .3 \baselineskip
            let first = v
                .list
                .iter()
                .find_map(|n| match n {
                    LNode::HList(x) | LNode::VList(x) => Some(x.height),
                    _ => None,
                })
                .unwrap_or(Scaled::ZERO);
            let top_pad = sh - first;
            let bot_pad = sd - v.depth;
            let mut list = Vec::new();
            if top_pad > Scaled::ZERO {
                list.push(LNode::kern(top_pad));
            }
            list.push(v.into_vlist());
            if bot_pad > Scaled::ZERO {
                list.push(LNode::kern(bot_pad));
            }
            let mut c = vbox_nat(list);
            c.width = w;
            (c, w)
        } else {
            let mut h = self.hbox_of(body);
            h.list.insert(0, strut(sh, sd));
            h.height = h.height.max(sh);
            h.depth = h.depth.max(sd);
            let w = h.width;
            (vbox_nat(vec![h.into_hlist()]), w)
        };
        let total = content.height + content.depth;
        // \vtop to dima{\vfill text \vfill}: its top gap
        let gap = (dima - total).div_int(2);
        // the shift up of box0's top above the baseline
        let raise = if rows > 0 { ar_h } else { dima - ar_d };
        let mut c = content;
        c.shift = -raise + gap + c.height;
        BoxNode {
            width: w,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
            list: vec![c.into_vlist()],
            ..BoxNode::default()
        }
    }

    /// `\shortstack[pos]`: `\vbox{\baselineskip-1pt \lineskip3pt \halign{..}}`, each
    /// line an hbox of the widest line's width aligned by `pos` (SPEC §5.8).
    pub(crate) fn shortstack(&mut self, pos: char, body: &[Node]) -> BoxNode {
        let mut lines: Vec<BoxNode> = body
            .split(|n| matches!(n, Node::LineBreak { .. }))
            .map(|l| {
                let mut l = l.to_vec();
                while matches!(l.last(), Some(Node::Space)) {
                    l.pop();
                }
                self.hbox_of(&l)
            })
            .collect();
        if matches!(body.last(), Some(Node::LineBreak { .. })) {
            lines.pop();
        }
        let w = lines
            .iter()
            .map(|b| b.width)
            .fold(Scaled::ZERO, Scaled::max);
        let mut list = Vec::new();
        let mut prev: Option<Scaled> = None;
        for b in lines {
            if prev.is_some() {
                // \baselineskip -1pt: always \lineskip
                list.push(LNode::glue(Glue::fixed(Scaled::pt(3))));
            }
            prev = Some(b.depth);
            let row = match pos {
                'l' => vec![b.into_hlist(), LNode::glue(fil())],
                'r' => vec![LNode::glue(fil()), b.into_hlist()],
                _ => vec![LNode::glue(fil()), b.into_hlist(), LNode::glue(fil())],
            };
            list.push(hbox_to(row, w).into_hlist());
        }
        let mut v = vbox_nat(list);
        v.width = w;
        v
    }

    /// The caption options for a caption of `kind` (SPEC §5.8); `sub`: a subcaption
    /// (`\caption` in a `subfigure`), whose skip is subcaption's `skip=6pt` unless a
    /// `\captionsetup[sub]` (or `[subfigure]`/`[subtable]`) sets it.
    pub(crate) fn caption_opts(&mut self, kind: FloatKind, sub: bool) -> CaptionOpts {
        let mut o = CaptionOpts::default();
        let loaded = self.doc.settings.packages.contains_key("caption")
            || self.doc.settings.packages.contains_key("subcaption");
        if !loaded {
            // a class's `\@makecaption` and `\fnum@figure` (SPEC §5.8 "Redefinitions")
            let k = &self.doc.settings.kernel;
            if let Some((size, sep)) = &k.caption {
                o.font.extend(size.map(FontDecl::Size));
                o.label_sep = Some(match sep.as_str() {
                    "." => ".",
                    "" => "",
                    _ => ":",
                });
            }
            if let Some(f) = &k.fnum_font {
                o.label_font.clone_from(f);
            }
            return o;
        }
        let kname = match kind {
            FloatKind::Figure => "figure",
            FloatKind::Table => "table",
            FloatKind::Listing => "lstlisting",
            FloatKind::Algorithm => "algorithm",
        };
        let mut position = String::from("auto");
        let opts = self.doc.settings.caption.clone();
        // `font=` replaces the earlier `font=` (`font+=` adds to it), `labelfont=` and
        // `textfont=` the earlier ones of their kind
        let mut main_font: Vec<FontDecl> = Vec::new();
        let sub_kind = format!("sub{kname}");
        let mut sub_skip = Some(Glue::fixed(Scaled::pt(6)));
        for (k, key, val) in &opts {
            let for_sub = k == "sub" || *k == sub_kind;
            if sub && for_sub && matches!(key.as_str(), "skip" | "aboveskip") {
                sub_skip = Some(self.glue_of(val));
                continue;
            }
            if sub && for_sub && key == "position" {
                position = val.clone();
                continue;
            }
            if !(k.is_empty() || k == kname) {
                continue;
            }
            match key.as_str() {
                "skip" | "aboveskip" => o.skip = Some(self.glue_of(val)),
                "font" | "font+" | "labelfont" | "textfont" => {
                    let mut decls = Vec::new();
                    let mut color = None;
                    for f in val.split(',') {
                        let f = f
                            .trim()
                            .trim_start_matches('{')
                            .trim_end_matches('}')
                            .trim();
                        if let Some(c) = f.strip_prefix("color=") {
                            // caption's `color=name` font option
                            color = self.doc.settings.colors.eval(c.trim()).ok();
                        } else if let Some(d) = caption_font(f) {
                            decls.push(d);
                        } else if let Some((_, _, code)) = opts
                            .iter()
                            .rev()
                            .find(|(k, _, _)| *k == format!("#font:{f}"))
                        {
                            decls.extend(declared_font(code));
                        }
                    }
                    match key.as_str() {
                        "font" => main_font = decls,
                        "font+" => main_font.extend(decls),
                        "labelfont" => {
                            o.label_font = decls;
                            o.label_color = color;
                        }
                        "textfont" => {
                            o.text_font = decls;
                            o.text_color = color;
                        }
                        _ => {}
                    }
                }
                "position" => position = val.clone(),
                "labelsep" => {
                    o.label_sep = match val.trim() {
                        "colon" => Some(":"),
                        "period" => Some("."),
                        "space" | "none" | "quad" | "newline" | "endash" => Some(""),
                        _ => o.label_sep,
                    };
                }
                _ => {}
            }
        }
        o.font.extend(main_font);
        if sub {
            o.skip = sub_skip;
        }
        o.top = match position.as_str() {
            "top" | "above" | "t" => true,
            "bottom" | "below" | "b" => false,
            // a subcaption first in its block still takes its skip above (pdflatex
            // probe: `[t]` subfigure, caption first: height 0, skip, caption, body)
            _ if sub => false,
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

    /// A `tcolorbox` with the standard skin, unbreakable (SPEC §5.8): the frame and the
    /// interior are filled paths (outer boundary in `colframe`, then the interior in
    /// `colback`, the title area in `colbacktitle` when `title filled`), the title and
    /// upper boxes are placed on top, and the box is a `\noindent` paragraph of one line
    /// between tcolorbox's before and after skips.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn tcbox(&mut self, b: &TcBox) {
        let mut width = match &b.width {
            Some(w) => self.dimen_of(&w.0),
            None => self.line_width(),
        };
        // `oversize`: \linewidth plus the rules, `boxsep` and paddings, moved left by the
        // left ones (`enlarge left by`), with the box's final values
        let mut shift = Scaled::ZERO;
        if b.oversize {
            let [l, lu, bsep, ru, r] = [&b.rules[0], &b.pad[0], &b.boxsep, &b.pad[1], &b.rules[1]]
                .map(|x| self.dimen_of(&x.0));
            width = self.line_width() + l + lu + bsep.mul_int(2) + ru + r;
            shift = -(l + lu + bsep);
        }
        let [lr, rr, tr, br] = [0, 1, 2, 3].map(|k| self.dimen_of(&b.rules[k].0));
        let trule = self.dimen_of(&b.titlerule.0);
        let sep = self.dimen_of(&b.boxsep.0);
        let arc = self.dimen_of(&b.arc.0);
        // auto outer arc: the arc plus the thinnest rule (arc is curved)
        let outer = match &b.outer_arc {
            Some(a) => self.dimen_of(&a.0),
            None => arc + lr.min(rr).min(tr).min(br),
        };
        let pad: Vec<Scaled> = b.pad.iter().map(|p| self.dimen_of(&p.0)).collect();
        let padt: Vec<Scaled> = b.pad_title.iter().map(|p| self.dimen_of(&p.0)).collect();
        let inner = width - lr - rr;
        // before skip
        self.par_end();
        let bs = self.baselineskip().width;
        let parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let before = self.glue_of(&b.skips.0 .0);
        let after = self.glue_of(&b.skips.1 .0);
        let started = self.has_material();
        if started {
            let mut g = sub(before, parskip);
            if b.balanced {
                // \addvspace{#1 + .3\baselineskip - \prevdepth - \parskip} when the
                // depth is between 0 and .3\baselineskip
                let tenth3 = super::table::strutbox(bs).1;
                if let Some(pd) = self
                    .ctx_prev_depth()
                    .filter(|&d| d >= Scaled::ZERO && d <= tenth3)
                {
                    g.width += tenth3 - pd;
                }
            }
            self.addvspace(g);
            // \nointerlineskip, then \noindent starts a paragraph: \parskip
            self.vskip(parskip);
        }
        // colours (SPEC §5.9)
        let colour = |e: &Self, x: &str| e.doc.settings.colors.eval(x).ok();
        let c_frame = colour(self, &b.colframe).unwrap_or(Color::Gray(16_384));
        let c_back = colour(self, &b.colback).unwrap_or(Color::Gray(62_259));
        let c_title = colour(self, &b.coltitle);
        let c_backtitle = colour(self, &b.colbacktitle).unwrap_or(c_frame);
        let c_text = b.coltext.as_deref().and_then(|x| colour(self, x));
        // the title and upper parts: minipages of their widths (total height)
        let part = |e: &mut Self, nodes: &[Node], w: Scaled, center: bool| -> BoxNode {
            e.push_state();
            if center {
                e.st_mut().align = crate::tree::ParDecl::Centering;
            }
            let list = e.vlist_of(nodes, w, true);
            e.pop_state();
            let list: NodeList = list
                .into_iter()
                .skip_while(|n| matches!(n, LNode::Glue(_) | LNode::Penalty(_)))
                .collect();
            let mut v = vbox_nat(list);
            v.width = w;
            v
        };
        let title = b.title.as_ref().map(|t| {
            let wt = inner - sep.mul_int(2) - padt[0] - padt[1];
            part(self, t, wt, false)
        });
        let wu = inner - sep.mul_int(2) - pad[0] - pad[1];
        let frame = TcbFrame {
            width,
            rules: [lr, rr, tr, br],
            trule,
            sep,
            arc,
            outer,
            pad: [pad[0], pad[1], pad[2], pad[3]],
            padt: [padt[0], padt[1], padt[2], padt[3]],
            rounded: b.rounded,
            frame_hidden: b.frame_hidden,
            interior_hidden: b.interior_hidden,
            title_filled: b.title_filled,
            colors: [c_frame, c_back, c_backtitle],
            c_title,
            c_text,
            x: self.left_margin() + shift,
        };
        if b.breakable && self.is_main() && self.in_multicol == 0 {
            // `breakable` (SPEC §5.8): the page loop splits the upper part where the
            // page ends; every part gets its own frame, the first the title
            self.push_state();
            if b.center {
                self.st_mut().align = crate::tree::ParDecl::Centering;
            }
            let list = self.vlist_of(&b.body, wu, true);
            self.pop_state();
            let rows: NodeList = list
                .into_iter()
                .skip_while(|n| matches!(n, LNode::Glue(_) | LNode::Penalty(_)))
                .collect();
            if let Some(c) = self.ctx.last_mut() {
                c.nobreak = false;
            }
            self.vitem(VItem::Tcb(Box::new(TcbBreak {
                frame,
                title,
                rows,
                upper_width: wu,
                first: true,
            })));
            self.set_ctx_prev_depth(if b.balanced {
                Some(super::table::strutbox(bs).1)
            } else {
                None
            });
            self.addvspace(sub(after, parskip));
            return;
        }
        let upper = part(self, &b.body, wu, b.center);
        let pic = tcb_pic(&frame, title, upper);
        // the box is a \noindent paragraph of one line at the left margin
        let line = hbox_nat(vec![LNode::kern(frame.x), pic.into_hlist()]);
        let bskip = self.baselineskip();
        // \nointerlineskip; right after a heading (LaTeX's \if@nobreak) the box gets the
        // usual interline glue, as pdflatex sets it, and the paragraph ends the heading's
        // no-break state
        let after_heading = self.ctx.last().is_some_and(|c| c.nobreak);
        if !after_heading {
            self.set_ctx_prev_depth(None);
        }
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = false;
        }
        self.append_box(line, bskip);
        // after skip: balanced, the depth of a strut; else `\nointerlineskip`
        if b.balanced {
            self.set_ctx_prev_depth(Some(super::table::strutbox(bs).1));
        } else {
            self.set_ctx_prev_depth(None);
        }
        self.addvspace(sub(after, parskip));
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

/// The frame of a `tcolorbox` (standard skin), its lengths and colours resolved.
#[derive(Debug, Clone)]
pub(crate) struct TcbFrame {
    width: Scaled,
    /// Left, right, top, bottom rules.
    rules: [Scaled; 4],
    trule: Scaled,
    sep: Scaled,
    arc: Scaled,
    outer: Scaled,
    /// Left, right, top, bottom paddings of the upper part and of the title.
    pad: [Scaled; 4],
    padt: [Scaled; 4],
    rounded: [bool; 4],
    frame_hidden: bool,
    interior_hidden: bool,
    title_filled: bool,
    /// `colframe`, `colback`, `colbacktitle`.
    colors: [Color; 3],
    c_title: Option<Color>,
    c_text: Option<Color>,
    /// The box's offset from the left of the line.
    x: Scaled,
}

/// A `breakable` tcolorbox waiting for the page loop (SPEC §5.8): the upper part's
/// vertical list is split where the page ends (TeX's `\vsplit`), each part framed.
#[derive(Debug, Clone)]
pub struct TcbBreak {
    frame: TcbFrame,
    /// The title (first part only).
    title: Option<BoxNode>,
    /// The upper part's vertical list.
    rows: NodeList,
    upper_width: Scaled,
    /// No part was set yet.
    first: bool,
}

fn is_box(n: &LNode) -> bool {
    matches!(n, LNode::HList(_) | LNode::VList(_) | LNode::Rule(_))
}

impl TcbBreak {
    /// The height a part adds to its upper material (rules, separations, paddings and,
    /// on the first part, the title).
    fn overhead(&self) -> Scaled {
        let f = &self.frame;
        let title = self.title.as_ref().map_or(Scaled::ZERO, |t| {
            f.trule + f.sep.mul_int(2) + f.padt[2] + f.padt[3] + t.height + t.depth
        });
        title + f.rules[2] + f.rules[3] + f.sep.mul_int(2) + f.pad[2] + f.pad[3]
    }

    /// Splits off the next part for a page with `room` left: the line to contribute
    /// and whether more parts follow; `None` when nothing fits and the page is not
    /// empty (the part goes to the next page).
    pub(crate) fn next_part(&mut self, room: Scaled, page_empty: bool) -> Option<(BoxNode, bool)> {
        let avail = room - self.overhead();
        let (brk, _) = folio_layout::page::vert_break(&self.rows, avail, Scaled::MAX_DIMEN);
        let mut at = brk.unwrap_or(self.rows.len());
        // `lines before break=2`: a first part needs two lines (or all there are)
        let need = if self.first {
            self.rows.iter().filter(|n| is_box(n)).count().min(2)
        } else {
            1
        };
        if self.rows[..at].iter().filter(|n| is_box(n)).count() < need {
            if !page_empty {
                return None;
            }
            // nothing fits even on an empty page: the first box anyway
            at = self
                .rows
                .iter()
                .position(is_box)
                .map_or(self.rows.len(), |i| i + 1);
        }
        let rest = self.rows.split_off(at);
        let rest = folio_layout::page::prune_page_top(rest, Glue::ZERO);
        let mut part: NodeList = std::mem::replace(&mut self.rows, rest);
        while matches!(
            part.last(),
            Some(LNode::Glue(_) | LNode::Penalty(_) | LNode::Kern(_))
        ) {
            part.pop();
        }
        let more = self.rows.iter().any(is_box);
        self.first = false;
        let mut upper = vbox_nat(part);
        upper.width = self.upper_width;
        let pic = tcb_pic(&self.frame, self.title.take(), upper);
        Some((
            hbox_nat(vec![LNode::kern(self.frame.x), pic.into_hlist()]),
            more,
        ))
    }
}

/// The picture of a tcolorbox (part): the frame, the interior and the title area as
/// filled paths, the title and upper boxes on top (SPEC §5.8).
fn tcb_pic(f: &TcbFrame, title: Option<BoxNode>, upper: BoxNode) -> BoxNode {
    let width = f.width;
    let [lr, rr, tr, br] = f.rules;
    let (trule, sep, arc, outer) = (f.trule, f.sep, f.arc, f.outer);
    let (pad, padt) = (f.pad, f.padt);
    let [c_frame, c_back, c_backtitle] = f.colors;
    let h_upper = upper.height + upper.depth;
    let h_padtitle = title.as_ref().map_or(Scaled::ZERO, |t| {
        trule + sep.mul_int(2) + padt[2] + padt[3] + t.height + t.depth
    });
    let height = h_padtitle + tr + br + sep.mul_int(2) + pad[2] + pad[3] + h_upper;
    let inner_h = height - tr - br - h_padtitle;
    let [nw, ne, sw, se] = f.rounded;
    let pick = |on: bool, r: Scaled| if on { r } else { Scaled::ZERO };
    // the frame, the interior and the title area (`frame hidden`, `interior hidden`:
    // not drawn; a frame around a hidden interior is the ring between the two)
    let mut list = Vec::new();
    if !f.frame_hidden {
        let mut segs = rounded_rect(
            (Scaled::ZERO, Scaled::ZERO),
            (width, height),
            [
                pick(nw, outer),
                pick(ne, outer),
                pick(sw, outer),
                pick(se, outer),
            ],
        );
        let ring = f.interior_hidden;
        if ring {
            segs.extend(rounded_rect(
                (lr, br),
                (width - rr, height - tr),
                [pick(nw, arc), pick(ne, arc), pick(sw, arc), pick(se, arc)],
            ));
        }
        list.push(LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(
            FillPath {
                color: c_frame,
                even_odd: ring,
                segments: segs,
            },
        )))));
    }
    if f.interior_hidden {
        // nothing under the text
    } else if title.is_some() {
        list.push(fill(
            c_back,
            rounded_rect(
                (lr, br),
                (width - rr, br + inner_h),
                [Scaled::ZERO, Scaled::ZERO, pick(sw, arc), pick(se, arc)],
            ),
        ));
        if f.title_filled {
            list.push(fill(
                c_backtitle,
                rounded_rect(
                    (lr, br + inner_h + trule),
                    (width - rr, height - tr),
                    [pick(nw, arc), pick(ne, arc), Scaled::ZERO, Scaled::ZERO],
                ),
            ));
        }
    } else {
        list.push(fill(
            c_back,
            rounded_rect(
                (lr, br),
                (width - rr, height - tr),
                [pick(nw, arc), pick(ne, arc), pick(sw, arc), pick(se, arc)],
            ),
        ));
    }
    // the text boxes, top-aligned at their places
    let placed = |bx: BoxNode, x: Scaled, fg: Option<Color>| -> LNode {
        let mut row = Vec::new();
        if let Some(c) = fg {
            row.push(cop(ColorOp::Push(c)));
        }
        row.extend([LNode::kern(x), bx.into_vlist()]);
        if fg.is_some() {
            row.push(cop(ColorOp::Pop));
        }
        row.push(LNode::glue(fil()));
        hbox_to(row, width).into_hlist()
    };
    let mut col = vec![LNode::kern(tr)];
    if let Some(t) = title {
        col.push(LNode::kern(sep + padt[2]));
        col.push(placed(t, lr + sep + padt[0], f.c_title));
        col.push(LNode::kern(padt[3] + sep + trule));
    }
    col.push(LNode::kern(sep + pad[2]));
    col.push(placed(upper, lr + sep + pad[0], f.c_text));
    col.push(LNode::kern(pad[3] + sep + br));
    let mut colbox = vbox_nat(col);
    colbox.width = width;
    colbox.height = height;
    colbox.depth = Scaled::ZERO;
    list.push(colbox.into_vlist());
    BoxNode {
        width,
        height,
        depth: Scaled::ZERO,
        list,
        ..BoxNode::default()
    }
}

/// A filled path whatsit (SPEC §6.1).
fn fill(color: Color, segments: Vec<PathSeg>) -> LNode {
    LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(FillPath {
        color,
        even_odd: false,
        segments,
    }))))
}

/// pgf's rectangle path `(a) -- (a.x, b.y) -- b -- (b.x, a.y) -- cycle` with its corners
/// NW, NE, SW, SE rounded by \pgfsetcornersarced: each corner is cut `r` back along
/// both sides and joined by a Bézier curve with control points 0.5522847 of the way to
/// the corner.
pub(crate) fn rounded_rect(
    a: (Scaled, Scaled),
    b: (Scaled, Scaled),
    r: [Scaled; 4],
) -> Vec<PathSeg> {
    let k = |d: Scaled| Scaled((f64::from(d.0) * 0.552_284_7).round() as i32);
    let (x0, y0, x1, y1) = (a.0, a.1, b.0, b.1);
    let [nw, ne, sw, se] = r;
    let mut v = vec![PathSeg::MoveTo(x0, y0 + sw)];
    // a corner at c, coming in along `din` and leaving along `dout` (unit directions)
    let mut corner = |c: (Scaled, Scaled), din: (i32, i32), dout: (i32, i32), r: Scaled| {
        let p = |d: (i32, i32), s: Scaled| (c.0 + s.mul_int(d.0), c.1 + s.mul_int(d.1));
        let start = p((-din.0, -din.1), r);
        if r == Scaled::ZERO {
            v.push(PathSeg::LineTo(c.0, c.1));
            return;
        }
        let end = p(dout, r);
        v.push(PathSeg::LineTo(start.0, start.1));
        let c1 = (start.0 + k(c.0 - start.0), start.1 + k(c.1 - start.1));
        let c2 = (end.0 + k(c.0 - end.0), end.1 + k(c.1 - end.1));
        v.push(PathSeg::CurveTo([c1, c2, end]));
    };
    corner((x0, y1), (0, 1), (1, 0), nw);
    corner((x1, y1), (1, 0), (0, -1), ne);
    corner((x1, y0), (0, -1), (-1, 0), se);
    corner((x0, y0), (-1, 0), (0, 1), sw);
    v.push(PathSeg::Close);
    v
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
/// The font declarations of a `\DeclareCaptionFont` code: `\fontsize{a}{b}\selectfont`
/// and the size/shape/series commands (`\small`, `\itshape`, `\bfseries`).
fn declared_font(code: &str) -> Vec<FontDecl> {
    let mut out = Vec::new();
    let pt = |v: &str| -> Option<i32> {
        let v = v.trim();
        let v = if v.ends_with(|c: char| c.is_ascii_digit() || c == '.') {
            format!("{v}pt")
        } else {
            v.to_string()
        };
        Scaled::parse(&v).map(|s| s.0)
    };
    for cmd in code.split('\\').skip(1) {
        let n = cmd
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(cmd.len());
        let (name, rest) = cmd.split_at(n);
        if name == "fontsize" {
            let g: Vec<&str> = rest
                .split(['{', '}'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if let (Some(a), Some(b)) =
                (g.first().and_then(|a| pt(a)), g.get(1).and_then(|b| pt(b)))
            {
                out.push(FontDecl::Exact { size: a, skip: b });
            }
            continue;
        }
        let short = match name {
            "itshape" => "it",
            "slshape" => "sl",
            "scshape" => "sc",
            "upshape" => "up",
            "bfseries" => "bf",
            "mdseries" => "md",
            "sffamily" => "sf",
            "ttfamily" => "tt",
            "rmfamily" => "rm",
            n => n,
        };
        if let Some(d) = caption_font(short) {
            out.push(d);
        }
    }
    out
}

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
