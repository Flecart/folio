//! beamer slides (SPEC §5.10, ADR-0014): one slide is one page.
//!
//! A slide's body is set at the frame's text width in a `\vbox to` the frame text height
//! with beamer's `t`/`c`/`b` skips, under the frame title; the headline, footline,
//! sidebars and background are boxes of their templates' material placed at paper
//! positions. The page box is the whole paper and goes through the ordinary page builder
//! as one page. Covered material (`\pause`, `\uncover`) is bracketed by
//! [`PageMarker::Cover`] markers; a pass over the finished page box hides it
//! ([`hide_covered`]). The navigation inserts (`Nav`) are set here at layout from the
//! whole document; the sidebar's vertical navigation builds beamer's entry boxes
//! (`sidebar_entry`).

use super::inline::HItem;
use super::{vbox_nat, Ctx, CtxKind, Engine, PageMarker, VItem};
use crate::packages::beamer::{BNode, ColorBox, Cover, Mark, Nav, NavSection, Shape, Slide, Toc};
use crate::tree::{FontDecl, Node, ParDecl, Size};
use folio_layout::{
    hpack, vpack, BoxNode, Color, ColorOp, FillPath, Glue, Node as LNode, NodeList, Order,
    PackSpec, PathSeg, Scaled, Whatsit,
};
use std::sync::Arc;

fn fill_glue(order: Order, amount: i32) -> Glue {
    Glue {
        stretch: Scaled(amount),
        stretch_order: order,
        ..Glue::ZERO
    }
}

/// `\vss`.
fn vss() -> Glue {
    Glue {
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        shrink: Scaled::pt(1),
        shrink_order: Order::Fil,
        ..Glue::ZERO
    }
}

fn fill(color: Color, segments: Vec<PathSeg>) -> LNode {
    LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(FillPath {
        color,
        even_odd: false,
        segments,
    }))))
}

/// A rectangle from `(x0, y0)` to `(x1, y1)` (y upwards, relative to the current point).
fn rect(x0: Scaled, y0: Scaled, x1: Scaled, y1: Scaled) -> Vec<PathSeg> {
    vec![
        PathSeg::MoveTo(x0, y0),
        PathSeg::LineTo(x1, y0),
        PathSeg::LineTo(x1, y1),
        PathSeg::LineTo(x0, y1),
        PathSeg::Close,
    ]
}

/// A circle of radius `r` around `(cx, cy)` (four Bézier quarters).
fn circle(cx: Scaled, cy: Scaled, r: Scaled) -> Vec<PathSeg> {
    let k = Scaled((f64::from(r.0) * 0.552_284_7).round() as i32);
    vec![
        PathSeg::MoveTo(cx + r, cy),
        PathSeg::CurveTo([(cx + r, cy + k), (cx + k, cy + r), (cx, cy + r)]),
        PathSeg::CurveTo([(cx - k, cy + r), (cx - r, cy + k), (cx - r, cy)]),
        PathSeg::CurveTo([(cx - r, cy - k), (cx - k, cy - r), (cx, cy - r)]),
        PathSeg::CurveTo([(cx + k, cy - r), (cx + r, cy - k), (cx + r, cy)]),
        PathSeg::Close,
    ]
}

/// `c` mixed with white: `pct` percent of `c` (xcolor's `c!pct!white`).
fn mix_white(c: Color, pct: i32) -> Color {
    let m = |v: u32| -> u32 {
        let v = i64::from(v);
        let w = 65_536i64;
        u32::try_from((v * i64::from(pct) + w * i64::from(100 - pct)) / 100).unwrap_or(65_536)
    };
    match c {
        Color::Gray(g) => Color::Gray(m(g)),
        Color::Rgb(r, g, b) => Color::Rgb(m(r), m(g), m(b)),
        Color::Cmyk(cc, mm, y, k) => {
            let s = |v: u32| u32::try_from(i64::from(v) * i64::from(pct) / 100).unwrap_or(0);
            Color::Cmyk(s(cc), s(mm), s(y), s(k))
        }
    }
}

/// A box of zero height and depth whose material hangs below its reference point
/// (`\vbox to0pt{..\vss}`).
fn overlay(list: NodeList, width: Scaled) -> LNode {
    let mut l = list;
    l.push(LNode::glue(vss()));
    let mut b = vpack(
        l,
        PackSpec::Exactly(Scaled::ZERO),
        Scaled::MAX_DIMEN,
        &super::quiet(),
    )
    .node;
    b.width = width;
    b.height = Scaled::ZERO;
    b.depth = Scaled::ZERO;
    b.into_vlist()
}

impl Engine<'_> {
    /// A beamer node (SPEC §5.10).
    pub(crate) fn beamer_node(&mut self, n: &BNode) {
        match n {
            BNode::Slide(s) => self.slide(s),
            BNode::Cover(c) => {
                let m = self.marker(PageMarker::Cover(*c));
                if let Some(p) = self.cur_par() {
                    p.items.push(HItem::Node(m));
                } else {
                    self.vpush(m);
                }
            }
            BNode::Toc(t) => self.beamer_toc(t),
            BNode::ColorBox(b) => self.beamer_colorbox(b),
            BNode::Mark(m) => self.beamer_mark(m),
            BNode::Nav(n) => self.beamer_nav(n),
            BNode::NoInterline => {
                self.par_end();
                self.set_ctx_prev_depth(None);
            }
        }
    }

    /// The vertical list of `nodes` at `width` from an empty box (`\vbox{}`: the first
    /// baseline is `\baselineskip` below the top).
    fn beamer_vlist(&mut self, nodes: &[Node], width: Scaled, strut_top: bool) -> NodeList {
        let mut c = Ctx::new(CtxKind::VBox, width, Scaled::ZERO);
        if strut_top {
            c.v.prev_depth = Some(Scaled::ZERO);
        }
        self.ctx.push(c);
        self.push_state();
        self.nodes(nodes);
        self.par_end();
        self.pop_state();
        let c = self.ctx.pop();
        c.map(|c| {
            c.v.items
                .into_iter()
                .filter_map(|i| match i {
                    VItem::N(n) => Some(n),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// The template material `nodes` as a box of `width` (head and foot lines).
    fn beamer_line(&mut self, nodes: &[Node], width: Scaled, el: &str) -> Option<BoxNode> {
        if nodes.is_empty() {
            return None;
        }
        self.push_state();
        self.st_mut().align = ParDecl::RaggedRight;
        // \beamer@typesetheadorfoot: `\textwidth=\paperwidth\hsize=\textwidth`
        for k in ["textwidth", "hsize", "linewidth"] {
            self.st_mut().lengths.insert(k.into(), Glue::fixed(width));
        }
        // beamer sets a head or foot line in its font (`\tiny` by default)
        let font: Vec<Node> = self
            .doc
            .settings
            .beamer
            .as_deref()
            .map(|b| b.font(el).iter().copied().map(Node::Font).collect())
            .unwrap_or_default();
        let mut all = font;
        all.extend(nodes.iter().cloned());
        let l = self.beamer_vlist(&all, width, false);
        self.pop_state();
        if l.iter()
            .all(|n| matches!(n, LNode::Glue(_) | LNode::Penalty(_)))
        {
            return None;
        }
        let mut b = vbox_nat(l);
        b.width = width;
        // the box's height is all of it (TeX's \ht+\dp of the head line)
        b.height += b.depth;
        b.depth = Scaled::ZERO;
        Some(b)
    }

    /// One slide: one page, or with `allowframebreaks` as many pages as its body needs
    /// (SPEC §5.10.1).
    fn slide(&mut self, s: &Slide) {
        self.par_end();
        if !s.breaks {
            self.beamer_cont = None;
            self.slide_page(s, None);
            return;
        }
        self.beamer_cont = Some(1);
        let chunks = self.slide_chunks(s);
        if chunks.len() <= 1 {
            self.beamer_cont = None;
            self.slide_page(s, None);
        } else {
            for (k, c) in chunks.into_iter().enumerate() {
                self.beamer_cont = u32::try_from(k + 1).ok();
                self.slide_page(s, Some(c));
            }
        }
        self.beamer_cont = None;
    }

    /// The body of a breakable frame cut into pages of the frame's text height.
    fn slide_chunks(&mut self, s: &Slide) -> Vec<NodeList> {
        let Some(bd) = self.doc.settings.beamer.as_deref() else {
            return Vec::new();
        };
        let (pw, ph) = bd.paper;
        let g = s.geom;
        let frame_w = pw - g.side_left - g.side_right;
        let tw = frame_w - g.left - g.right;
        self.slide_state(s, pw, ph, frame_w, tw);
        let hh = self
            .beamer_line(&s.head, pw, "headline")
            .map_or(Scaled::ZERO, |b| b.height);
        let fh = self
            .beamer_line(&s.foot, pw, "footline")
            .map_or(Scaled::ZERO, |b| b.height);
        let th = if s.title.is_empty() {
            Scaled::ZERO
        } else {
            let l = self.beamer_vlist(&s.title, tw, true);
            let b = vbox_nat(l);
            b.height + b.depth + self.dimen_of("0.25em")
        };
        let avail = ph - hh - fh - Scaled::pt(4) - th - self.dimen_of("0.2cm");
        let list = self.beamer_vlist(&s.body, tw, true);
        self.pop_state();
        let mut chunks: Vec<NodeList> = vec![Vec::new()];
        let mut h = Scaled::ZERO;
        for n in list {
            let size = match &n {
                LNode::HList(b) | LNode::VList(b) => b.height + b.depth,
                LNode::Glue(gl) => gl.spec.width,
                LNode::Kern(k) => k.width,
                _ => Scaled::ZERO,
            };
            let boxy = matches!(n, LNode::HList(_) | LNode::VList(_));
            let cur = chunks.last().map_or(0, Vec::len);
            if boxy && h + size > avail && cur > 0 {
                chunks.push(Vec::new());
                h = Scaled::ZERO;
            }
            let fresh = chunks.last().is_some_and(Vec::is_empty);
            if fresh && matches!(n, LNode::Glue(_) | LNode::Kern(_) | LNode::Penalty(_)) {
                continue;
            }
            h += size;
            if let Some(c) = chunks.last_mut() {
                c.push(n);
            }
        }
        chunks
    }

    /// The state a slide is set in: the frame's lengths, the sans family, ragged right.
    fn slide_state(&mut self, s: &Slide, pw: Scaled, ph: Scaled, frame_w: Scaled, tw: Scaled) {
        let g = s.geom;
        self.push_state();
        for (k, v) in [
            ("textwidth", tw),
            ("linewidth", tw),
            ("hsize", tw),
            ("columnwidth", tw),
            ("paperwidth", pw),
            ("paperheight", ph),
            ("beamer@framewidth", frame_w),
            ("beamer@leftmargin", g.left),
            ("beamer@rightmargin", g.right),
            ("beamer@sidebarwidth", g.side_left),
        ] {
            self.st_mut().lengths.insert(k.into(), Glue::fixed(v));
        }
        let serif = self.doc.settings.names.contains_key("@beamer@serif");
        if !serif {
            self.font_decl(FontDecl::Family(crate::tree::Family::Sans));
        }
        self.st_mut().align = ParDecl::RaggedRight;
        self.beamer_slide = Some((s.nav.0, s.nav.1, s.frame));
    }

    /// One page of a slide (`chunk`: the body part of a broken frame, already set).
    #[allow(clippy::too_many_lines)]
    fn slide_page(&mut self, s: &Slide, chunk: Option<NodeList>) {
        let Some(bd) = self.doc.settings.beamer.as_deref() else {
            return;
        };
        let (pw, ph) = bd.paper;
        let g = s.geom;
        let frame_w = pw - g.side_left - g.side_right;
        let tw = frame_w - g.left - g.right;
        self.slide_state(s, pw, ph, frame_w, tw);
        let head = if s.plain {
            None
        } else {
            self.beamer_line(&s.head, pw, "headline")
        };
        let foot = if s.plain {
            None
        } else {
            self.beamer_line(&s.foot, pw, "footline")
        };
        let hh = head.as_ref().map_or(Scaled::ZERO, |b| b.height);
        let fh = foot.as_ref().map_or(Scaled::ZERO, |b| b.height);
        // \textheight = \paperheight - head - (foot + 4pt) (beamer's \beamer@calculateheadfoot)
        let text_h = if s.plain {
            ph
        } else {
            ph - hh - fh - Scaled::pt(4)
        };
        // the frame title box: \vbox{\vbox{}{\parskip0pt template \vskip0.25em}}
        let mut frame: NodeList = Vec::new();
        if !s.title.is_empty() {
            self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
            // after `\vbox{}`: the title box gets interline glue (\lineskip when taller);
            // it is part of the frame box, at \textwidth after the left margin
            let mut l = self.beamer_vlist(&s.title, tw, true);
            let em = self.dimen_of("0.25em");
            l.push(LNode::kern(em));
            let mut b = vbox_nat(l);
            b.height += b.depth;
            b.depth = Scaled::ZERO;
            b.width = tw;
            b.shift = g.left;
            frame.push(b.into_vlist());
        }
        // the body: \vskip-\parskip\vbox{} then the material, at \textwidth
        // \unvbox: the body's own \vfill glue takes part in the frame's
        let mut body_list = match chunk {
            Some(c) => c,
            None => self.beamer_vlist(&s.body, tw, true),
        };
        for n in &mut body_list {
            if let LNode::HList(b) | LNode::VList(b) = n {
                Arc::make_mut(b).shift += g.left;
            }
        }
        let (top, bottom) = match s.valign {
            't' => (
                Glue {
                    width: self.dimen_of("0.2cm"),
                    ..fill_glue(Order::Normal, 0)
                },
                fill_glue(Order::Fill, 65_536),
            ),
            'b' => (fill_glue(Order::Fill, 65_536), Glue::ZERO),
            's' => (Glue::ZERO, fill_glue(Order::Fill, 65)),
            _ => (
                fill_glue(Order::Fill, 65_536),
                fill_glue(Order::Fill, 98_304),
            ),
        };
        frame.push(LNode::glue(top));
        frame.extend(body_list);
        frame.push(LNode::glue(bottom));
        let mut fbox = vpack(
            frame,
            PackSpec::Exactly(text_h),
            Scaled::MAX_DIMEN,
            &super::quiet(),
        )
        .node;
        fbox.width = frame_w;
        fbox.shift = g.side_left;
        // the page
        let mut page: NodeList = Vec::new();
        let canvas = s.canvas.filter(|c| *c != Color::Gray(65_536));
        if let Some(c) = canvas {
            page.push(fill(c, rect(Scaled::ZERO, -ph, pw, Scaled::ZERO)));
        }
        if !s.background.is_empty() {
            let l = self.beamer_vlist(&s.background, pw, false);
            page.push(overlay(l, pw));
        }
        if !s.plain {
            for (side, nodes, x) in [
                ("sidebar left", &s.side_left, Scaled::ZERO),
                ("sidebar right", &s.side_right, pw - g.side_right),
            ] {
                let w = if x == Scaled::ZERO {
                    g.side_left
                } else {
                    g.side_right
                };
                let (_, bg) = bd.color(side);
                let mut l = vec![LNode::kern(hh)];
                if w > Scaled::ZERO {
                    if let Some(c) = bg {
                        l.push(fill(c, rect(Scaled::ZERO, -(ph - hh), w, Scaled::ZERO)));
                    }
                }
                if !nodes.is_empty() && w > Scaled::ZERO {
                    // the template in the sidebar's font (`\usebeamerfont{sidebar right}`)
                    self.push_state();
                    for d in bd.font(side) {
                        self.font_decl(*d);
                    }
                    let mut sb = self.beamer_vlist(nodes, w, false);
                    self.pop_state();
                    // `\vbox to\sidebarheight{template \vfil}`: its `\vfill` reaches the
                    // bottom of the page
                    sb.push(LNode::glue(fill_glue(Order::Fil, 65_536)));
                    let mut b = vpack(
                        sb,
                        PackSpec::Exactly(ph - hh),
                        Scaled::MAX_DIMEN,
                        &super::quiet(),
                    )
                    .node;
                    b.width = w;
                    l.push(b.into_vlist());
                }
                if l.len() > 1 {
                    let mut o = overlay(l, w);
                    if let LNode::VList(b) = &mut o {
                        Arc::make_mut(b).shift = x;
                    }
                    page.push(o);
                }
            }
        }
        if let Some(h) = head {
            page.push(h.into_vlist());
        }
        page.push(fbox.into_vlist());
        let used = hh + text_h;
        if let Some(f) = foot {
            page.push(LNode::kern(ph - used - fh));
            page.push(f.into_vlist());
        }
        self.pop_state();
        let mut pb = vpack(
            page,
            PackSpec::Exactly(ph),
            Scaled::MAX_DIMEN,
            &super::quiet(),
        )
        .node;
        pb.width = pw;
        pb.depth = Scaled::ZERO;
        hide_covered(&mut pb.list, self, &mut CoverState::default());
        self.vpush(pb.into_vlist());
        self.vitem(VItem::Clear(0));
    }

    /// A `beamercolorbox` (SPEC §5.10.4).
    fn beamer_colorbox(&mut self, b: &ColorBox) {
        let wd = match &b.wd {
            Some(w) => self.dimen_of(&w.0),
            None => self.register("textwidth").map_or(Scaled::ZERO, |g| g.width),
        };
        let natural = b.align == 'n';
        let sep = self.dimen_of(&b.sep.0);
        let colsep = if b.bg.is_some() {
            self.dimen_of(&b.colsep.0)
        } else {
            Scaled::ZERO
        };
        let ls = self.dimen_of(&b.skips.0 .0);
        let rs = self.dimen_of(&b.skips.1 .0);
        let ext = self.dimen_of(&b.ext.0);
        let pad = [self.dimen_of(&b.pad[0].0), self.dimen_of(&b.pad[1].0)];
        let mut nodes: Vec<Node> = vec![Node::Par(match b.align {
            'c' => ParDecl::Centering,
            'r' => ParDecl::RaggedLeft,
            _ => ParDecl::RaggedRight,
        })];
        if let Some(f) = b.fg {
            nodes.push(Node::Color(crate::tree::ColorDecl::Text(f)));
        }
        nodes.extend(b.body.iter().cloned());
        let inner_w = (wd - sep.mul_int(2) - ls - rs - colsep.mul_int(2)).max(Scaled::ZERO);
        let mut bx = if natural {
            let mut h = self.hbox_of(&nodes);
            let pad = sep;
            h.shift = Scaled::ZERO;
            let w = h.width + pad.mul_int(2);
            let hh = h.height + pad;
            let dd = h.depth + pad;
            let mut l = vec![LNode::kern(pad), h.into_hlist(), LNode::kern(pad)];
            let _ = &mut l;
            let mut o = hpack(l, PackSpec::Natural, &super::quiet()).node;
            o.width = w;
            o.height = hh;
            o.depth = dd;
            o
        } else {
            // \@arrayparboxrestore: no indentation, no \parskip
            self.push_state();
            self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
            self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
            let list = self.beamer_vlist(&nodes, inner_w, b.vbox_top);
            self.pop_state();
            let mut v: NodeList = Vec::new();
            let top = sep + colsep + pad[0];
            if top != Scaled::ZERO {
                v.push(LNode::kern(top));
            }
            let mut inner = vbox_nat(list);
            inner.width = inner_w;
            inner.shift = sep + ls + colsep;
            v.push(inner.into_vlist());
            let bot = sep + colsep + pad[1];
            if bot != Scaled::ZERO {
                v.push(LNode::kern(bot));
            }
            let mut o = vbox_nat(v);
            o.width = wd;
            o
        };
        if let Some(h) = &b.ht {
            bx.height = self.dimen_of(&h.0);
        }
        if let Some(d) = &b.dp {
            bx.depth = self.dimen_of(&d.0);
        }
        let (w, h, d) = (bx.width, bx.height, bx.depth);
        let mut row: NodeList = Vec::new();
        if let Some(bg) = b.bg {
            if b.shadow {
                // a soft shadow below and right: two grey layers
                let off = Scaled::pt(2);
                for (g, o) in [(58_000, off), (50_000, Scaled(off.0 / 2))] {
                    row.push(fill(
                        Color::Gray(g),
                        rect(-ext + o, -d - o, w + ext + o, h - o),
                    ));
                }
            }
            match b.shade {
                Some(to) => {
                    // horizontal shading in strips
                    let n = 24;
                    for k in 0..n {
                        let x0 = w.xn_over_d(k, n);
                        let x1 = w.xn_over_d(k + 1, n) + Scaled(1);
                        let c = mix(bg, to, k * 100 / (n - 1));
                        row.push(fill(c, rect(x0, -d, x1, h)));
                    }
                }
                None if b.round[0] || b.round[1] => {
                    let r = Scaled::parse("4bp").unwrap_or_default();
                    row.push(fill(bg, rounded(-ext, -d, w + ext, h, r, b.round)));
                }
                None => row.push(fill(bg, rect(-ext, -d, w + ext, h))),
            }
        }
        row.push(bx.into_vlist());
        let mut hb = hpack(row, PackSpec::Natural, &super::quiet()).node;
        hb.width = w;
        hb.height = h;
        hb.depth = d;
        // a box wider than \textwidth: `\hbox to\textwidth{\hskip0pt minus\beamer@leftmargin
        // box \hskip0pt minus\beamer@rightmargin}` (rounded: `\hss box \hss`), so a
        // frame-wide title bar reaches into the margins (beamerbasecolor.sty)
        let tw = self.register("textwidth").map_or(w, |g| g.width);
        if w > tw {
            let over = w - tw;
            let left = if b.round[0] || b.round[1] {
                over.div_int(2)
            } else {
                let lm = self
                    .register("beamer@leftmargin")
                    .map_or(Scaled::ZERO, |g| g.width);
                let rm = self
                    .register("beamer@rightmargin")
                    .map_or(Scaled::ZERO, |g| g.width);
                let shrink = lm + rm;
                if shrink > Scaled::ZERO {
                    over.min(shrink).xn_over_d(lm.0, shrink.0)
                } else {
                    Scaled::ZERO
                }
            };
            let l = vec![LNode::kern(-left), hb.into_hlist()];
            hb = hpack(l, PackSpec::Natural, &super::quiet()).node;
            hb.width = tw;
            hb.height = h;
            hb.depth = d;
        }
        if self.cur_par().is_some() || self.in_hbox() {
            self.push_node(hb.into_hlist());
        } else {
            let bs = self.baselineskip();
            self.append_box(hb, bs);
        }
    }

    /// An item mark: circle, ball or square, with an optional number (SPEC §5.10.3).
    fn beamer_mark(&mut self, m: &Mark) {
        let sz = m.size;
        let r = Scaled(sz.0 / 2);
        let y0 = m.raise;
        let mut row: NodeList = Vec::new();
        match m.shape {
            Shape::Circle => row.push(fill(m.color, circle(r, y0 + r, r))),
            Shape::Ball => {
                row.push(fill(m.color, circle(r, y0 + r, r)));
                let hl = mix_white(m.color, 45);
                let r2 = Scaled(r.0 * 2 / 5);
                row.push(fill(
                    hl,
                    circle(r - Scaled(r.0 / 3), y0 + r + Scaled(r.0 / 3), r2),
                ));
            }
            Shape::Square => row.push(fill(m.color, rect(Scaled::ZERO, y0, sz, y0 + sz))),
        }
        if m.text.is_empty() {
            row.push(LNode::kern(sz));
        } else {
            self.push_state();
            let mut t = vec![Node::Color(crate::tree::ColorDecl::Text(Color::Gray(
                65_536,
            )))];
            t.extend(m.text.iter().cloned());
            let tb = self.hbox_of(&t);
            self.pop_state();
            let dx = Scaled((sz.0 - tb.width.0) / 2);
            let mut tb = tb;
            // centred on the shape's centre
            let cy = y0 + r;
            tb.shift = -(cy - Scaled((tb.height.0 - tb.depth.0) / 2));
            row.push(LNode::kern(dx));
            let tw = tb.width;
            row.push(tb.into_hlist());
            row.push(LNode::kern(sz - dx - tw));
        }
        let mut b = hpack(row, PackSpec::Natural, &super::quiet()).node;
        b.width = sz;
        b.height = (y0 + sz).max(Scaled::ZERO);
        b.depth = (-y0).max(Scaled::ZERO);
        self.push_node(b.into_hlist());
    }

    /// `\tableofcontents` in a frame (SPEC §5.10.3).
    fn beamer_toc(&mut self, t: &Toc) {
        let Some(bd) = self.doc.settings.beamer.as_deref() else {
            return;
        };
        let style = bd.toc_style;
        let secs: Vec<(usize, NavSection)> = bd
            .sections
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, s)| s.in_toc)
            .collect();
        let (sec_fg, _) = bd.color("section in toc");
        let (sub_fg, _) = bd.color("subsection in toc");
        let (proj_fg, proj_bg) = bd.color("item projected");
        let sec_font = bd.font("section in toc").to_vec();
        let sub_font = bd.font("subsection in toc").to_vec();
        let shade = |c: Option<Color>| c.map(|c| mix_white(c, 20)).or(Some(Color::Gray(52_429)));
        let mut nodes: Vec<Node> = Vec::new();
        let mut first = true;
        let mut shown = 0usize;
        let mut covered_open = false;
        for (i, s) in &secs {
            let n = usize::try_from(s.number).unwrap_or(0);
            if let Some((a, b)) = t.sections {
                if n < a || n > b {
                    continue;
                }
            }
            if t.first.is_some_and(|f| n < f) {
                continue;
            }
            let current = t.current.0 == Some(*i);
            let shaded = t.shade_other_sections && !current;
            let hidden = t.reveal.is_some_and(|r| shown >= r);
            shown += 1;
            if hidden {
                nodes.push(Node::Beamer(Box::new(BNode::Cover(Some(Cover::Invisible)))));
                covered_open = true;
            }
            if covered_open {
                nodes.push(Node::Beamer(Box::new(BNode::Cover(None))));
                covered_open = false;
            }
            if !first {
                nodes.push(Node::VFill);
            }
            first = false;
            let mut line: Vec<Node> = vec![Node::NoIndent];
            line.extend(sec_font.iter().copied().map(Node::Font));
            let fg = if shaded { shade(sec_fg) } else { sec_fg };
            match style {
                crate::packages::beamer::themes::TocStyle::Default => {}
                crate::packages::beamer::themes::TocStyle::Numbered => {
                    line.push(Node::Text(format!("{} ", s.number)));
                }
                st => {
                    let shape = match st {
                        crate::packages::beamer::themes::TocStyle::Ball => Shape::Ball,
                        crate::packages::beamer::themes::TocStyle::Circle => Shape::Circle,
                        _ => Shape::Square,
                    };
                    let col = proj_bg.or(fg).unwrap_or(Color::BLACK);
                    let col = if shaded { mix_white(col, 20) } else { col };
                    line.push(Node::Beamer(Box::new(BNode::Mark(Mark {
                        shape,
                        size: Scaled::parse("12pt").unwrap_or_default(),
                        raise: Scaled::parse("-3.5pt").unwrap_or_default(),
                        color: col,
                        text: vec![
                            Node::Font(FontDecl::Size(Size::Tiny)),
                            Node::Text(s.number.to_string()),
                        ],
                    }))));
                    let _ = proj_fg;
                    line.push(Node::Kern(crate::tree::LengthExpr("0.5em".into())));
                }
            }
            if let Some(c) = fg {
                line.push(Node::Color(crate::tree::ColorDecl::Text(c)));
            }
            line.extend(s.title.iter().cloned());
            nodes.push(Node::Group(line));
            nodes.push(Node::ParBreak);
            let hide = t.hide_all_subsections || (t.hide_other_subsections && !current);
            if hide {
                continue;
            }
            for (k, sub) in s.subsections.iter().enumerate().filter(|(_, x)| x.in_toc) {
                let cur_sub = current && t.current.1 == Some(k);
                let shaded = shaded || (t.shade_other_subsections && current && !cur_sub);
                nodes.push(Node::VSkip {
                    len: crate::tree::LengthExpr("0.5em".into()),
                    add: false,
                });
                let mut line: Vec<Node> = vec![
                    Node::NoIndent,
                    Node::SetLength {
                        name: "leftskip".into(),
                        value: crate::tree::LengthExpr("1.5em".into()),
                        add: false,
                    },
                ];
                line.push(Node::HSpace {
                    len: crate::tree::LengthExpr("1.5em".into()),
                    star: true,
                });
                line.push(Node::Font(FontDecl::Size(Size::Small)));
                line.extend(sub_font.iter().copied().map(Node::Font));
                let fg = if shaded {
                    shade(sub_fg.or(Some(Color::BLACK)))
                } else {
                    sub_fg
                };
                if !matches!(
                    style,
                    crate::packages::beamer::themes::TocStyle::Default
                        | crate::packages::beamer::themes::TocStyle::Numbered
                ) {
                    let col = proj_bg.or(sec_fg).unwrap_or(Color::BLACK);
                    let col = if shaded { mix_white(col, 20) } else { col };
                    let shape = match style {
                        crate::packages::beamer::themes::TocStyle::Ball => Shape::Ball,
                        crate::packages::beamer::themes::TocStyle::Circle => Shape::Circle,
                        _ => Shape::Square,
                    };
                    line.push(Node::Beamer(Box::new(BNode::Mark(Mark {
                        shape,
                        size: Scaled::parse("4pt").unwrap_or_default(),
                        raise: Scaled::parse("1pt").unwrap_or_default(),
                        color: col,
                        text: Vec::new(),
                    }))));
                    line.push(Node::Kern(crate::tree::LengthExpr("0.5em".into())));
                }
                if let Some(c) = fg {
                    line.push(Node::Color(crate::tree::ColorDecl::Text(c)));
                }
                line.extend(sub.title.iter().cloned());
                nodes.push(Node::Group(line));
                nodes.push(Node::ParBreak);
            }
        }
        if covered_open {
            nodes.push(Node::Beamer(Box::new(BNode::Cover(None))));
        }
        self.par_end();
        self.nodes(&[Node::Group(nodes)]);
    }

    /// Navigation inserts (SPEC §5.10.5).
    #[allow(clippy::too_many_lines)]
    fn beamer_nav(&mut self, n: &Nav) {
        let Some(bd) = self.doc.settings.beamer.as_deref() else {
            return;
        };
        let secs = bd.sections.clone();
        let total = bd.total_frames;
        let cur = self.beamer_cur_nav();
        let shaded = |c: Option<Color>| c.map(|c| mix_white(c, 50));
        match n {
            Nav::TotalFrames => {
                let t = total.to_string();
                self.text(&t);
            }
            Nav::Continuation => {
                if let Some(k) = self.beamer_cont {
                    let t = format!(" {}", crate::counters::roman(i64::from(k)).to_uppercase());
                    self.text(&t);
                }
            }
            Nav::SectionsHorizontal {
                width,
                fill_left,
                fill_right,
            }
            | Nav::SubsectionsHorizontal {
                width,
                fill_left,
                fill_right,
            } => {
                let w = self.dimen_of(&width.0);
                let subs = matches!(n, Nav::SubsectionsHorizontal { .. });
                let (fg, _) = bd.color(if subs {
                    "subsection in head/foot"
                } else {
                    "section in head/foot"
                });
                let mut v: Vec<Node> = Vec::new();
                if *fill_left {
                    v.push(Node::HFill(2));
                }
                let names: Vec<(bool, Vec<Node>)> = if subs {
                    cur.0
                        .and_then(|i| secs.get(i))
                        .map(|s| {
                            s.subsections
                                .iter()
                                .enumerate()
                                .map(|(k, x)| (Some(k) == cur.1, x.title.clone()))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    secs.iter()
                        .enumerate()
                        .map(|(k, x)| (Some(k) == cur.0, x.title.clone()))
                        .collect()
                };
                for (on, t) in names {
                    v.push(Node::HSpace {
                        len: crate::tree::LengthExpr("1.875ex".into()),
                        star: true,
                    });
                    let c = if on { fg } else { shaded(fg) };
                    let mut g = Vec::new();
                    if let Some(c) = c {
                        g.push(Node::Color(crate::tree::ColorDecl::Text(c)));
                    }
                    g.extend(t);
                    v.push(Node::Group(g));
                }
                if *fill_right {
                    v.push(Node::HFill(2));
                }
                let b = self.hbox_of(&v);
                let mut hb = hpack(b.list, PackSpec::Exactly(w), &super::quiet()).node;
                hb.height = b.height;
                hb.depth = b.depth;
                self.push_node(hb.into_hlist());
            }
            Nav::Sections(width) | Nav::Subsections(width) => {
                // stacked names, right-aligned sections and left-aligned subsections,
                // in a box 2.4375ex per line of the longest list plus 1.825ex high
                let w = self.dimen_of(&width.0);
                let subs = matches!(n, Nav::Subsections(_));
                let lines = secs
                    .iter()
                    .map(|s| s.subsections.len())
                    .max()
                    .unwrap_or(0)
                    .max(secs.len());
                if lines == 0 {
                    return;
                }
                let ex = self.dimen_of("1ex");
                let per = ex.xn_over_d(24_375, 10_000);
                let height =
                    per.mul_int(i32::try_from(lines).unwrap_or(1)) + ex.xn_over_d(1825, 1000);
                let (fg, _) = bd.color(if subs {
                    "subsection in head/foot"
                } else {
                    "section in head/foot"
                });
                let names: Vec<(bool, Vec<Node>)> = if subs {
                    cur.0
                        .and_then(|i| secs.get(i))
                        .map(|s| {
                            s.subsections
                                .iter()
                                .enumerate()
                                .map(|(k, x)| (Some(k) == cur.1, x.title.clone()))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    secs.iter()
                        .enumerate()
                        .map(|(k, x)| (Some(k) == cur.0, x.title.clone()))
                        .collect()
                };
                let mut list: NodeList = vec![LNode::glue(fill_glue(Order::Fil, 65_536))];
                let pad = self.dimen_of("1.875ex");
                for (on, t) in names {
                    let mut g = Vec::new();
                    let c = if on { fg } else { shaded(fg) };
                    if let Some(c) = c {
                        g.push(Node::Color(crate::tree::ColorDecl::Text(c)));
                    }
                    g.extend(t);
                    let b = self.hbox_of(&g);
                    let inner = if subs {
                        vec![
                            LNode::kern(pad),
                            b.into_hlist(),
                            LNode::glue(fill_glue(Order::Fil, 65_536)),
                        ]
                    } else {
                        vec![
                            LNode::glue(fill_glue(Order::Fil, 65_536)),
                            b.into_hlist(),
                            LNode::kern(pad),
                        ]
                    };
                    let mut line = hpack(inner, PackSpec::Exactly(w), &super::quiet()).node;
                    line.height = line.height.max(per.xn_over_d(7, 10));
                    line.depth = line.depth.max(per.xn_over_d(3, 10));
                    list.push(line.into_hlist());
                }
                list.push(LNode::glue(fill_glue(Order::Fil, 65_536)));
                let mut b = vpack(
                    list,
                    PackSpec::Exactly(height),
                    Scaled::MAX_DIMEN,
                    &super::quiet(),
                )
                .node;
                b.width = w;
                self.push_node(b.into_vlist());
            }
            Nav::MiniFrames(width) => {
                // per section: its name over one dot per frame
                let w = self.dimen_of(&width.0);
                let (fg, _) = bd.color("section in head/foot");
                let (mfg, _) = bd.color("mini frame");
                let mfg = mfg.or(fg);
                let frame = self.beamer_cur_frame();
                let mut cols: Vec<Node> = vec![Node::HSpace {
                    len: crate::tree::LengthExpr("0.3cm".into()),
                    star: true,
                }];
                for (k, s) in secs.iter().enumerate() {
                    let on = Some(k) == cur.0;
                    let c = if on { fg } else { shaded(fg) };
                    let mut title = Vec::new();
                    if let Some(c) = c {
                        title.push(Node::Color(crate::tree::ColorDecl::Text(c)));
                    }
                    title.extend(s.title.iter().cloned());
                    let mut frames: Vec<u32> = s.frames.clone();
                    for sub in &s.subsections {
                        frames.extend(sub.frames.iter().copied());
                    }
                    let mut dots: Vec<Node> = Vec::new();
                    for f in frames {
                        let col = if Some(f) == frame {
                            mfg
                        } else if on {
                            mfg.map(|c| mix_white(c, 60))
                        } else {
                            mfg.map(|c| mix_white(c, 35))
                        };
                        dots.push(Node::Beamer(Box::new(BNode::Mark(Mark {
                            shape: Shape::Circle,
                            size: Scaled::parse("0.1cm").unwrap_or_default(),
                            raise: Scaled::ZERO,
                            color: col.unwrap_or(Color::BLACK),
                            text: Vec::new(),
                        }))));
                        dots.push(Node::Kern(crate::tree::LengthExpr("0.04cm".into())));
                    }
                    cols.push(Node::Box {
                        kind: crate::tree::BoxKind::VBox {
                            top: true,
                            to: None,
                        },
                        body: vec![
                            Node::NoIndent,
                            Node::Group(title),
                            Node::ParBreak,
                            Node::NoIndent,
                            Node::Group(dots),
                            Node::ParBreak,
                        ],
                    });
                    cols.push(Node::HSpace {
                        len: crate::tree::LengthExpr("1em".into()),
                        star: true,
                    });
                }
                let b = self.hbox_of(&cols);
                let mut hb = hpack(b.list, PackSpec::Exactly(w), &super::quiet()).node;
                hb.height = b.height;
                hb.depth = b.depth;
                self.push_node(hb.into_hlist());
            }
            Nav::Vertical(width) => {
                // beamer's \insertverticalnavigation (beamerbasenavigation.sty) with the
                // sidebar theme's entry templates: every section and subsection, each a
                // `beamercolorbox[wd=w, leftskip=3pt|5pt, rightskip=1ex plus1fil, vmode]`
                // holding `\vbox{} title\par \vbox{} \vskip-1.5ex`, in its font (over the
                // sidebar's), the current one in its colour (a tab with its bg), the others
                // shaded; a section entry is a `\vbox{\vskip1ex ..}`
                let w = self.dimen_of(&width.0);
                let sec_font: Vec<FontDecl> = bd.font("section in sidebar").to_vec();
                let sub_font: Vec<FontDecl> = bd.font("subsection in sidebar").to_vec();
                let col = |n: &str| bd.color(n);
                let (sfg, sbg) = col("section in sidebar");
                let (sfs, _) = col("section in sidebar shaded");
                let (bfg, bbg) = col("subsection in sidebar");
                let (bfs, _) = col("subsection in sidebar shaded");
                let (_, side_bg) = col("sidebar");
                let side_bg = side_bg.or(col("sidebar right").1).or(col("sidebar left").1);
                self.par_end();
                let mut v: NodeList = Vec::new();
                let mut prev_depth: Option<Scaled> = None;
                for (k, s) in secs.iter().enumerate() {
                    let on = Some(k) == cur.0 && cur.1.is_none();
                    let fg = if on { sfg } else { sfs.or(shaded(sfg)) };
                    let bg = if on {
                        sbg.filter(|b| Some(*b) != side_bg)
                    } else {
                        None
                    };
                    let ex = self.dimen_of("1ex");
                    let entry = self.sidebar_entry(&sec_font, "3pt", &s.head, w, fg, bg);
                    let mut b = vbox_nat(vec![LNode::kern(ex), entry.into_vlist()]);
                    b.width = w;
                    self.sidebar_push(&mut v, b, &mut prev_depth);
                    for (j, sub) in s.subsections.iter().enumerate() {
                        let son = Some(k) == cur.0 && cur.1 == Some(j);
                        let fg = if son { bfg } else { bfs.or(shaded(bfg)) };
                        let bg = if son {
                            bbg.filter(|b| Some(*b) != side_bg)
                        } else {
                            None
                        };
                        let b = self.sidebar_entry(&sub_font, "5pt", &sub.head, w, fg, bg);
                        self.sidebar_push(&mut v, b, &mut prev_depth);
                    }
                }
                let mut b = vbox_nat(v);
                b.width = w;
                self.vpush(b.into_vlist());
            }
        }
    }

    /// One entry of the vertical navigation: `\beamer@sidebarformat` (see above).
    fn sidebar_entry(
        &mut self,
        font: &[FontDecl],
        leftskip: &str,
        title: &[Node],
        w: Scaled,
        fg: Option<Color>,
        bg: Option<Color>,
    ) -> BoxNode {
        self.push_state();
        for d in font {
            self.font_decl(*d);
        }
        let set = |name: &str, value: &str| Node::SetLength {
            name: name.into(),
            value: crate::tree::LengthExpr(value.into()),
            add: false,
        };
        let mut nodes = vec![
            Node::Par(ParDecl::RaggedRight),
            set("leftskip", leftskip),
            set("rightskip", "1ex plus 1fil"),
        ];
        let mut t = Vec::new();
        if let Some(c) = fg {
            t.push(Node::Color(crate::tree::ColorDecl::Text(c)));
        }
        t.extend(title.iter().cloned());
        nodes.push(Node::Group(t));
        nodes.push(Node::ParBreak);
        let lines = self.vlist_in(&nodes, w, true);
        let bs = self.baselineskip().width;
        let ex = self.dimen_of("1.5ex");
        self.pop_state();
        // \vbox{} lines \vbox{}: each baseline \baselineskip below the one before
        let mut l: NodeList = Vec::new();
        let mut y = Scaled::ZERO;
        let mut prev = Scaled::ZERO;
        for n in lines {
            match &n {
                LNode::HList(h) => {
                    let g = (bs - prev - h.height).max(Scaled::pt(1));
                    l.push(LNode::kern(g));
                    y += g + h.height + h.depth;
                    prev = h.depth;
                    l.push(n);
                }
                LNode::Whatsit(_) => l.push(n),
                LNode::Glyph(_)
                | LNode::Ligature(_)
                | LNode::VList(_)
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
        let g = bs - prev;
        l.push(LNode::kern(g));
        l.push(LNode::kern(-ex));
        let total = y + g - ex;
        if let Some(c) = bg {
            l.insert(0, fill(c, rect(Scaled::ZERO, -total, w, Scaled::ZERO)));
        }
        let mut b = vbox_nat(l);
        b.width = w;
        b.height = total;
        b.depth = Scaled::ZERO;
        b
    }

    /// Appends an entry box of the vertical navigation as an `\hbox` in its vbox
    /// (interline glue at the sidebar font's `\baselineskip`, else `\lineskip`).
    fn sidebar_push(&mut self, v: &mut NodeList, b: BoxNode, prev: &mut Option<Scaled>) {
        if let Some(d) = *prev {
            let bs = self.baselineskip().width;
            let g = bs - d - b.height;
            v.push(LNode::kern(if g < Scaled::ZERO {
                Scaled::pt(1)
            } else {
                g
            }));
        }
        *prev = Some(b.depth);
        v.push(b.into_vlist());
    }

    /// The navigation position of the slide being set (from its markers in the doc).
    fn beamer_cur_nav(&self) -> (Option<usize>, Option<usize>) {
        self.beamer_slide.map_or((None, None), |(s, ss, _)| (s, ss))
    }

    fn beamer_cur_frame(&self) -> Option<u32> {
        self.beamer_slide.map(|(_, _, f)| f)
    }
}

fn mix(a: Color, b: Color, pct: i32) -> Color {
    let (ra, ga, ba) = rgb(a);
    let (rb, gb, bb) = rgb(b);
    let m = |x: i64, y: i64| {
        u32::try_from((x * (100 - i64::from(pct)) + y * i64::from(pct)) / 100).unwrap_or(0)
    };
    Color::Rgb(m(ra, rb), m(ga, gb), m(ba, bb))
}

fn rgb(c: Color) -> (i64, i64, i64) {
    match c {
        Color::Gray(g) => (i64::from(g), i64::from(g), i64::from(g)),
        Color::Rgb(r, g, b) => (i64::from(r), i64::from(g), i64::from(b)),
        Color::Cmyk(c, m, y, k) => {
            let f = |v: u32| {
                (65_536 - i64::from(v).min(65_536)) * (65_536 - i64::from(k).min(65_536)) / 65_536
            };
            (f(c), f(m), f(y))
        }
    }
}

fn rounded(
    x0: Scaled,
    y0: Scaled,
    x1: Scaled,
    y1: Scaled,
    r: Scaled,
    round: [bool; 2],
) -> Vec<PathSeg> {
    if !round[0] || !round[1] {
        // one rounded side: the other side's corners are square
        let mut v = rounded(x0, y0, x1, y1, r, [true; 2]);
        let (a, b) = if round[0] { (y0, y0 + r) } else { (y1 - r, y1) };
        v.extend(rect(x0, a, x1, b));
        return v;
    }
    let k = Scaled((f64::from(r.0) * 0.552_284_7).round() as i32);
    vec![
        PathSeg::MoveTo(x0 + r, y0),
        PathSeg::LineTo(x1 - r, y0),
        PathSeg::CurveTo([(x1 - r + k, y0), (x1, y0 + r - k), (x1, y0 + r)]),
        PathSeg::LineTo(x1, y1 - r),
        PathSeg::CurveTo([(x1, y1 - r + k), (x1 - r + k, y1), (x1 - r, y1)]),
        PathSeg::LineTo(x0 + r, y1),
        PathSeg::CurveTo([(x0 + r - k, y1), (x0, y1 - r + k), (x0, y1 - r)]),
        PathSeg::LineTo(x0, y0 + r),
        PathSeg::CurveTo([(x0, y0 + r - k), (x0 + r - k, y0), (x0 + r, y0)]),
        PathSeg::Close,
    ]
}

/// The covering state of the pass over a slide.
#[derive(Default)]
struct CoverState {
    /// Open cover regions, innermost last.
    stack: Vec<Cover>,
}

impl CoverState {
    fn current(&self) -> Option<Cover> {
        // the most covering of the open regions: invisible wins
        if self.stack.contains(&Cover::Invisible) {
            Some(Cover::Invisible)
        } else {
            self.stack.last().copied()
        }
    }
}

/// Hides the covered material of a slide (SPEC §5.10.2): between
/// [`PageMarker::Cover`] markers, glyphs, rules, images and fills become kerns of their
/// size (`invisible`) or take a colour mixed with white (`transparent`).
fn hide_covered(list: &mut NodeList, e: &Engine<'_>, st: &mut CoverState) {
    let mut i = 0;
    while i < list.len() {
        if let Some(PageMarker::Cover(c)) = e.marker_of(&list[i]) {
            match c {
                Some(cv) => {
                    st.stack.push(*cv);
                    if let Cover::Transparent(p) = cv {
                        // the covered text colour, until the region ends
                        list.insert(
                            i + 1,
                            super::color::op(ColorOp::Push(mix_white(Color::BLACK, i32::from(*p)))),
                        );
                        i += 1;
                    }
                }
                None => {
                    if let Some(Cover::Transparent(_)) = st.stack.pop() {
                        list.insert(i + 1, super::color::op(ColorOp::Pop));
                        i += 1;
                    }
                }
            }
            i += 1;
            continue;
        }
        let cur = st.current();
        match &mut list[i] {
            LNode::HList(b) | LNode::VList(b) => hide_covered(&mut Arc::make_mut(b).list, e, st),
            LNode::Glyph(g) if cur == Some(Cover::Invisible) => {
                list[i] = LNode::kern(g.width);
            }
            LNode::Ligature(l) if cur == Some(Cover::Invisible) => {
                list[i] = LNode::kern(l.glyph.width);
            }
            LNode::Rule(_) | LNode::Image(_) if cur == Some(Cover::Invisible) => {
                // a rule in a horizontal list keeps its width; in a vertical list its
                // height is already in the box: an empty box of its size
                let (w, h, d) = match &list[i] {
                    LNode::Rule(r) => (
                        r.width.unwrap_or(Scaled::ZERO),
                        r.height.unwrap_or(Scaled::ZERO),
                        r.depth.unwrap_or(Scaled::ZERO),
                    ),
                    LNode::Image(im) => (im.width, im.height, im.depth),
                    _ => (Scaled::ZERO, Scaled::ZERO, Scaled::ZERO),
                };
                list[i] = LNode::HList(Arc::new(BoxNode {
                    width: w,
                    height: h,
                    depth: d,
                    ..BoxNode::default()
                }));
            }
            LNode::Whatsit(w) if cur.is_some() => match &mut **w {
                Whatsit::Fill(f) => match cur {
                    Some(Cover::Invisible) => {
                        list.remove(i);
                        continue;
                    }
                    Some(Cover::Transparent(p)) => f.color = mix_white(f.color, i32::from(p)),
                    None => {}
                },
                Whatsit::Stroke(f) => match cur {
                    Some(Cover::Invisible) => {
                        list.remove(i);
                        continue;
                    }
                    Some(Cover::Transparent(p)) => f.color = mix_white(f.color, i32::from(p)),
                    None => {}
                },
                Whatsit::Color(ColorOp::Push(c) | ColorOp::Set(c)) => {
                    if let Some(Cover::Transparent(p)) = cur {
                        *c = mix_white(*c, i32::from(p));
                    }
                }
                _ => {}
            },
            _ => {}
        }
        i += 1;
    }
}
