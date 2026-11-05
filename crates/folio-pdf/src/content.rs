//! Page content streams: TeX's `hlist_out`/`vlist_out` (§619–§640) writing
//! PDF text (`TJ` with kerning compression) and rules.

use crate::fonts::{width_units, UsedFonts};
use crate::objects::Objects;
use folio_layout::{BoxNode, FontId, FontStore, GlueSet, Node, Scaled, Whatsit};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// sp per bp: 65536 × 72.27 / 72.
const SP_PER_BP: f64 = 65_781.76;

/// Formats a length in bp with at most 4 decimals (deterministic: the
/// value is rounded from integer sp).
fn bp(sp: i64) -> String {
    // 1/10000 bp units, rounded half away from zero
    #[allow(clippy::cast_precision_loss)] // |sp| < 2^31, exact in f64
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

/// A link rectangle collected while writing a page (P5 stub).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkRect {
    pub target: String,
    pub rect: [i64; 4],
}

/// State of one page's content stream.
pub(crate) struct PageWriter<'a> {
    fonts: &'a FontStore,
    used: &'a mut UsedFonts,
    objs: &'a mut Objects,
    page_height: i64,
    out: String,
    // text state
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
    pub images: BTreeSet<usize>,
    pub links: Vec<LinkRect>,
    open_link: Option<(String, i64, i64)>,
}

impl<'a> PageWriter<'a> {
    pub fn new(
        fonts: &'a FontStore,
        used: &'a mut UsedFonts,
        objs: &'a mut Objects,
        page_height: Scaled,
    ) -> Self {
        PageWriter {
            fonts,
            used,
            objs,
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
        }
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

    #[allow(clippy::many_single_char_names)] // h, v, d, f, b as in TeX §620
    fn glyph(&mut self, font: FontId, ch: u16, h: i64, v: i64) {
        let f = self.fonts.get(font);
        let size = i64::from(f.size.0);
        let base = self.used.mark(self.objs, self.fonts, font, ch);
        if !self.in_text {
            self.out.push_str("BT\n");
            self.in_text = true;
        }
        if self.font != Some(font) {
            self.flush_tj();
            let _ = writeln!(self.out, "/F{} {} Tf", base.0 + 1, bp(size));
            self.font = Some(font);
            self.line_v = i64::MIN; // restart the line so the pen is exact
        }
        // target position in 1/10000 em from the line origin
        let target = |line_h: i64| ((h - line_h) * 10_000 + size / 2).div_euclid(size);
        let restart = v != self.line_v || {
            let d = target(self.line_h) - self.pen;
            !(-20_000..=200_000).contains(&d)
        };
        if restart {
            self.flush_tj();
            let _ = writeln!(
                self.out,
                "1 0 0 1 {} {} Tm",
                bp(h),
                bp(self.page_height - v)
            );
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
            // positive TJ numbers move left, in 1/1000 em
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
        // the /Widths written are those of the base font (same TFM, its own size)
        let bf = self.fonts.get(base);
        let w = bf.char(ch).map_or(0, |m| m.width.0);
        self.pen += width_units(w, bf.size.0);
    }

    fn rule(&mut self, h: i64, v: i64, w: i64, ht: i64) {
        if w <= 0 || ht <= 0 {
            return;
        }
        self.end_text();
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
        let mut cur_h = left;
        let mut glue = GlueCursor::new(b.glue_set);
        self.hitems(&b.list, b, &mut cur_h, base, &mut glue);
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
                Node::Whatsit(w) => match &**w {
                    Whatsit::LinkStart { target } => {
                        self.open_link = Some((target.clone(), *cur_h, base));
                    }
                    Whatsit::LinkEnd => {
                        if let Some((target, h0, v0)) = self.open_link.take() {
                            let (ht, dp) = (i64::from(b.height.0), i64::from(b.depth.0));
                            self.links.push(LinkRect {
                                target,
                                rect: [
                                    h0,
                                    self.page_height - (v0 + dp),
                                    *cur_h,
                                    self.page_height - (base - ht),
                                ],
                            });
                        }
                    }
                    _ => {}
                },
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
                _ => {}
            }
        }
    }

    fn image(&mut self, id: usize, h: i64, v_bottom: i64, w: i64, ht: i64) {
        self.end_text();
        self.images.insert(id);
        let _ = writeln!(
            self.out,
            "q {} 0 0 {} {} {} cm /Im{} Do Q",
            bp(w),
            bp(ht),
            bp(h),
            bp(self.page_height - v_bottom),
            id + 1
        );
    }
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
    use super::bp;

    // SPEC §8: deterministic number formatting.
    #[test]
    fn s8_bp_formatting() {
        assert_eq!(bp(0), "0");
        assert_eq!(bp(65_782), "1");
        assert_eq!(bp(655_360), "9.9626");
        assert_eq!(bp(-32_891), "-0.5");
    }
}
