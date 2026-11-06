//! Layout of `listings` code (SPEC §5.8): `lstlisting` lines as boxes of `\linewidth`
//! (struts of `basicstyle`'s `\baselineskip`), with `xleftmargin`/`xrightmargin`, line
//! numbers, `breaklines`, the frame rules and the background colour; `\lstinline` in
//! the paragraph. Rules and backgrounds are `Whatsit::Fill` rectangles drawn at the
//! start of each line, so a listing breaks across pages between its lines.

use super::{hbox_to, Engine, HItem};
use crate::tree::{Listing, LstContent, LstSeg, Node};
use folio_layout::{
    BoxNode, Color, FillPath, Glue, GlueKind, Node as LNode, NodeList, Order, PathSeg, Scaled,
    Whatsit,
};

/// `\hss`.
fn hss() -> Glue {
    Glue {
        width: Scaled::ZERO,
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        shrink: Scaled::pt(1),
        shrink_order: Order::Fil,
    }
}

/// A filled rectangle `[x0, x1] × [y0, y1]` (y up from the baseline) at the current
/// point.
fn rect(color: Color, x0: Scaled, x1: Scaled, y0: Scaled, y1: Scaled) -> LNode {
    LNode::Whatsit(Box::new(Whatsit::Fill(Box::new(FillPath {
        color,
        even_odd: false,
        segments: vec![
            PathSeg::MoveTo(x0, y0),
            PathSeg::LineTo(x1, y0),
            PathSeg::LineTo(x1, y1),
            PathSeg::LineTo(x0, y1),
            PathSeg::Close,
        ],
    }))))
}

/// One unit of a line for `breaklines`: a character of a piece, or a whole LaTeX piece.
#[derive(Clone)]
struct Unit {
    seg: usize,
    ch: Option<char>,
}

/// The horizontal frame geometry of a listing, relative to the start of its lines.
struct Frame {
    sides: [bool; 4],
    rule: Scaled,
    sep: Scaled,
    rule_color: Color,
    background: Option<Color>,
    /// The background's left and right edges.
    bg: (Scaled, Scaled),
    /// The outer edges of the left and right rules.
    outer: (Scaled, Scaled),
}

impl Frame {
    /// The background and side rules of a box from `y0` to `y1`.
    fn sides(&self, y0: Scaled, y1: Scaled) -> NodeList {
        let mut v = Vec::new();
        if let Some(bg) = self.background {
            v.push(rect(bg, self.bg.0, self.bg.1, y0, y1));
        }
        if self.sides[3] {
            v.push(rect(
                self.rule_color,
                self.outer.0,
                self.outer.0 + self.rule,
                y0,
                y1,
            ));
        }
        if self.sides[1] {
            v.push(rect(
                self.rule_color,
                self.outer.1 - self.rule,
                self.outer.1,
                y0,
                y1,
            ));
        }
        v
    }

    /// The top (`top`) or bottom frame line: a box of `framesep + framerule` (height or
    /// depth) with the background, the side rules and the horizontal rule.
    fn line_box(&self, top: bool, extra: Scaled, width: Scaled) -> BoxNode {
        let h = self.sep + self.rule + extra;
        let (y0, y1) = if top {
            (Scaled::ZERO, h)
        } else {
            (-h, Scaled::ZERO)
        };
        let mut list = self.sides(y0, y1);
        let (r0, r1) = if top {
            (h - self.rule, h)
        } else {
            (-h, -h + self.rule)
        };
        list.push(rect(self.rule_color, self.outer.0, self.outer.1, r0, r1));
        let mut b = hbox_to(list, width);
        if top {
            b.height = h;
            b.depth = Scaled::ZERO;
        } else {
            b.height = Scaled::ZERO;
            b.depth = h;
        }
        b
    }
}

impl Engine<'_> {
    /// Code characters of a listing: one glyph each, without ligatures, in the current
    /// font; a space is the font's interword space; with fixed columns every character
    /// is centred in a cell of `basewidth` (`\hbox to w{\hss c\hss}`).
    pub(crate) fn lst_chars(&mut self, t: &str) {
        let f = self.font();
        let space = self.fonts.get(f).space();
        let glyph_of = |e: &Self, c: char| match c {
            '\u{2423}' => super::inline::glyph(&e.fonts, f, 32),
            c if c.is_ascii() => super::inline::glyph(&e.fonts, f, c as u16),
            _ => None,
        };
        let Some(w) = self.lst_cell else {
            for c in t.chars() {
                if c == ' ' {
                    self.push_node(LNode::kern(space));
                } else if let Some(g) = glyph_of(self, c) {
                    self.push_node(LNode::Glyph(g));
                } else {
                    // non-ASCII: through the encoding tables
                    self.text(&c.to_string());
                }
            }
            self.push_item(HItem::Sf(1000));
            return;
        };
        // fixed columns: an identifier (letters, digits) or a run of other characters
        // is one output unit of n columns; a space is a column
        let chars: Vec<char> = t.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            // digits join the unit they are in: letters and digits, or other characters
            // and digits
            let letter = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '@');
            let digit = |c: char| c.is_ascii_digit();
            let other = |c: char| !letter(c) && !digit(c) && c != ' ';
            let n = if letter(chars[i]) {
                chars[i..]
                    .iter()
                    .take_while(|c| letter(**c) || digit(**c))
                    .count()
            } else if chars[i] == ' ' {
                1
            } else {
                chars[i..]
                    .iter()
                    .take_while(|c| other(**c) || digit(**c))
                    .count()
            };
            if chars[i] == ' ' {
                self.push_node(LNode::kern(w));
            } else {
                // \lst@FillFixed with `[c]`: \hss c1 \hss c2 .. cn \hss
                let mut inner = vec![LNode::glue(hss())];
                for c in &chars[i..i + n] {
                    if let Some(g) = glyph_of(self, *c) {
                        inner.push(LNode::Glyph(g));
                    }
                    inner.push(LNode::glue(hss()));
                }
                let cells = i32::try_from(n).unwrap_or(1);
                self.push_node(hbox_to(inner, w.mul_int(cells)).into_hlist());
            }
            i += n;
        }
        self.push_item(HItem::Sf(1000));
    }

    /// The tree nodes of a line's pieces.
    fn lst_nodes(segs: &[LstSeg]) -> Vec<Node> {
        segs.iter()
            .map(|s| {
                let mut g = s.style.clone();
                match &s.content {
                    LstContent::Code(t) => g.push(Node::Verbatim {
                        text: t.clone(),
                        listing: true,
                        inline: true,
                    }),
                    LstContent::Tex(n) => g.extend(n.iter().cloned()),
                }
                Node::Group(g)
            })
            .collect()
    }

    /// A listing (`lstlisting` or `\lstinline`).
    pub(crate) fn listing(&mut self, l: &Listing) {
        let saved = self.lst_cell;
        if l.inline {
            self.push_state();
            self.nodes(&l.basic);
            // `\lstinline` sets its characters at their natural widths
            self.lst_cell = None;
            for line in &l.lines {
                let n = Self::lst_nodes(line);
                self.nodes(&n);
            }
            self.pop_state();
            self.lst_cell = saved;
            return;
        }
        self.par_end();
        let above = self.glue_of(&l.skips.0 .0);
        let below = self.glue_of(&l.skips.1 .0);
        self.vpush(LNode::Penalty(-50));
        self.vskip(above);
        self.vpush(LNode::Penalty(0));
        if let Some(c) = &l.caption {
            // \lst@MakeCaption{t}: \abovecaptionskip 0pt, the caption, then
            // \nobreak \belowcaptionskip (\smallskipamount) \nobreak
            self.push_state();
            let lengths = &mut self.st_mut().lengths;
            lengths.insert("abovecaptionskip".into(), Glue::ZERO);
            lengths.insert("belowcaptionskip".into(), Glue::ZERO);
            self.caption(c);
            self.pop_state();
            self.vpush(LNode::Penalty(10_000));
            self.vskip(Glue::new(Scaled::pt(3), Scaled::pt(1), Scaled::pt(1)));
            self.vpush(LNode::Penalty(10_000));
        }
        self.push_state();
        for n in &l.basic {
            if let Node::Font(d) = n {
                self.font_decl(*d);
            }
        }
        let bs = self.baselineskip().width;
        let (sh, sd) = (bs.xn_over_d(7, 10), bs.xn_over_d(3, 10));
        let lw = self.line_width();
        let left = self.left_margin();
        let xl = self.dimen_of(&l.margins.0 .0);
        let xr = self.dimen_of(&l.margins.1 .0);
        let w = lw - xl - xr;
        self.lst_cell = (l.columns == 'c').then(|| self.dimen_of(&l.base_width.0));
        let rule = self.dimen_of(&l.frame_rule.0);
        let sep = self.dimen_of(&l.frame_sep.0);
        let fm: Vec<Scaled> = l
            .frame_margins
            .iter()
            .map(|m| self.dimen_of(&m.0))
            .collect();
        let sides = l.frame;
        let in_l = xl - fm[0];
        let in_r = xl + w + fm[1];
        let bg_l = if sides[3] { in_l - sep } else { in_l };
        let bg_r = if sides[1] { in_r + sep } else { in_r };
        let frame = Frame {
            sides,
            rule,
            sep,
            rule_color: l.rule_color.unwrap_or(Color::BLACK),
            background: l.background,
            bg: (bg_l, bg_r),
            outer: (
                if sides[3] { bg_l - rule } else { bg_l },
                if sides[1] { bg_r + rule } else { bg_r },
            ),
        };
        let decorated = sides.iter().any(|s| *s) || l.background.is_some();
        let indent = self.dimen_of(&l.break_indent.0);
        let nsep = self.dimen_of(&l.number_sep.0);
        let mut first = true;
        let push = |e: &mut Self, b: BoxNode, first: &mut bool| {
            let d = b.depth;
            if decorated && !*first {
                e.vpush(LNode::glue_kind(Glue::ZERO, GlueKind::LineSkip));
                e.vpush(b.into_hlist());
            } else {
                e.append_node(b.into_hlist(), Glue::fixed(bs));
            }
            e.set_ctx_prev_depth(Some(d));
            *first = false;
        };
        if sides[0] {
            let mut tb = frame.line_box(true, fm[2], lw);
            tb.shift = left;
            // listings puts the frame's top 1pt below the previous baseline
            let pd = self.ctx_prev_depth().unwrap_or(Scaled::ZERO);
            self.set_ctx_prev_depth(None);
            self.vskip(Glue::fixed(Scaled::pt(1) - pd));
            self.vpush(tb.into_hlist());
            self.set_ctx_prev_depth(Some(Scaled::ZERO));
            first = false;
        }
        for (i, segs) in l.lines.iter().enumerate() {
            let n = l.first_number + i as i64;
            let number = (l.numbers != 'n'
                && l.step_number > 0
                && (l.step_number == 1 || n % l.step_number == 0))
                .then(|| {
                    let mut g = l.number_style.clone();
                    g.push(Node::Text(n.to_string()));
                    self.hbox_of(&[Node::Group(g)])
                });
            for (j, (part, lead)) in self.lst_break(segs, l, w, indent).into_iter().enumerate() {
                let mut list: NodeList = Vec::new();
                list.push(LNode::kern(xl + lead));
                if j == 0 {
                    if let Some(nb) = &number {
                        let x = if l.numbers == 'l' {
                            -nsep - nb.width
                        } else {
                            w + nsep - lead
                        };
                        list.push(LNode::kern(x));
                        list.push(nb.clone().into_hlist());
                        list.push(LNode::kern(-x - nb.width));
                    }
                }
                list.extend(part);
                list.push(LNode::glue(Glue::fil()));
                let mut b = hbox_to(list, lw);
                b.height = b.height.max(sh);
                b.depth = b.depth.max(sd);
                if decorated {
                    let deco = frame.sides(-b.depth, b.height);
                    b.list.splice(0..0, deco);
                }
                b.shift = left;
                push(self, b, &mut first);
            }
        }
        if sides[2] {
            let mut bb = frame.line_box(false, fm[3], lw);
            bb.shift = left;
            let d = bb.depth;
            self.vpush(LNode::glue(Glue::ZERO));
            self.vpush(bb.into_hlist());
            self.set_ctx_prev_depth(Some(d));
        }
        self.pop_state();
        self.lst_cell = saved;
        self.vpush(LNode::Penalty(-50));
        self.vskip(below);
        if let Some(c) = self.ctx.last_mut() {
            c.endpe = true;
        }
    }

    /// A line's horizontal lists with their indentation: the whole line, or with
    /// `breaklines` the parts that fit in `w`, the continuation lines indented by
    /// `breakindent` plus the line's own indentation (`breakautoindent`).
    fn lst_break(
        &mut self,
        segs: &[LstSeg],
        l: &Listing,
        w: Scaled,
        indent: Scaled,
    ) -> Vec<(NodeList, Scaled)> {
        let whole = self.hlist_of(&Self::lst_nodes(segs));
        if !l.break_lines || super::hbox_nat(whole.clone()).width <= w {
            return vec![(whole, Scaled::ZERO)];
        }
        let mut units: Vec<Unit> = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            match &s.content {
                LstContent::Code(t) => units.extend(t.chars().map(|c| Unit {
                    seg: i,
                    ch: Some(c),
                })),
                LstContent::Tex(_) => units.push(Unit { seg: i, ch: None }),
            }
        }
        let lead_spaces = units.iter().take_while(|u| u.ch == Some(' ')).count();
        let auto = if lead_spaces > 0 {
            let sp: String = " ".repeat(lead_spaces);
            let first_style = segs.first().map(|s| s.style.clone()).unwrap_or_default();
            let probe = [LstSeg {
                style: first_style,
                content: LstContent::Code(sp),
            }];
            let list = self.hlist_of(&Self::lst_nodes(&probe));
            super::hbox_nat(list).width
        } else {
            Scaled::ZERO
        };
        let rebuild = |units: &[Unit]| -> Vec<LstSeg> {
            let mut out: Vec<LstSeg> = Vec::new();
            let mut last: Option<usize> = None;
            for u in units {
                let Some(c) = u.ch else {
                    out.push(segs[u.seg].clone());
                    last = None;
                    continue;
                };
                if last == Some(u.seg) {
                    if let Some(LstSeg {
                        content: LstContent::Code(t),
                        ..
                    }) = out.last_mut()
                    {
                        t.push(c);
                        continue;
                    }
                }
                out.push(LstSeg {
                    style: segs[u.seg].style.clone(),
                    content: LstContent::Code(c.to_string()),
                });
                last = Some(u.seg);
            }
            out
        };
        let mut parts = Vec::new();
        let mut rest: &[Unit] = &units;
        let mut lead = Scaled::ZERO;
        let mut guard = 0;
        while !rest.is_empty() && guard < 200 {
            guard += 1;
            let avail = w - lead;
            let full = self.hlist_of(&Self::lst_nodes(&rebuild(rest)));
            if super::hbox_nat(full.clone()).width <= avail {
                parts.push((full, lead));
                break;
            }
            // break points: after a space, or between a letter/digit and other code
            let alnum = |u: &Unit| u.ch.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let cands: Vec<usize> = (1..rest.len())
                .filter(|&k| {
                    rest[k - 1].ch == Some(' ')
                        || alnum(&rest[k - 1]) != alnum(&rest[k])
                        || rest[k].ch.is_none()
                        || rest[k - 1].ch.is_none()
                })
                .collect();
            let fits = |e: &mut Self, k: usize| {
                let list = e.hlist_of(&Self::lst_nodes(&rebuild(&rest[..k])));
                super::hbox_nat(list).width <= avail
            };
            let pick = |e: &mut Self, ks: &[usize]| -> Option<usize> {
                let (mut lo, mut hi) = (0usize, ks.len());
                let mut best = None;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if fits(e, ks[mid]) {
                        best = Some(ks[mid]);
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                best
            };
            let k = pick(self, &cands)
                .or_else(|| {
                    let all: Vec<usize> = (1..rest.len()).collect();
                    pick(self, &all)
                })
                .unwrap_or(1);
            let list = self.hlist_of(&Self::lst_nodes(&rebuild(&rest[..k])));
            parts.push((list, lead));
            rest = &rest[k..];
            lead = indent + auto;
        }
        parts
    }
}
