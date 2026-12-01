//! Page content streams: TeX's `hlist_out`/`vlist_out` (§619–§640) writing
//! PDF text (`TJ` with kerning compression) and rules.
//!
//! Licence: GPL-2.0-or-later, not folio's MIT OR Apache-2.0: its virtual-font
//! packets follow pdftex.web's `do_vf` (NOTICE.md, ADR-0003).

use crate::fonts::{width_units, FontTable, UsedFonts};
use crate::objects::Objects;
use folio_layout::{
    BoxNode, FillPath, FontId, FontStore, GlueSet, ImageId, LineCap, LineJoin, LinkTarget, Node,
    PathSeg, Scaled, StrokePath, VfOp, Whatsit,
};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// sp per bp: 65536 × 72.27 / 72.
const SP_PER_BP: f64 = 65_781.76;

/// Formats a length in bp with at most 4 decimals (deterministic: the
/// value is rounded from integer sp).
fn bp(sp: i64) -> String {
    // keep: 1/10000 bp units, rounded half away from zero
    #[allow(clippy::cast_precision_loss)] // keep: |sp| < 2^31, exact in f64
    let u = (sp as f64 / SP_PER_BP * 10_000.0).round() as i64;
    let neg = u < 0;
    let u = u.unsigned_abs();
    let (i, f) = (u / 10_000, u % 10_000);
    let mut s = if neg && u != 0 {
        format!("-{i}")
    } else {
        i.to_string()
    };
    if f != 0 {
        let frac = format!("{f:04}");
        s.push('.');
        s.push_str(frac.trim_end_matches('0'));
    }
    s
}

/// Formats a 16.16 fixed-point matrix entry with at most 5 decimals.
#[allow(clippy::many_single_char_names)] // keep: TeX's print_scaled names
fn fixed(v: i32) -> String {
    let u = (i64::from(v) * 100_000 + if v < 0 { -32_768 } else { 32_768 }) / 65_536;
    let neg = u < 0;
    let u = u.unsigned_abs();
    let (i, f) = (u / 100_000, u % 100_000);
    let mut s = if neg && u != 0 {
        format!("-{i}")
    } else {
        i.to_string()
    };
    if f != 0 {
        s.push('.');
        s.push_str(format!("{f:05}").trim_end_matches('0'));
    }
    s
}

/// A link rectangle collected while writing a page: one per line of a link that is
/// broken across lines (SPEC §8).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkRect {
    pub target: LinkTarget,
    pub rect: [i64; 4],
}

/// A link being written: it started in an hlist at `depth`; when that hlist ends with
/// the link still open, the line's part is a rectangle to the box's right edge and the
/// link continues at the start of the next hlist at the same depth (pdfTeX's link
/// breaking).
#[derive(Clone, Debug)]
struct OpenLink {
    target: LinkTarget,
    depth: u32,
    /// The current line's part: its left edge, baseline, height and depth; `None`
    /// between lines.
    part: Option<(i64, i64, i64, i64)>,
}

/// State of one page's content stream.
pub(crate) struct PageWriter<'a> {
    fonts: &'a FontStore,
    table: &'a FontTable,
    page_height: i64,
    out: String,
    in_text: bool,
    font: Option<FontId>,
    /// TJ string/array under construction
    tj: String,
    in_string: bool,
    /// baseline and line origin (sp) of the current text line
    line_v: i64,
    line_h: i64,
    /// PDF pen position relative to the line origin, in 1/10000 em
    pen: i64,
    pub images: BTreeSet<ImageId>,
    pub links: Vec<LinkRect>,
    open_link: Option<OpenLink>,
    /// The nesting depth of the hlist being written.
    hdepth: u32,
    /// The colour stack (SPEC §6.6); carried from page to page by the caller.
    pub colors: crate::color::ColorStack,
    /// Natural size (sp) of the images that are Form `XObjects` (PDF pages).
    pub forms: Vec<Option<(i64, i64)>>,
    /// Named destinations on this page (`Whatsit::Dest`): name, h, v (sp from
    /// the top-left corner).
    pub dests: Vec<(String, i64, i64)>,
    /// `SyncTeX` records of this page (SPEC §9.4), when the caller asked for them.
    pub sync: Option<crate::synctex::PageSync>,
    /// For each hlist being written, its index in `sync`'s boxes (if it has one).
    sync_open: Vec<Option<usize>>,
}

impl<'a> PageWriter<'a> {
    pub fn new(fonts: &'a FontStore, table: &'a FontTable, page_height: Scaled) -> Self {
        PageWriter {
            fonts,
            table,
            page_height: i64::from(page_height.0),
            out: String::new(),
            in_text: false,
            font: None,
            tj: String::new(),
            in_string: false,
            line_v: i64::MIN,
            line_h: 0,
            pen: 0,
            images: BTreeSet::new(),
            links: Vec::new(),
            open_link: None,
            hdepth: 0,
            colors: crate::color::ColorStack::default(),
            forms: Vec::new(),
            dests: Vec::new(),
            sync: None,
            sync_open: Vec::new(),
        }
    }

    /// The `SyncTeX` box of an hlist that holds glyphs (SPEC §9.4), tagged with its first
    /// source point; else, in a box with text, with that box's (a section number in its
    /// heading line); else with the last one before it, for the continuation lines of a
    /// paragraph (`None` when that is on an earlier page).
    fn sync_box(&mut self, b: &BoxNode, left: i64, base: i64) -> Option<usize> {
        let outer = self.sync_open.iter().rev().flatten().next().copied();
        let sync = self.sync.as_mut()?;
        let mut first = None;
        let mut text = false;
        for n in &b.list {
            match n {
                Node::Glyph(_) | Node::Ligature(_) => text = true,
                Node::Whatsit(w) => {
                    if let Whatsit::Source(s) = **w {
                        first.get_or_insert(s);
                    }
                }
                _ => {}
            }
            if text && first.is_some() {
                break;
            }
        }
        if !text {
            return None;
        }
        let outer = outer.and_then(|i| sync.boxes[i].0);
        sync.boxes.push((
            first.or(outer).or(sync.last),
            crate::synctex::SyncBox {
                h: left,
                v: base,
                width: i64::from(b.width.0),
                height: i64::from(b.height.0),
                depth: i64::from(b.depth.0),
                source: 0,
                points: Vec::new(),
            },
        ));
        Some(sync.boxes.len() - 1)
    }

    pub fn finish(mut self) -> String {
        self.end_text();
        self.out
    }

    fn flush_tj(&mut self) {
        if self.in_string {
            self.tj.push(')');
            self.in_string = false;
        }
        if !self.tj.is_empty() {
            let _ = writeln!(self.out, "[{}]TJ", self.tj);
            self.tj.clear();
        }
    }

    fn end_text(&mut self) {
        self.flush_tj();
        if self.in_text {
            self.out.push_str("ET\n");
            self.in_text = false;
            self.font = None;
            self.line_v = i64::MIN;
        }
    }

    /// Typesets character `ch` of `font` with its reference point at (h, v). A
    /// character of a virtual font is replaced by its packet (SPEC §6.4).
    fn glyph(&mut self, font: FontId, ch: u16, h: i64, v: i64) {
        self.glyph_vf(font, ch, h, v, 0);
    }

    fn glyph_vf(&mut self, font: FontId, ch: u16, h: i64, v: i64, depth: u32) {
        let fonts = self.fonts;
        if let Some(vf) = fonts.get(font).vf.as_deref() {
            if let Some(ops) = vf.packet(ch) {
                if depth < 10 {
                    self.vf_packet(vf, ops, h, v, depth);
                }
            }
            // keep: a character without a packet is dropped (pdfTeX's missing character)
            return;
        }
        self.real_glyph(font, ch, h, v);
    }

    /// pdfTeX's `do_vf_packet`: runs a decoded packet from (h, v).
    fn vf_packet(
        &mut self,
        vf: &folio_layout::VirtualFont,
        ops: &[VfOp],
        mut h: i64,
        mut v: i64,
        depth: u32,
    ) {
        let fonts = self.fonts;
        let mut stack: Vec<(i64, i64)> = Vec::new();
        for op in ops {
            match op {
                VfOp::Char { font, ch, advance } => {
                    let Some(&fid) = vf.fonts.get(usize::from(*font)) else {
                        continue;
                    };
                    let Some(m) = fonts.get(fid).char(*ch) else {
                        continue;
                    };
                    let w = i64::from(m.width.0);
                    self.glyph_vf(fid, *ch, h, v, depth + 1);
                    if *advance {
                        h += w;
                    }
                }
                VfOp::Rule {
                    height,
                    width,
                    advance,
                } => {
                    if *width > 0 && *height > 0 {
                        self.rule(h, v, i64::from(*width), i64::from(*height));
                        if *advance {
                            h += i64::from(*width);
                        }
                    }
                }
                VfOp::Right(d) => h += i64::from(*d),
                VfOp::Down(d) => v += i64::from(*d),
                VfOp::Push => stack.push((h, v)),
                VfOp::Pop => {
                    if let Some((h0, v0)) = stack.pop() {
                        h = h0;
                        v = v0;
                    }
                }
                VfOp::Special(_) => {}
            }
        }
    }

    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // keep: h, v, d, f, b as in TeX §620
    fn real_glyph(&mut self, font: FontId, ch: u16, h: i64, v: i64) {
        let f = self.fonts.get(font);
        let size = i64::from(f.size.0);
        let tf = self.table.get(font);
        let base = tf.base;
        if !self.in_text {
            self.out.push_str("BT\n");
            self.in_text = true;
        }
        self.sync_color();
        if self.font != Some(font) {
            self.flush_tj();
            let _ = writeln!(self.out, "/F{} {} Tf", base.0 + 1, bp(size));
            self.font = Some(font);
            self.line_v = i64::MIN; // keep: restart the line so the pen is exact
        }
        // keep: pdfTeX's expanded fonts: the text matrix scales x by (1000 + e) / 1000, so
        // positions in text space are divided by it; a map entry's `ExtendFont` scales it
        // too and its `SlantFont` shears it (SPEC §8.2)
        let (extend, slant) = (tf.extend, tf.slant);
        let ex = if (extend - 1.0).abs() > 1e-9 {
            (f64::from(1000 + f.expand) * extend).round() as i64
        } else {
            i64::from(1000 + f.expand)
        };
        // keep: target position in 1/10000 em from the line origin
        let target = |line_h: i64| ((h - line_h) * 10_000 * 1000 / ex + size / 2).div_euclid(size);
        let restart = v != self.line_v || {
            let d = target(self.line_h) - self.pen;
            !(-20_000..=200_000).contains(&d)
        };
        if restart {
            self.flush_tj();
            if slant != 0.0 {
                let _ = writeln!(
                    self.out,
                    "{} 0 {} 1 {} {} Tm",
                    ratio(ex, 1000),
                    ratio((slant * 1000.0).round() as i64, 1000),
                    bp(h),
                    bp(self.page_height - v)
                );
            } else if ex == 1000 {
                let _ = writeln!(
                    self.out,
                    "1 0 0 1 {} {} Tm",
                    bp(h),
                    bp(self.page_height - v)
                );
            } else {
                let _ = writeln!(
                    self.out,
                    "{} 0 0 1 {} {} Tm",
                    ratio(ex, 1000),
                    bp(h),
                    bp(self.page_height - v)
                );
            }
            self.line_v = v;
            self.line_h = h;
            self.pen = 0;
        }
        let d = target(self.line_h) - self.pen;
        if d != 0 {
            if self.in_string {
                self.tj.push(')');
                self.in_string = false;
            }
            // keep: positive TJ numbers move left, in 1/1000 em
            let adj = -d;
            let (i, frac) = (adj / 10, (adj % 10).abs());
            if frac == 0 {
                let _ = write!(self.tj, "{i}");
            } else if adj < 0 && i == 0 {
                let _ = write!(self.tj, "-0.{frac}");
            } else {
                let _ = write!(self.tj, "{i}.{frac}");
            }
            self.pen += d;
        }
        if !self.in_string {
            self.tj.push('(');
            self.in_string = true;
        }
        let b = ch as u8;
        match b {
            b'(' | b')' | b'\\' => {
                self.tj.push('\\');
                self.tj.push(b as char);
            }
            0x20..=0x7e => self.tj.push(b as char),
            _ => {
                let _ = write!(self.tj, "\\{b:03o}");
            }
        }
        // keep: the /Widths written are those of the base font (same TFM, its own size)
        let bf = self.fonts.get(base);
        let w = bf.char(ch).map_or(0, |m| m.width.0);
        // keep: a bitmap (Type 3) font advances by its Type 3 width
        let w = FontTable::pk_char_width(&tf, w);
        let u = width_units(w, bf.size.0);
        #[allow(clippy::cast_precision_loss)] // keep: widths are far below 2^52
        let adv = if (extend - 1.0).abs() > 1e-9 {
            (u as f64 / extend).round() as i64
        } else {
            u
        };
        self.pen += adv;
    }

    /// Writes the colour operators if the stream's colour is not the
    /// current one (SPEC §6.6).
    fn sync_color(&mut self) {
        if let Some(ops) = self.colors.sync() {
            self.flush_tj();
            self.out.push_str(&ops);
            self.out.push('\n');
        }
    }

    fn rule(&mut self, h: i64, v: i64, w: i64, ht: i64) {
        if w <= 0 || ht <= 0 {
            return;
        }
        self.end_text();
        self.sync_color();
        let _ = writeln!(
            self.out,
            "{} {} {} {} re f",
            bp(h),
            bp(self.page_height - v),
            bp(w),
            bp(ht)
        );
    }

    /// `hlist_out`: the box's reference point is at (h, v).
    pub fn hlist(&mut self, b: &BoxNode, left: i64, base: i64) {
        self.hdepth += 1;
        let (ht, dp) = (i64::from(b.height.0), i64::from(b.depth.0));
        let depth = self.hdepth;
        if let Some(l) = self
            .open_link
            .as_mut()
            .filter(|l| l.depth == depth && l.part.is_none())
        {
            // keep: a link continued from the previous line starts at this line's left edge
            l.part = Some((left, base, ht, dp));
        }
        if self.sync.is_some() {
            let open = self.sync_box(b, left, base);
            self.sync_open.push(open);
        }
        let mut cur_h = left;
        let mut glue = GlueCursor::new(b.glue_set);
        self.hitems(&b.list, b, &mut cur_h, base, &mut glue);
        if self.sync.is_some() {
            self.sync_open.pop();
        }
        let right = left + i64::from(b.width.0);
        if let Some(l) = self.open_link.as_mut().filter(|l| l.depth == depth) {
            if let Some((h0, v, ht, dp)) = l.part.take() {
                let target = l.target.clone();
                self.push_link(target, h0, right, v, ht, dp);
            }
        }
        self.hdepth -= 1;
    }

    fn push_link(&mut self, target: LinkTarget, h0: i64, h1: i64, v: i64, ht: i64, dp: i64) {
        if h1 <= h0 && ht + dp <= 0 {
            return;
        }
        self.links.push(LinkRect {
            target,
            rect: [
                h0.min(h1),
                self.page_height - (v + dp),
                h0.max(h1),
                self.page_height - (v - ht),
            ],
        });
    }

    fn hitems(
        &mut self,
        list: &[Node],
        b: &BoxNode,
        cur_h: &mut i64,
        base: i64,
        glue: &mut GlueCursor,
    ) {
        for n in list {
            match n {
                Node::Glyph(g) => {
                    self.glyph(g.font, g.ch, *cur_h, base);
                    *cur_h += i64::from(g.width.0);
                }
                Node::Ligature(l) => {
                    self.glyph(l.glyph.font, l.glyph.ch, *cur_h, base);
                    *cur_h += i64::from(l.glyph.width.0);
                }
                Node::HList(c) => {
                    if !c.list.is_empty() {
                        self.hlist(c, *cur_h, base + i64::from(c.shift.0));
                    }
                    *cur_h += i64::from(c.width.0);
                }
                Node::VList(c) => {
                    if !c.list.is_empty() {
                        let top = base + i64::from(c.shift.0) - i64::from(c.height.0);
                        self.vlist(c, *cur_h, top);
                    }
                    *cur_h += i64::from(c.width.0);
                }
                Node::Rule(r) => {
                    let ht = r.height.unwrap_or(b.height);
                    let dp = r.depth.unwrap_or(b.depth);
                    let w = i64::from(r.width.unwrap_or_default().0);
                    self.rule(*cur_h, base + i64::from(dp.0), w, i64::from((ht + dp).0));
                    *cur_h += w;
                }
                Node::Image(i) => {
                    self.image(
                        i.image,
                        *cur_h,
                        base + i64::from(i.depth.0),
                        i64::from(i.width.0),
                        i64::from((i.height + i.depth).0),
                    );
                    *cur_h += i64::from(i.width.0);
                }
                Node::Glue(g) => *cur_h += glue.advance(&g.spec),
                Node::Kern(k) => *cur_h += i64::from(k.width.0),
                Node::Math(m) => *cur_h += i64::from(m.width.0),
                Node::Disc(d) => self.hitems(&d.replace, b, cur_h, base, glue),
                Node::Whatsit(w) => {
                    let (ht, dp) = (i64::from(b.height.0), i64::from(b.depth.0));
                    self.whatsit(w, *cur_h, base, ht, dp);
                }
                Node::Penalty(_) | Node::Mark(_) | Node::Insert(_) => {}
            }
        }
    }

    /// `vlist_out`: the box's top-left corner is at (left, top).
    pub fn vlist(&mut self, b: &BoxNode, left: i64, top: i64) {
        let mut cur_v = top;
        let mut glue = GlueCursor::new(b.glue_set);
        for n in &b.list {
            match n {
                Node::HList(c) => {
                    cur_v += i64::from(c.height.0);
                    if !c.list.is_empty() {
                        self.hlist(c, left + i64::from(c.shift.0), cur_v);
                    }
                    cur_v += i64::from(c.depth.0);
                }
                Node::VList(c) => {
                    if !c.list.is_empty() {
                        self.vlist(c, left + i64::from(c.shift.0), cur_v);
                    }
                    cur_v += i64::from((c.height + c.depth).0);
                }
                Node::Rule(r) => {
                    let ht =
                        i64::from(r.height.unwrap_or_default().0 + r.depth.unwrap_or_default().0);
                    let w = i64::from(r.width.unwrap_or(b.width).0);
                    cur_v += ht;
                    self.rule(left, cur_v, w, ht);
                }
                Node::Image(i) => {
                    cur_v += i64::from((i.height + i.depth).0);
                    self.image(
                        i.image,
                        left,
                        cur_v,
                        i64::from(i.width.0),
                        i64::from((i.height + i.depth).0),
                    );
                }
                Node::Glue(g) => cur_v += glue.advance(&g.spec),
                Node::Kern(k) => cur_v += i64::from(k.width.0),
                // keep: in a vertical list the current point is (left, cur_v); a link
                // there has no height of its own
                Node::Whatsit(w) => self.whatsit(w, left, cur_v, 0, 0),
                // keep: glyphs and the like cannot occur in vlists (TeX's vlist_out
                // confusion); math nodes and discretionaries neither; penalties,
                // marks and inserts produce no output
                Node::Glyph(_)
                | Node::Ligature(_)
                | Node::Disc(_)
                | Node::Math(_)
                | Node::Penalty(_)
                | Node::Mark(_)
                | Node::Insert(_) => {}
            }
        }
    }

    /// A whatsit at the current point `(h, v)` (`v` is the baseline in an hlist);
    /// `ht`/`dp` are the enclosing line's, for link rectangles.
    #[allow(clippy::many_single_char_names)]
    fn whatsit(&mut self, w: &Whatsit, h: i64, v: i64, ht: i64, dp: i64) {
        match w {
            // keep: markers are instructions of the stage that created them, not output
            Whatsit::Language { .. } | Whatsit::Marker(_) => {}
            Whatsit::LinkStart { target } => {
                self.open_link = Some(OpenLink {
                    target: target.clone(),
                    depth: self.hdepth,
                    part: Some((h, v, ht, dp)),
                });
            }
            Whatsit::LinkEnd => {
                if let Some(l) = self.open_link.take() {
                    if let Some((h0, v0, ht0, dp0)) = l.part {
                        self.push_link(l.target, h0, h, v0, ht0, dp0);
                    } else {
                        self.push_link(l.target, h, h, v, ht, dp);
                    }
                }
            }
            Whatsit::Dest { name } => self.dests.push((name.clone(), h, v - ht)),
            Whatsit::Save => {
                self.end_text();
                self.out.push_str("q\n");
                self.colors.save();
            }
            Whatsit::SetMatrix { a, b, c, d } => {
                // keep: pdfTeX's \pdfsetmatrix: about the current point
                self.end_text();
                let (x, y) = (h, self.page_height - v);
                let _ = writeln!(
                    self.out,
                    "1 0 0 1 {} {} cm {} {} {} {} 0 0 cm 1 0 0 1 {} {} cm",
                    bp(x),
                    bp(y),
                    fixed(*a),
                    fixed(*b),
                    fixed(*c),
                    fixed(*d),
                    bp(-x),
                    bp(-y)
                );
            }
            Whatsit::Restore => {
                self.end_text();
                self.out.push_str("Q\n");
                self.colors.restore();
            }
            Whatsit::Color(op) => self.colors.apply(*op),
            Whatsit::Fill(p) => self.fill_path(p, h, v),
            Whatsit::Stroke(p) => self.stroke_path(p, h, v),
            // only a record of the SyncTeX file (SPEC §9.4), nothing in the stream
            Whatsit::Source(s) => {
                if let Some(sync) = self.sync.as_mut() {
                    sync.last = Some(*s);
                    if let Some(Some(i)) = self.sync_open.last() {
                        sync.boxes[*i].1.points.push(crate::synctex::SyncPoint {
                            h,
                            v,
                            source: *s,
                        });
                    }
                }
            }
        }
    }

    /// A filled path at `(h, v)`: `q`, its colour, the path, `f`/`f*`, `Q`, so the
    /// stream's colour is unchanged afterwards (SPEC §8).
    #[allow(clippy::many_single_char_names)]
    fn fill_path(&mut self, p: &FillPath, h: i64, v: i64) {
        if p.segments.is_empty() {
            return;
        }
        self.end_text();
        let (x0, y0) = (h, self.page_height - v);
        let _ = writeln!(self.out, "q {}", crate::color::operators(p.color));
        self.path_segments(&p.segments, x0, y0);
        self.out
            .push_str(if p.even_odd { "f*\nQ\n" } else { "f\nQ\n" });
    }

    /// A stroked path at `(h, v)`: `q`, its colour and line state (`w`, `J`, `j`, `d`),
    /// the path, `S`, `Q` (SPEC §8, ADR-0015).
    fn stroke_path(&mut self, p: &StrokePath, h: i64, v: i64) {
        if p.segments.is_empty() {
            return;
        }
        self.end_text();
        let (x0, y0) = (h, self.page_height - v);
        let _ = write!(
            self.out,
            "q {} {} w",
            crate::color::operators(p.color),
            bp(i64::from(p.width.0))
        );
        let cap = match p.cap {
            LineCap::Butt => 0,
            LineCap::Round => 1,
            LineCap::Square => 2,
        };
        let join = match p.join {
            LineJoin::Miter => 0,
            LineJoin::Round => 1,
            LineJoin::Bevel => 2,
        };
        if cap != 0 {
            let _ = write!(self.out, " {cap} J");
        }
        if join != 0 {
            let _ = write!(self.out, " {join} j");
        }
        if !p.dash.is_empty() {
            let d: Vec<String> = p.dash.iter().map(|d| bp(i64::from(d.0))).collect();
            let _ = write!(
                self.out,
                " [{}] {} d",
                d.join(" "),
                bp(i64::from(p.dash_phase.0))
            );
        }
        self.out.push('\n');
        self.path_segments(&p.segments, x0, y0);
        self.out.push_str("S\nQ\n");
    }

    fn path_segments(&mut self, segs: &[PathSeg], x0: i64, y0: i64) {
        let pt = |(x, y): (Scaled, Scaled)| {
            format!("{} {}", bp(x0 + i64::from(x.0)), bp(y0 + i64::from(y.0)))
        };
        for s in segs {
            let _ = match *s {
                PathSeg::MoveTo(x, y) => writeln!(self.out, "{} m", pt((x, y))),
                PathSeg::LineTo(x, y) => writeln!(self.out, "{} l", pt((x, y))),
                PathSeg::CurveTo([a, b, c]) => {
                    writeln!(self.out, "{} {} {} c", pt(a), pt(b), pt(c))
                }
                PathSeg::Close => writeln!(self.out, "h"),
            };
        }
    }

    fn image(&mut self, id: ImageId, h: i64, v_bottom: i64, w: i64, ht: i64) {
        self.end_text();
        self.images.insert(id);
        // keep: an image XObject is the unit square; a form is in its own units (bp),
        // scaled as pdfTeX does (`w / image_width`, six decimals)
        let (sx, sy) = match self.forms.get(id.0).copied().flatten() {
            Some((nw, nh)) if nw > 0 && nh > 0 => (ratio(w, nw), ratio(ht, nh)),
            _ => (bp(w), bp(ht)),
        };
        let _ = writeln!(
            self.out,
            "q {sx} 0 0 {sy} {} {} cm /Im{} Do Q",
            bp(h),
            bp(self.page_height - v_bottom),
            id.0 + 1
        );
    }
}

/// A page's content stream and what it refers to.
pub(crate) struct Written {
    pub text: String,
    pub images: BTreeSet<ImageId>,
    pub links: Vec<LinkRect>,
    pub dests: Vec<(String, i64, i64)>,
    /// The `SyncTeX` records (SPEC §9.4), when asked for.
    pub sync: Option<crate::synctex::PageSync>,
}

/// Writes the pages' content streams on several threads, each page from its colour
/// stack `starts[k]` ([`mark_page`] marked the fonts before). With `sync`, each page
/// also records its `SyncTeX` boxes (SPEC §9.4).
pub(crate) fn write_pages(
    pages: &[folio_layout::PageBox],
    starts: Vec<crate::color::ColorStack>,
    fonts: &FontStore,
    table: &FontTable,
    forms: &[Option<(i64, i64)>],
    sync: bool,
) -> Vec<Written> {
    let write = |page: &folio_layout::PageBox, colors: crate::color::ColorStack| {
        let mut w = PageWriter::new(fonts, table, page.height);
        w.colors = colors;
        w.forms = forms.to_vec();
        if sync {
            w.sync = Some(crate::synctex::PageSync::default());
        }
        w.vlist(&page.content, i64::from(page.x.0), i64::from(page.y.0));
        let images = std::mem::take(&mut w.images);
        let links = std::mem::take(&mut w.links);
        let dests = std::mem::take(&mut w.dests);
        let sync = w.sync.take();
        Written {
            text: w.finish(),
            images,
            links,
            dests,
            sync,
        }
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(pages.len() / 4);
    if threads <= 1 {
        return pages.iter().zip(starts).map(|(p, c)| write(p, c)).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Written>>> =
        pages.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let starts: Vec<std::sync::Mutex<Option<crate::color::ColorStack>>> = starts
        .into_iter()
        .map(|c| std::sync::Mutex::new(Some(c)))
        .collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(page) = pages.get(k) else { break };
                let c = starts[k]
                    .lock()
                    .ok()
                    .and_then(|mut c| c.take())
                    .unwrap_or_default();
                let w = write(page, c);
                if let Ok(mut slot) = slots[k].lock() {
                    *slot = Some(w);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner().ok().flatten().unwrap_or(Written {
                text: String::new(),
                images: BTreeSet::new(),
                links: Vec::new(),
                dests: Vec::new(),
                sync: None,
            })
        })
        .collect()
}

/// Marks the fonts and characters of a page's content in the order the writer meets
/// them ([`UsedFonts::mark`]: a PDF font's object number is allocated at its first
/// use) and applies its colour operators to `colors`, which is carried from page to
/// page: what the pages then need to be written independently.
pub(crate) fn mark_page(
    b: &BoxNode,
    fonts: &FontStore,
    used: &mut UsedFonts<'_>,
    objs: &mut Objects,
    colors: &mut crate::color::ColorStack,
) {
    struct M<'a, 'b, 'f> {
        fonts: &'a FontStore,
        used: &'b mut UsedFonts<'f>,
        objs: &'b mut Objects,
        colors: &'b mut crate::color::ColorStack,
    }
    impl M<'_, '_, '_> {
        fn list(&mut self, list: &[Node]) {
            for n in list {
                match n {
                    Node::Glyph(g) => self.glyph(g.font, g.ch, 0),
                    Node::Ligature(l) => self.glyph(l.glyph.font, l.glyph.ch, 0),
                    Node::HList(c) | Node::VList(c) => self.list(&c.list),
                    Node::Disc(d) => self.list(&d.replace),
                    Node::Whatsit(w) => {
                        if let Whatsit::Color(op) = &**w {
                            self.colors.apply(*op);
                        }
                    }
                    _ => {}
                }
            }
        }
        /// As [`PageWriter::glyph_vf`].
        fn glyph(&mut self, font: FontId, ch: u16, depth: u32) {
            let fonts = self.fonts;
            let Some(vf) = fonts.get(font).vf.as_deref() else {
                self.used.mark(self.objs, fonts, font, ch);
                return;
            };
            if depth >= 10 {
                return;
            }
            for op in vf.packet(ch).into_iter().flatten() {
                if let VfOp::Char { font, ch, .. } = op {
                    let Some(&fid) = vf.fonts.get(usize::from(*font)) else {
                        continue;
                    };
                    if fonts.get(fid).char(*ch).is_some() {
                        self.glyph(fid, *ch, depth + 1);
                    }
                }
            }
        }
    }
    M {
        fonts,
        used,
        objs,
        colors,
    }
    .list(&b.list);
}

/// `a / b` with at most six decimals (pdfTeX's `pdf_print_real(.., 6)`).
#[allow(clippy::many_single_char_names)]
fn ratio(a: i64, b: i64) -> String {
    // keep: round(a * 10^6 / b), half away from zero
    let n = a * 1_000_000;
    let q = (2 * n + b.signum() * b) / (2 * b);
    let neg = q < 0;
    let q = q.unsigned_abs();
    let (i, f) = (q / 1_000_000, q % 1_000_000);
    let mut s = if neg { format!("-{i}") } else { i.to_string() };
    if f != 0 {
        s.push('.');
        s.push_str(format!("{f:06}").trim_end_matches('0'));
    }
    s
}

/// Positions glue by cumulative totals, as TeX's `hlist_out` does (§625).
struct GlueCursor {
    set: GlueSet,
    total: i64,
    cur_g: i64,
}

impl GlueCursor {
    fn new(set: GlueSet) -> GlueCursor {
        GlueCursor {
            set,
            total: 0,
            cur_g: 0,
        }
    }

    fn advance(&mut self, g: &folio_layout::Glue) -> i64 {
        use folio_layout::GlueSign;
        let mut w = i64::from(g.width.0) - self.cur_g;
        match self.set.sign {
            GlueSign::Stretching if g.stretch_order == self.set.order => {
                self.total += i64::from(g.stretch.0);
                self.cur_g = self.set.cumulative(self.total);
            }
            GlueSign::Shrinking if g.shrink_order == self.set.order => {
                self.total += i64::from(g.shrink.0);
                self.cur_g = self.set.cumulative(self.total);
            }
            _ => {}
        }
        w += self.cur_g;
        w
    }
}

#[cfg(test)]
mod tests {
    use super::{bp, fixed};

    // SPEC §8: deterministic number formatting.
    #[test]
    fn s8_bp_formatting() {
        assert_eq!(bp(0), "0");
        assert_eq!(bp(65_782), "1");
        assert_eq!(bp(655_360), "9.9626");
        assert_eq!(bp(-32_891), "-0.5");
    }

    #[test]
    fn s8_matrix_entry_formatting() {
        // SPEC §8: \pdfsetmatrix entries (16.16 fixed point)
        assert_eq!(fixed(65_536), "1");
        assert_eq!(fixed(32_768), "0.5");
        assert_eq!(fixed(-65_536), "-1");
        assert_eq!(fixed(0), "0");
        assert_eq!(fixed(45_875), "0.7");
    }
}
