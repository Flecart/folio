//! `mlist_to_hlist`: TeX's Appendix G (TeX: The Program §699–§767), SPEC §6.5.
//!
//! The procedures keep TeX's names (`clean_box`, `make_op`, `make_scripts`,
//! `var_delimiter`, ...) and variable names (`shift_up`, `clr`, `delta`), so
//! each can be checked against the WEB source section by section. All
//! arithmetic is TeX's integer arithmetic on scaled points.

// Variable names follow TeX: The Program so the code can be checked against
// the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::needless_continue
)]

use crate::fonts::{MathFonts, Size};
use crate::mlist::{Field, Fraction, Item, Limits, MList, Noad, NoadKind, StyleCode};
use crate::params::MathParams;
use crate::symbols::{DelimCode, Fam, MathChar};
use crate::{MathWarning, Style, TextRequest};
use folio_layout::font::Tag;
use folio_layout::{
    hpack, vpack, BoxNode, FontId, FontStore, Glue, GlueKind, Glyph, Kern, KernKind, Node,
    NodeList, PackParams, PackSpec, Rule, Scaled,
};
use folio_syntax::NodeId;
use std::sync::Arc;

/// The text callback: typesets `\text{..}` material.
pub type TextFn<'a> = dyn FnMut(&TextRequest<'_>, &FontStore) -> BoxNode + 'a;

/// TeX's `half` (§100).
pub(crate) fn half(x: i32) -> i32 {
    if x % 2 != 0 {
        (x + 1) / 2
    } else {
        x / 2
    }
}

/// TeX's `nx_plus_y` with overflow → 0 (`arith_error` is ignored like TeX's
/// caller does for glue).
fn nx_plus_y(n: i32, x: i32, y: i32) -> i32 {
    let v = i64::from(n) * i64::from(x) + i64::from(y);
    if v.abs() > 0o7_777_777_777 {
        0
    } else {
        v as i32
    }
}

/// TeX's `xn_over_d` (§107).
fn xn_over_d(x: i32, n: i32, d: i32) -> i32 {
    Scaled(x).xn_over_d(n, d).0
}

/// `math_glue`/`math_kern`'s conversion of a mu value with `\mu` = `m`
/// (§716–§717).
fn mu_mult(x: Scaled, m: Scaled) -> Scaled {
    let mut n = m.0 / 0o200_000;
    let mut f = m.0 % 0o200_000;
    if f < 0 {
        n -= 1;
        f += 0o200_000;
    }
    Scaled(nx_plus_y(n, x.0, xn_over_d(x.0, f, 0o200_000)))
}

/// TeX's `math_glue` (§716).
pub(crate) fn math_glue(g: &Glue, m: Scaled) -> Glue {
    let mut p = *g;
    p.width = mu_mult(g.width, m);
    if g.stretch_order == folio_layout::Order::Normal {
        p.stretch = mu_mult(g.stretch, m);
    }
    if g.shrink_order == folio_layout::Order::Normal {
        p.shrink = mu_mult(g.shrink, m);
    }
    p
}

/// A box made by the engine: an hbox or a vbox.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bx {
    pub b: BoxNode,
    pub vlist: bool,
}

impl Bx {
    pub fn h(b: BoxNode) -> Bx {
        Bx { b, vlist: false }
    }
    pub fn v(b: BoxNode) -> Bx {
        Bx { b, vlist: true }
    }
    pub fn null() -> Bx {
        Bx::h(BoxNode::default())
    }
    pub fn into_node(self) -> Node {
        if self.vlist {
            Node::VList(Arc::new(self.b))
        } else {
            Node::HList(Arc::new(self.b))
        }
    }
    pub fn from_node(n: Node) -> Option<Bx> {
        match n {
            Node::HList(b) => Some(Bx::h(Arc::unwrap_or_clone(b))),
            Node::VList(b) => Some(Bx::v(Arc::unwrap_or_clone(b))),
            _ => None,
        }
    }
}

/// Natural width, height and depth of an hlist (what `hpack(p, natural)`
/// computes, §653–§656), without building the box.
pub(crate) fn measure(list: &[Node]) -> (Scaled, Scaled, Scaled) {
    let (mut w, mut h, mut d) = (Scaled::ZERO, Scaled::ZERO, Scaled::ZERO);
    for n in list {
        match n {
            Node::Glyph(g) => {
                w += g.width;
                h = h.max(g.height);
                d = d.max(g.depth);
            }
            Node::Ligature(l) => {
                w += l.glyph.width;
                h = h.max(l.glyph.height);
                d = d.max(l.glyph.depth);
            }
            Node::HList(b) | Node::VList(b) => {
                w += b.width;
                h = h.max(b.height - b.shift);
                d = d.max(b.depth + b.shift);
            }
            Node::Rule(r) => {
                w += r.width.unwrap_or_default();
                if let Some(x) = r.height {
                    h = h.max(x);
                }
                if let Some(x) = r.depth {
                    d = d.max(x);
                }
            }
            Node::Image(i) => {
                w += i.width;
                h = h.max(i.height);
                d = d.max(i.depth);
            }
            Node::Disc(x) => {
                let (a, b, c) = measure(&x.replace);
                w += a;
                h = h.max(b);
                d = d.max(c);
            }
            other => w += other.width(),
        }
    }
    (w, h, d)
}

fn quiet() -> PackParams {
    PackParams {
        badness: i32::MAX,
        fuzz: Scaled::MAX_DIMEN,
        overfull_rule: Scaled::ZERO,
    }
}

/// `hpack(p, natural)`.
pub(crate) fn hpack_nat(list: NodeList) -> BoxNode {
    hpack(list, PackSpec::Natural, &quiet()).node
}

/// `hpack(p, w, exactly)`.
pub(crate) fn hpack_to(list: NodeList, w: Scaled) -> BoxNode {
    hpack(list, PackSpec::Exactly(w), &quiet()).node
}

/// `vpack(p, natural)`.
pub(crate) fn vpack_nat(list: NodeList) -> BoxNode {
    vpack(list, PackSpec::Natural, Scaled::MAX_DIMEN, &quiet()).node
}

/// A kern node of TeX's subtype `normal` (made by `new_kern`).
pub(crate) fn kern(w: Scaled) -> Node {
    Node::Kern(Kern {
        width: w,
        kind: KernKind::Font,
    })
}

/// One item after the first pass.
enum P1 {
    /// A noad: its (possibly changed) kind and its translation.
    Noad { kind: NoadKind, hlist: NodeList },
    /// A style change.
    Style(StyleCode),
    /// A node passed through.
    Node(Node),
}

/// The math typesetter: fonts, parameters and the current style.
pub(crate) struct Engine<'a, 'b> {
    pub fonts: &'a MathFonts,
    pub store: &'a FontStore,
    pub params: MathParams,
    pub text: Option<&'b mut TextFn<'a>>,
    pub warnings: Vec<MathWarning>,
    pub(crate) cur_style: StyleCode,
    pub(crate) cur_size: Size,
    pub(crate) cur_mu: Scaled,
}

impl<'a, 'b> Engine<'a, 'b> {
    pub fn new(
        fonts: &'a MathFonts,
        store: &'a FontStore,
        params: &'a MathParams,
        text: Option<&'b mut TextFn<'a>>,
    ) -> Self {
        let mut e = Engine {
            fonts,
            store,
            params: *params,
            text,
            warnings: Vec::new(),
            cur_style: StyleCode::T,
            cur_size: Size::Text,
            cur_mu: Scaled::ZERO,
        };
        e.set_style(StyleCode::T);
        e
    }

    // ---- §699–§718: parameters and helpers ---------------------------------

    /// §703: set `cur_size` and `cur_mu` from `cur_style`.
    pub(crate) fn set_style(&mut self, s: StyleCode) {
        self.cur_style = s;
        self.cur_size = size_of(s);
        self.cur_mu = Scaled(self.math_quad(self.cur_size).0 / 18);
    }

    pub(crate) fn fam_fnt(&self, fam: Fam, size: Size) -> Option<FontId> {
        self.fonts.font(fam, size)
    }

    pub(crate) fn mathsy(&self, n: usize, size: Size) -> Scaled {
        self.fam_fnt(Fam::SY, size)
            .map_or(Scaled::ZERO, |f| self.store.get(f).param(n))
    }

    pub(crate) fn mathex(&self, n: usize) -> Scaled {
        self.fam_fnt(Fam::EX, self.cur_size)
            .map_or(Scaled::ZERO, |f| self.store.get(f).param(n))
    }

    pub(crate) fn math_x_height(&self, s: Size) -> Scaled {
        self.mathsy(5, s)
    }
    pub(crate) fn math_quad(&self, s: Size) -> Scaled {
        self.mathsy(6, s)
    }
    pub(crate) fn axis_height(&self, s: Size) -> Scaled {
        self.mathsy(22, s)
    }
    pub(crate) fn default_rule_thickness(&self) -> Scaled {
        self.mathex(8)
    }

    /// A character node (`new_character`).
    pub(crate) fn glyph(&self, f: FontId, c: u8) -> Node {
        let m = self.store.get(f).char(u16::from(c));
        let (w, h, d) = m.map_or((Scaled::ZERO, Scaled::ZERO, Scaled::ZERO), |m| {
            (m.width, m.height, m.depth)
        });
        Node::Glyph(Glyph {
            font: f,
            ch: u16::from(c),
            width: w,
            height: h,
            depth: d,
        })
    }

    /// `fetch` (§722): the font and metrics of a math character, or `None`
    /// (with a warning) if the family or character does not exist.
    pub(crate) fn fetch(&mut self, a: MathChar) -> Option<(FontId, folio_layout::CharMetrics)> {
        let Some(f) = self.fam_fnt(a.fam, self.cur_size) else {
            self.warnings.push(MathWarning::UndefinedFamily {
                fam: a.fam.0,
                size: self.cur_size,
                ch: a.ch,
            });
            return None;
        };
        if let Some(m) = self.store.get(f).char(u16::from(a.ch)) {
            Some((f, *m))
        } else {
            self.warnings.push(MathWarning::MissingChar {
                font: self.store.get(f).name.clone(),
                ch: a.ch,
            });
            None
        }
    }

    /// `char_box` (§709).
    pub(crate) fn char_box(&self, f: FontId, c: u8) -> BoxNode {
        let m = self.store.get(f).char(u16::from(c)).copied();
        let (w, h, d) = m.map_or((Scaled::ZERO, Scaled::ZERO, Scaled::ZERO), |m| {
            (m.width + m.italic, m.height, m.depth)
        });
        BoxNode {
            width: w,
            height: h,
            depth: d,
            list: vec![self.glyph(f, c)],
            ..BoxNode::default()
        }
    }

    fn height_plus_depth(&self, f: FontId, c: u8) -> Scaled {
        self.store
            .get(f)
            .char(u16::from(c))
            .map_or(Scaled::ZERO, |m| m.height + m.depth)
    }

    /// `var_delimiter` (§706): the smallest variant of `d` of height plus
    /// depth at least `v`, centered on the axis of size `s`.
    pub(crate) fn var_delimiter(&self, d: DelimCode, s: Size, v: Scaled) -> Bx {
        let mut found: Option<(FontId, u8)> = None;
        let mut w = Scaled::ZERO;
        let mut ext = false;
        'search: for (z, x) in [(d.small_fam, d.small_ch), (d.large_fam, d.large_ch)] {
            if z.0 == 0 && x == 0 {
                continue;
            }
            let mut size = s as usize;
            loop {
                let sz = [Size::Text, Size::Script, Size::ScriptScript][size];
                if let Some(g) = self.fam_fnt(z, sz) {
                    let font = self.store.get(g);
                    let mut y = x;
                    while let Some(q) = font.char(u16::from(y)) {
                        if let Tag::Ext(_) = q.tag {
                            found = Some((g, y));
                            ext = true;
                            break 'search;
                        }
                        let u = q.height + q.depth;
                        if u > w {
                            found = Some((g, y));
                            w = u;
                            if u >= v {
                                break 'search;
                            }
                        }
                        match q.tag {
                            Tag::List(next) => y = next,
                            _ => break,
                        }
                    }
                }
                if size == 0 {
                    break;
                }
                size -= 1;
            }
        }
        let mut b = match found {
            Some((f, c)) if ext => self.extensible(f, c, v),
            Some((f, c)) => Bx::h(self.char_box(f, c)),
            None => Bx::h(BoxNode {
                width: self.params.null_delimiter_space,
                ..BoxNode::default()
            }),
        };
        b.b.shift = Scaled(half(b.b.height.0 - b.b.depth.0)) - self.axis_height(s);
        b
    }

    /// §713–§714: an extensible delimiter of total size at least `v`.
    fn extensible(&self, f: FontId, c: u8, v: Scaled) -> Bx {
        let font = self.store.get(f);
        let Some(Tag::Ext(i)) = font.char(u16::from(c)).map(|m| m.tag) else {
            return Bx::h(self.char_box(f, c));
        };
        let [top, mid, bot, rep] = font.exten.get(usize::from(i)).copied().unwrap_or([0; 4]);
        let u = self.height_plus_depth(f, rep);
        let mut w = Scaled::ZERO;
        let width = font
            .char(u16::from(rep))
            .map_or(Scaled::ZERO, |m| m.width + m.italic);
        for p in [bot, mid, top] {
            if p != 0 {
                w += self.height_plus_depth(f, p);
            }
        }
        let mut n = 0;
        if u > Scaled::ZERO {
            while w < v {
                w += u;
                n += 1;
                if mid != 0 {
                    w += u;
                }
            }
        }
        // the list is built bottom-up by prepending, so collect in reverse
        let mut parts: Vec<u8> = Vec::new();
        if bot != 0 {
            parts.push(bot);
        }
        for _ in 0..n {
            parts.push(rep);
        }
        if mid != 0 {
            parts.push(mid);
            for _ in 0..n {
                parts.push(rep);
            }
        }
        if top != 0 {
            parts.push(top);
        }
        let mut height = Scaled::ZERO;
        let mut list = Vec::with_capacity(parts.len());
        for &p in parts.iter().rev() {
            let cb = self.char_box(f, p);
            list.push(Node::HList(Arc::new(cb)));
        }
        if let Some(Node::HList(first)) = list.first() {
            height = first.height;
        }
        Bx::v(BoxNode {
            width,
            height,
            depth: w - height,
            list,
            ..BoxNode::default()
        })
    }

    /// `rebox` (§715): centers box `b` in a box of width `w`.
    pub(crate) fn rebox(&self, b: Bx, w: Scaled) -> Bx {
        if b.b.width != w && !b.b.list.is_empty() {
            let b = if b.vlist {
                hpack_nat(vec![b.into_node()])
            } else {
                b.b
            };
            let bw = b.width;
            let mut p = b.list;
            if p.len() == 1 && p[0].is_char() {
                let v = char_width_of(&p[0]);
                if v != bw {
                    p.push(kern(bw - v));
                }
            }
            let mut list = Vec::with_capacity(p.len() + 2);
            list.push(Node::glue(MathParams::ss_glue()));
            list.extend(p);
            list.push(Node::glue(MathParams::ss_glue()));
            Bx::h(hpack_to(list, w))
        } else {
            let mut b = b;
            b.b.width = w;
            b
        }
    }

    /// `overbar` (§705).
    fn overbar(b: Bx, k: Scaled, t: Scaled) -> Bx {
        let list = vec![kern(t), fraction_rule(t), kern(k), b.into_node()];
        Bx::v(vpack_nat(list))
    }

    // ---- §719–§721: clean_box ----------------------------------------------

    /// `clean_box` (§720): typesets a field in style `s` into a box with zero
    /// shift.
    pub(crate) fn clean_box(&mut self, p: &Field, s: StyleCode) -> Bx {
        let q: NodeList = match p {
            Field::Char(_) | Field::TextChar(_) => {
                let n = Noad::new(NoadKind::Ord, p.clone());
                self.sub_mlist(vec![Item::Noad(Box::new(n))], s)
            }
            Field::Box(b) => return self.clean_found(vec![b.clone()]),
            Field::MList(l) => self.sub_mlist(l.clone(), s),
            Field::Empty => return self.clean_found(vec![Bx::null().into_node()]),
        };
        self.clean_found(q)
    }

    /// Runs `mlist_to_hlist` on a subsidiary list and restores the style.
    pub(crate) fn sub_mlist(&mut self, l: MList, s: StyleCode) -> NodeList {
        let save = self.cur_style;
        let out = self.mlist_to_hlist(l, s, false);
        self.set_style(save);
        out
    }

    /// `found:` of `clean_box` plus §721 (simplify a trivial box).
    fn clean_found(&self, q: NodeList) -> Bx {
        let mut x = if q.is_empty() || q[0].is_char() {
            Bx::h(hpack_nat(q))
        } else if q.len() == 1 && box_shift(&q[0]) == Some(Scaled::ZERO) {
            // it's already clean
            Bx::from_node(
                q.into_iter()
                    .next()
                    .unwrap_or_else(|| Bx::null().into_node()),
            )
            .unwrap_or_else(Bx::null)
        } else {
            Bx::h(hpack_nat(q))
        };
        let l = &mut x.b.list;
        if l.len() == 2 && l[0].is_char() && matches!(l[1], Node::Kern(_)) {
            // unneeded italic correction (the width keeps it)
            l.pop();
        }
        x
    }

    // ---- §726–§767: mlist_to_hlist -----------------------------------------

    /// `mlist_to_hlist` (§726): converts `mlist` in style `style` to an
    /// hlist; with `penalties`, inserts `\binoppenalty`/`\relpenalty`.
    pub(crate) fn mlist_to_hlist(
        &mut self,
        mut mlist: MList,
        style: StyleCode,
        penalties: bool,
    ) -> NodeList {
        self.set_style(style);
        let mut out: Vec<P1> = Vec::with_capacity(mlist.len());
        // index in `out` of the previous noad (TeX's `r`) and its type
        let mut r: Option<usize> = None;
        let mut r_type = RType::Op;
        let mut max_h = Scaled::ZERO;
        let mut max_d = Scaled::ZERO;
        let mut i = 0;
        while i < mlist.len() {
            let item = std::mem::replace(&mut mlist[i], Item::NonScript);
            match item {
                Item::Style(s) => {
                    self.set_style(s);
                    out.push(P1::Style(s));
                    i += 1;
                    continue;
                }
                Item::Choice(c) => {
                    // §731: change the choice to a style node + the chosen list
                    let [d, t, s, ss] = *c;
                    let chosen = match self.cur_style.0 / 2 {
                        0 => d,
                        1 => t,
                        2 => s,
                        _ => ss,
                    };
                    let st = self.cur_style;
                    out.push(P1::Style(st));
                    mlist.splice(i + 1..=i, chosen);
                    i += 1;
                    continue;
                }
                Item::Text { nodes, scaled } => {
                    // amsmath's \text: a \mathchoice of hboxes at the style's size
                    let b = self.text_box(&nodes, scaled);
                    mlist[i] = Item::noad(NoadKind::Ord, Field::Box(b.into_node()));
                    continue;
                }
                Item::Deferred(d) => {
                    let items = self.resolve(*d);
                    mlist.splice(i..=i, items);
                    continue;
                }
                Item::MuGlue(g) => {
                    let g = math_glue(&g, self.cur_mu);
                    out.push(P1::Node(Node::glue(g)));
                    i += 1;
                    continue;
                }
                Item::MuKern(w) => {
                    let w = mu_mult(w, self.cur_mu);
                    out.push(P1::Node(Node::kern(w)));
                    i += 1;
                    continue;
                }
                Item::NonScript => {
                    out.push(P1::Node(Node::glue(Glue::ZERO)));
                    if self.cur_size != Size::Text {
                        if let Some(next) = mlist.get(i + 1) {
                            let gk = matches!(
                                next,
                                Item::MuGlue(_)
                                    | Item::MuKern(_)
                                    | Item::Node(Node::Glue(_) | Node::Kern(_))
                            );
                            if gk {
                                mlist.remove(i + 1);
                            }
                        }
                    }
                    i += 1;
                    continue;
                }
                Item::Node(n) => {
                    if let Node::Rule(rl) = &n {
                        if let Some(h) = rl.height {
                            max_h = max_h.max(h);
                        }
                        if let Some(d) = rl.depth {
                            max_d = max_d.max(d);
                        }
                    }
                    out.push(P1::Node(n));
                    i += 1;
                    continue;
                }
                Item::Noad(q) => {
                    let mut q = *q;
                    // §728: reswitch
                    let mut delta = Scaled::ZERO;
                    let mut done_hlist: Option<NodeList> = None;
                    let mut no_hlist = false;
                    loop {
                        match &q.kind {
                            NoadKind::Bin => {
                                if matches!(
                                    r_type,
                                    RType::Bin
                                        | RType::Op
                                        | RType::Rel
                                        | RType::Open
                                        | RType::Punct
                                        | RType::Left
                                ) {
                                    q.kind = NoadKind::Ord;
                                    continue;
                                }
                            }
                            NoadKind::Rel
                            | NoadKind::Close
                            | NoadKind::Punct
                            | NoadKind::Right { .. } => {
                                if r_type == RType::Bin {
                                    if let Some(P1::Noad { kind, .. }) =
                                        r.and_then(|r| out.get_mut(r))
                                    {
                                        *kind = NoadKind::Ord;
                                    }
                                }
                                if matches!(q.kind, NoadKind::Right { .. }) {
                                    no_hlist = true;
                                }
                            }
                            NoadKind::Left(_) => no_hlist = true,
                            NoadKind::Fraction(_) => {
                                done_hlist = Some(self.make_fraction(&mut q));
                            }
                            NoadKind::Op(_) => {
                                let (d, limits_box) = self.make_op(&mut q);
                                delta = d;
                                if let Some(v) = limits_box {
                                    done_hlist = Some(vec![v.into_node()]);
                                }
                            }
                            NoadKind::Ord => {
                                let act = make_ord(self, &mut q, mlist.get_mut(i + 1));
                                if act.delete_next && i + 1 < mlist.len() {
                                    mlist.remove(i + 1);
                                }
                                if let Some(it) = act.insert {
                                    mlist.insert(i + 1, it);
                                }
                                if act.restart {
                                    continue;
                                }
                            }
                            NoadKind::Open | NoadKind::Inner => {}
                            NoadKind::Radical(d) => {
                                let d = *d;
                                self.make_radical(&mut q, d);
                            }
                            NoadKind::Over => self.make_over(&mut q),
                            NoadKind::Under => self.make_under(&mut q, &mut delta),
                            NoadKind::Accent(a) => {
                                let a = *a;
                                self.make_math_accent(&mut q, a);
                            }
                            NoadKind::WideAccent { small, large } => {
                                // amsfonts: \@mathmeasure\z@\textstyle{#1},
                                // \ifdim\wd\z@>\tw@ em
                                let (small, large) = (*small, *large);
                                let save = self.cur_style;
                                let x = self.clean_box(&q.nucleus, StyleCode::T);
                                self.set_style(save);
                                let em = self.store.get(self.fonts.text_fonts[0]).quad();
                                let a = if x.b.width > em.mul_int(2)
                                    && self.fonts.has_family(Fam::MSB)
                                {
                                    large
                                } else {
                                    small
                                };
                                q.kind = NoadKind::Accent(a);
                                self.make_math_accent(&mut q, a);
                            }
                            NoadKind::Vcenter => self.make_vcenter(&mut q),
                        }
                        break;
                    }
                    let hlist = if no_hlist {
                        Vec::new()
                    } else if let Some(h) = done_hlist {
                        h
                    } else {
                        // §754: convert the nucleus and attach scripts
                        let p = self.nucleus_hlist(&q, &mut delta);
                        if q.sub.is_empty() && q.sup.is_empty() {
                            p
                        } else {
                            self.make_scripts(&q, p, delta)
                        }
                    };
                    if !no_hlist {
                        // check_dimensions
                        let (_, h, d) = measure(&hlist);
                        max_h = max_h.max(h);
                        max_d = max_d.max(d);
                    }
                    // done_with_noad
                    r_type = RType::of(&q.kind);
                    r = Some(out.len());
                    if r_type == RType::Right {
                        r_type = RType::Left;
                        self.set_style(style);
                    }
                    out.push(P1::Noad {
                        kind: q.kind,
                        hlist,
                    });
                    i += 1;
                }
            }
        }
        // §729: a final bin becomes ord
        if r_type == RType::Bin {
            if let Some(P1::Noad { kind, .. }) = r.and_then(|r| out.get_mut(r)) {
                *kind = NoadKind::Ord;
            }
        }
        self.second_pass(out, style, penalties, max_h, max_d)
    }

    /// The second pass (§760–§767): spacing, penalties, delimiters.
    fn second_pass(
        &mut self,
        out: Vec<P1>,
        style: StyleCode,
        penalties: bool,
        max_h: Scaled,
        max_d: Scaled,
    ) -> NodeList {
        let mut list = NodeList::new();
        let mut r_type: Option<RType> = None;
        self.set_style(style);
        let n = out.len();
        // the types of the items, for the penalty look-ahead
        let next_types: Vec<Option<RType>> = out
            .iter()
            .map(|p| match p {
                P1::Noad { kind, .. } => Some(RType::of(kind)),
                P1::Node(Node::Penalty(_)) => Some(RType::Penalty),
                _ => None,
            })
            .collect();
        for (idx, p) in out.into_iter().enumerate() {
            let (kind, hlist) = match p {
                P1::Style(s) => {
                    self.set_style(s);
                    continue;
                }
                P1::Node(nd) => {
                    list.push(nd);
                    continue;
                }
                P1::Noad { kind, hlist } => (kind, hlist),
            };
            let mut pen = folio_layout::scaled::INF_PENALTY;
            let mut hlist = hlist;
            let t = match &kind {
                NoadKind::Op(_) => RType::Op,
                NoadKind::Open => RType::Open,
                NoadKind::Close => RType::Close,
                NoadKind::Punct => RType::Punct,
                NoadKind::Inner => RType::Inner,
                NoadKind::Bin => {
                    pen = self.params.bin_op_penalty;
                    RType::Bin
                }
                NoadKind::Rel => {
                    pen = self.params.rel_penalty;
                    RType::Rel
                }
                NoadKind::Left(d) | NoadKind::Right { delim: d, .. } => {
                    let b = self.make_left_right(*d, style, max_d, max_h);
                    hlist = vec![b.into_node()];
                    if matches!(kind, NoadKind::Left(_)) {
                        RType::Open
                    } else {
                        RType::Close
                    }
                }
                _ => RType::Ord,
            };
            // §766: inter-element spacing
            if let Some(rt) = r_type {
                let code = SPACING[rt.index() * 8 + t.index()];
                let x = match code {
                    b'1' if self.cur_style < StyleCode::S => Some(GlueKind::ThinMuSkip),
                    b'2' => Some(GlueKind::ThinMuSkip),
                    b'3' if self.cur_style < StyleCode::S => Some(GlueKind::MedMuSkip),
                    b'4' if self.cur_style < StyleCode::S => Some(GlueKind::ThickMuSkip),
                    _ => None,
                };
                if let Some(k) = x {
                    let g = match k {
                        GlueKind::ThinMuSkip => self.params.thin_mu_skip,
                        GlueKind::MedMuSkip => self.params.med_mu_skip,
                        _ => self.params.thick_mu_skip,
                    };
                    list.push(Node::glue_kind(math_glue(&g, self.cur_mu), k));
                }
            }
            // §767
            list.extend(hlist);
            if penalties
                && idx + 1 < n
                && pen < folio_layout::scaled::INF_PENALTY
                && !matches!(
                    next_types.get(idx + 1),
                    Some(Some(RType::Penalty | RType::Rel))
                )
            {
                list.push(Node::Penalty(pen));
            }
            let t = if matches!(kind, NoadKind::Right { .. }) {
                RType::Open
            } else {
                t
            };
            r_type = Some(t);
        }
        list
    }

    /// The text callback for `\text`: an hbox at the current style's size.
    fn text_box(&mut self, nodes: &[NodeId], scaled: bool) -> Bx {
        let style = match self.cur_style.0 / 2 {
            0 => Style::Display,
            1 => Style::Text,
            2 => Style::Script,
            _ => Style::ScriptScript,
        };
        let req = TextRequest {
            nodes,
            style,
            size: if scaled {
                self.fonts.sizes[self.cur_size as usize]
            } else {
                self.fonts.sizes[0]
            },
        };
        if let Some(f) = self.text.as_mut() {
            // amsmath: \hbox{{..}}
            Bx::h(f(&req, self.store))
        } else {
            self.warnings.push(MathWarning::NoTextCallback);
            Bx::null()
        }
    }

    /// §755: the nucleus as an hlist (`p`), setting `delta` to the italic
    /// correction when a subscript follows.
    fn nucleus_hlist(&mut self, q: &Noad, delta: &mut Scaled) -> NodeList {
        match &q.nucleus {
            Field::Char(a) | Field::TextChar(a) => {
                let text_char = matches!(q.nucleus, Field::TextChar(_));
                let Some((f, m)) = self.fetch(*a) else {
                    return Vec::new();
                };
                *delta = m.italic;
                let mut p = vec![self.glyph(f, a.ch)];
                if text_char && self.store.get(f).space() != Scaled::ZERO {
                    *delta = Scaled::ZERO;
                }
                if q.sub.is_empty() && *delta != Scaled::ZERO {
                    p.push(kern(*delta));
                    *delta = Scaled::ZERO;
                }
                p
            }
            Field::Empty => Vec::new(),
            Field::Box(b) => vec![b.clone()],
            Field::MList(l) => {
                let st = self.cur_style;
                let h = self.sub_mlist(l.clone(), st);
                vec![Node::HList(Arc::new(hpack_nat(h)))]
            }
        }
    }

    /// `make_scripts` (§756).
    fn make_scripts(&mut self, q: &Noad, mut p: NodeList, delta: Scaled) -> NodeList {
        let (mut shift_up, mut shift_down);
        if p.first().is_some_and(Node::is_char) {
            shift_up = Scaled::ZERO;
            shift_down = Scaled::ZERO;
        } else {
            let (_, h, d) = measure(&p);
            let t = if self.cur_style < StyleCode::S {
                Size::Script
            } else {
                Size::ScriptScript
            };
            shift_up = h - self.mathsy(18, t);
            shift_down = d + self.mathsy(19, t);
        }
        let size = self.cur_size;
        let x = if q.sup.is_empty() {
            // §757
            let mut x = self.clean_box(&q.sub, self.cur_style.sub());
            x.b.width += self.params.script_space;
            if shift_down < self.mathsy(16, size) {
                shift_down = self.mathsy(16, size);
            }
            let clr = x.b.height - Scaled((self.math_x_height(size).0 * 4).abs() / 5);
            if shift_down < clr {
                shift_down = clr;
            }
            x.b.shift = shift_down;
            x
        } else {
            // §758
            let mut x = self.clean_box(&q.sup, self.cur_style.sup());
            x.b.width += self.params.script_space;
            let clr = if self.cur_style.is_cramped() {
                self.mathsy(15, size)
            } else if self.cur_style < StyleCode::T {
                self.mathsy(13, size)
            } else {
                self.mathsy(14, size)
            };
            if shift_up < clr {
                shift_up = clr;
            }
            let clr = x.b.depth + Scaled(self.math_x_height(size).0.abs() / 4);
            if shift_up < clr {
                shift_up = clr;
            }
            if q.sub.is_empty() {
                x.b.shift = -shift_up;
                x
            } else {
                // §759
                let mut y = self.clean_box(&q.sub, self.cur_style.sub());
                y.b.width += self.params.script_space;
                if shift_down < self.mathsy(17, size) {
                    shift_down = self.mathsy(17, size);
                }
                let mut clr = self.default_rule_thickness().mul_int(4)
                    - ((shift_up - x.b.depth) - (y.b.height - shift_down));
                if clr > Scaled::ZERO {
                    shift_down += clr;
                    clr =
                        Scaled((self.math_x_height(size).0 * 4).abs() / 5) - (shift_up - x.b.depth);
                    if clr > Scaled::ZERO {
                        shift_up += clr;
                        shift_down -= clr;
                    }
                }
                x.b.shift = delta;
                let k = (shift_up - x.b.depth) - (y.b.height - shift_down);
                let list = vec![x.into_node(), kern(k), y.into_node()];
                let mut v = Bx::v(vpack_nat(list));
                v.b.shift = shift_down;
                v
            }
        };
        p.push(x.into_node());
        p
    }

    /// `make_op` (§749): returns `delta` and, with limits, the final box.
    fn make_op(&mut self, q: &mut Noad) -> (Scaled, Option<Bx>) {
        let NoadKind::Op(lim) = q.kind else {
            return (Scaled::ZERO, None);
        };
        let mut limits = lim;
        if limits == Limits::Normal && self.cur_style < StyleCode::T {
            limits = Limits::Limits;
        }
        q.kind = NoadKind::Op(limits);
        let mut delta = Scaled::ZERO;
        if let Field::Char(a) | Field::TextChar(a) = q.nucleus {
            let mut a = a;
            if let Some((f, m)) = self.fetch(a) {
                let mut m = m;
                if self.cur_style < StyleCode::T {
                    if let Tag::List(c) = m.tag {
                        if let Some(i) = self.store.get(f).char(u16::from(c)) {
                            a.ch = c;
                            m = *i;
                        }
                    }
                }
                delta = m.italic;
                let nuc = Field::Char(a);
                let st = self.cur_style;
                let mut x = self.clean_box(&nuc, st);
                if !q.sub.is_empty() && limits != Limits::Limits {
                    x.b.width -= delta; // remove italic correction
                }
                x.b.shift =
                    Scaled(half(x.b.height.0 - x.b.depth.0)) - self.axis_height(self.cur_size);
                q.nucleus = Field::Box(x.into_node());
            } else {
                q.nucleus = Field::Empty;
            }
        }
        if limits != Limits::Limits {
            return (delta, None);
        }
        // §750
        let st = self.cur_style;
        let x = self.clean_box(&q.sup, st.sup());
        let y = self.clean_box(&q.nucleus, st);
        let z = self.clean_box(&q.sub, st.sub());
        let mut w = y.b.width;
        w = w.max(x.b.width);
        w = w.max(z.b.width);
        let mut x = self.rebox(x, w);
        let y = self.rebox(y, w);
        let mut z = self.rebox(z, w);
        x.b.shift = Scaled(half(delta.0));
        z.b.shift = -x.b.shift;
        let mut height = y.b.height;
        let mut depth = y.b.depth;
        // §751
        let mut list = NodeList::new();
        if !q.sup.is_empty() {
            let mut shift_up = self.mathex(11) - x.b.depth;
            if shift_up < self.mathex(9) {
                shift_up = self.mathex(9);
            }
            height += self.mathex(13) + x.b.height + x.b.depth + shift_up;
            list.push(kern(self.mathex(13)));
            list.push(x.into_node());
            list.push(kern(shift_up));
        }
        list.push(y.into_node());
        if !q.sub.is_empty() {
            let mut shift_down = self.mathex(12) - z.b.height;
            if shift_down < self.mathex(10) {
                shift_down = self.mathex(10);
            }
            depth += self.mathex(13) + z.b.height + z.b.depth + shift_down;
            list.push(kern(shift_down));
            list.push(z.into_node());
            list.push(kern(self.mathex(13)));
        }
        let v = BoxNode {
            width: w,
            height,
            depth,
            list,
            ..BoxNode::default()
        };
        (delta, Some(Bx::v(v)))
    }

    /// `make_fraction` (§743).
    fn make_fraction(&mut self, q: &mut Noad) -> NodeList {
        let NoadKind::Fraction(fr) = &mut q.kind else {
            return Vec::new();
        };
        let fr: &mut Fraction = fr;
        let thickness = fr
            .thickness
            .unwrap_or_else(|| self.default_rule_thickness());
        fr.thickness = Some(thickness);
        let num = std::mem::take(&mut fr.num);
        let den = std::mem::take(&mut fr.denom);
        let (left, right) = (fr.left, fr.right);
        let st = self.cur_style;
        let size = self.cur_size;
        // §744
        let mut x = self.clean_box(&num, st.num());
        let mut z = self.clean_box(&den, st.denom());
        if x.b.width < z.b.width {
            x = self.rebox(x, z.b.width);
        } else {
            z = self.rebox(z, x.b.width);
        }
        let (mut shift_up, mut shift_down);
        if st < StyleCode::T {
            shift_up = self.mathsy(8, size);
            shift_down = self.mathsy(11, size);
        } else {
            shift_down = self.mathsy(12, size);
            shift_up = if thickness == Scaled::ZERO {
                self.mathsy(10, size)
            } else {
                self.mathsy(9, size)
            };
        }
        let axis = self.axis_height(size);
        let drt = self.default_rule_thickness();
        if thickness == Scaled::ZERO {
            // §745
            let clr = if st < StyleCode::T {
                drt.mul_int(7)
            } else {
                drt.mul_int(3)
            };
            let delta = half((clr - ((shift_up - x.b.depth) - (z.b.height - shift_down))).0);
            if delta > 0 {
                shift_up += Scaled(delta);
                shift_down += Scaled(delta);
            }
        } else {
            // §746
            let clr = if st < StyleCode::T {
                thickness.mul_int(3)
            } else {
                thickness
            };
            let delta = Scaled(half(thickness.0));
            let delta1 = clr - ((shift_up - x.b.depth) - (axis + delta));
            let delta2 = clr - ((axis - delta) - (z.b.height - shift_down));
            if delta1 > Scaled::ZERO {
                shift_up += delta1;
            }
            if delta2 > Scaled::ZERO {
                shift_down += delta2;
            }
        }
        // §747
        let height = shift_up + x.b.height;
        let depth = z.b.depth + shift_down;
        let width = x.b.width;
        let mut list = Vec::with_capacity(5);
        if thickness == Scaled::ZERO {
            let k = (shift_up - x.b.depth) - (z.b.height - shift_down);
            list.push(x.into_node());
            list.push(kern(k));
            list.push(z.into_node());
        } else {
            let delta = Scaled(half(thickness.0));
            let k1 = (shift_up - x.b.depth) - (axis + delta);
            let k2 = (axis - delta) - (z.b.height - shift_down);
            list.push(x.into_node());
            list.push(kern(k1));
            list.push(fraction_rule(thickness));
            list.push(kern(k2));
            list.push(z.into_node());
        }
        let v = BoxNode {
            width,
            height,
            depth,
            list,
            ..BoxNode::default()
        };
        // §748
        let delta = if st < StyleCode::T {
            self.mathsy(20, size)
        } else {
            self.mathsy(21, size)
        };
        let l = self.var_delimiter(left, size, delta);
        let r = self.var_delimiter(right, size, delta);
        vec![Node::HList(Arc::new(hpack_nat(vec![
            l.into_node(),
            Node::VList(Arc::new(v)),
            r.into_node(),
        ])))]
    }

    /// `make_radical` (§737).
    fn make_radical(&mut self, q: &mut Noad, d: DelimCode) {
        let st = self.cur_style;
        let x = self.clean_box(&q.nucleus, st.cramped());
        let drt = self.default_rule_thickness();
        let mut clr = if st < StyleCode::T {
            drt + Scaled(self.math_x_height(self.cur_size).0.abs() / 4)
        } else {
            drt + Scaled(drt.0.abs() / 4)
        };
        let mut y = self.var_delimiter(d, self.cur_size, x.b.height + x.b.depth + clr + drt);
        let delta = y.b.depth - (x.b.height + x.b.depth + clr);
        if delta > Scaled::ZERO {
            clr += Scaled(half(delta.0));
        }
        y.b.shift = -(x.b.height + clr);
        let yh = y.b.height;
        let ob = Self::overbar(x, clr, yh);
        let b = hpack_nat(vec![y.into_node(), ob.into_node()]);
        q.nucleus = Field::Box(Node::HList(Arc::new(b)));
    }

    /// `make_over` (§734).
    fn make_over(&mut self, q: &mut Noad) {
        let st = self.cur_style;
        let x = self.clean_box(&q.nucleus, st.cramped());
        let t = self.default_rule_thickness();
        let b = Self::overbar(x, t.mul_int(3), t);
        q.nucleus = Field::Box(b.into_node());
    }

    /// `make_under` (§735).
    fn make_under(&mut self, q: &mut Noad, _delta: &mut Scaled) {
        let st = self.cur_style;
        let x = self.clean_box(&q.nucleus, st);
        let t = self.default_rule_thickness();
        let xh = x.b.height;
        let list = vec![x.into_node(), kern(t.mul_int(3)), fraction_rule(t)];
        let mut y = vpack_nat(list);
        let delta = y.height + y.depth + t;
        y.height = xh;
        y.depth = delta - y.height;
        q.nucleus = Field::Box(Node::VList(Arc::new(y)));
    }

    /// `make_vcenter` (§736).
    fn make_vcenter(&mut self, q: &mut Noad) {
        if let Field::MList(_) = &q.nucleus {
            // `\vcenter{..}` of text material (a `TextRequest`): its box in a vbox
            let x = self.clean_box(&q.nucleus, self.cur_style);
            let v = vpack_nat(vec![x.into_node()]);
            q.nucleus = Field::Box(Node::VList(Arc::new(v)));
        }
        if let Field::Box(Node::VList(v)) = &mut q.nucleus {
            let v = Arc::make_mut(v);
            let delta = v.height + v.depth;
            v.height = self.axis_height(self.cur_size) + Scaled(half(delta.0));
            v.depth = delta - v.height;
        }
    }

    /// `make_math_accent` (§738).
    fn make_math_accent(&mut self, q: &mut Noad, a: MathChar) {
        let Some((f, i)) = self.fetch(a) else {
            return;
        };
        let mut c = a.ch;
        let mut i = i;
        // §741: the amount of skew
        let mut s = Scaled::ZERO;
        if let Field::Char(n) = q.nucleus {
            if let Some((nf, _)) = self.fetch(n) {
                let font = self.store.get(nf);
                if font.skew_char >= 0 && font.skew_char <= 255 {
                    if let Some(k) = skew_kern(font, n.ch, font.skew_char as u16) {
                        s = k;
                    }
                }
            }
        }
        let st = self.cur_style;
        let mut x = self.clean_box(&q.nucleus, st.cramped());
        let w = x.b.width;
        let mut h = x.b.height;
        // §740: switch to a larger accent
        let font = self.store.get(f);
        while let Tag::List(y) = i.tag {
            let Some(ni) = font.char(u16::from(y)) else {
                break;
            };
            if ni.width > w {
                break;
            }
            c = y;
            i = *ni;
        }
        let x_height = font.x_height();
        let mut delta = if h < x_height { h } else { x_height };
        if (!q.sup.is_empty() || !q.sub.is_empty()) && matches!(q.nucleus, Field::Char(_)) {
            // §742: swap the scripts into box x
            let inner = Noad {
                kind: NoadKind::Ord,
                nucleus: q.nucleus.clone(),
                sup: std::mem::take(&mut q.sup),
                sub: std::mem::take(&mut q.sub),
            };
            q.nucleus = Field::MList(vec![Item::Noad(Box::new(inner))]);
            x = self.clean_box(&q.nucleus, st);
            delta = delta + x.b.height - h;
            h = x.b.height;
        }
        let mut y = self.char_box(f, c);
        y.shift = s + Scaled(half((w - y.width).0));
        y.width = Scaled::ZERO;
        let xw = x.b.width;
        let list = vec![Node::HList(Arc::new(y)), kern(-delta), x.into_node()];
        let mut y = vpack_nat(list);
        y.width = xw;
        if y.height < h {
            // §739
            y.list.insert(0, kern(h - y.height));
            y.height = h;
        }
        q.nucleus = Field::Box(Node::VList(Arc::new(y)));
    }

    /// `make_left_right` (§762).
    fn make_left_right(
        &mut self,
        d: DelimCode,
        style: StyleCode,
        max_d: Scaled,
        max_h: Scaled,
    ) -> Bx {
        self.set_style(style);
        let mut delta2 = max_d + self.axis_height(self.cur_size);
        let mut delta1 = max_h + max_d - delta2;
        if delta2 > delta1 {
            delta1 = delta2;
        }
        let mut delta = Scaled((delta1.0 / 500) * self.params.delimiter_factor);
        delta2 = delta1 + delta1 - self.params.delimiter_shortfall;
        if delta < delta2 {
            delta = delta2;
        }
        self.var_delimiter(d, self.cur_size, delta)
    }
}

/// What `make_ord`'s lig/kern step asks the caller to do (§752–§753).
#[derive(Default)]
struct OrdAction {
    /// Insert this item after `q` (a kern, or a ligature's new noad).
    insert: Option<Item>,
    /// The ligature consumed the next noad.
    delete_next: bool,
    /// `goto restart`.
    restart: bool,
}

/// `make_ord` (§752): ligatures and kerns between adjacent characters of
/// the same family.
#[allow(clippy::needless_pass_by_value)] // `next` is TeX's `link(q)`
fn make_ord(e: &mut Engine<'_, '_>, q: &mut Noad, next: Option<&mut Item>) -> OrdAction {
    let none = OrdAction::default();
    if !q.sub.is_empty() || !q.sup.is_empty() {
        return none;
    }
    let Field::Char(a) = q.nucleus else {
        return none;
    };
    let Some(Item::Noad(p)) = next else {
        return none;
    };
    let p_ok = matches!(
        p.kind,
        NoadKind::Ord
            | NoadKind::Op(_)
            | NoadKind::Bin
            | NoadKind::Rel
            | NoadKind::Open
            | NoadKind::Close
            | NoadKind::Punct
    );
    let Field::Char(b) = p.nucleus else {
        return none;
    };
    if !p_ok || b.fam != a.fam {
        return none;
    }
    q.nucleus = Field::TextChar(a);
    let Some((f, m)) = e.fetch(a) else {
        return none;
    };
    let Tag::LigKern(_) = m.tag else {
        return none;
    };
    let font = e.store.get(f);
    let Some(i) = font.lig_kern_for(u16::from(a.ch), u16::from(b.ch)) else {
        return none;
    };
    if i.op >= folio_layout::font::KERN_FLAG {
        return OrdAction {
            insert: Some(Item::Node(kern(font.kern_of(i)))),
            ..OrdAction::default()
        };
    }
    // §753: a ligature
    let mut act = OrdAction::default();
    match i.op {
        1 | 5 => q.nucleus = Field::TextChar(MathChar { ch: i.rem, ..a }),
        2 | 6 => p.nucleus = Field::Char(MathChar { ch: i.rem, ..b }),
        3 | 7 | 11 => {
            let r = MathChar { ch: i.rem, ..a };
            let nucleus = if i.op < 11 {
                Field::Char(r)
            } else {
                Field::TextChar(r)
            };
            act.insert = Some(Item::noad(NoadKind::Ord, nucleus));
        }
        _ => {
            q.nucleus = Field::TextChar(MathChar { ch: i.rem, ..a });
            q.sub = std::mem::take(&mut p.sub);
            q.sup = std::mem::take(&mut p.sup);
            act.delete_next = true;
        }
    }
    if i.op <= 3 {
        if let Field::TextChar(c) = q.nucleus {
            q.nucleus = Field::Char(c);
        }
        act.restart = true;
    }
    act
}

/// The skew kern between `c` and the skew character (§741).
fn skew_kern(font: &folio_layout::Font, c: u8, skew: u16) -> Option<Scaled> {
    let i = font.lig_kern_for(u16::from(c), skew)?;
    (i.op >= folio_layout::font::KERN_FLAG).then(|| font.kern_of(i))
}

/// `fraction_rule` (§704).
pub(crate) fn fraction_rule(t: Scaled) -> Node {
    Node::Rule(Rule {
        width: None,
        height: Some(t),
        depth: Some(Scaled::ZERO),
    })
}

fn char_width_of(n: &Node) -> Scaled {
    match n {
        Node::Glyph(g) => g.width,
        Node::Ligature(l) => l.glyph.width,
        _ => Scaled::ZERO,
    }
}

fn box_shift(n: &Node) -> Option<Scaled> {
    match n {
        Node::HList(b) | Node::VList(b) => Some(b.shift),
        _ => None,
    }
}

/// The size for a style (§703).
pub(crate) fn size_of(s: StyleCode) -> Size {
    match s.size() {
        0 => Size::Text,
        1 => Size::Script,
        _ => Size::ScriptScript,
    }
}

/// Noad types as TeX's `r_type`/`t` (`ord_noad`..`inner_noad`, left, right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RType {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
    Left,
    Right,
    Penalty,
}

impl RType {
    fn of(k: &NoadKind) -> RType {
        match k {
            NoadKind::Op(_) => RType::Op,
            NoadKind::Bin => RType::Bin,
            NoadKind::Rel => RType::Rel,
            NoadKind::Open => RType::Open,
            NoadKind::Close => RType::Close,
            NoadKind::Punct => RType::Punct,
            NoadKind::Inner => RType::Inner,
            NoadKind::Left(_) => RType::Left,
            NoadKind::Right { .. } => RType::Right,
            _ => RType::Ord,
        }
    }
    fn index(self) -> usize {
        match self {
            RType::Ord => 0,
            RType::Op => 1,
            RType::Bin => 2,
            RType::Rel => 3,
            RType::Open | RType::Left => 4,
            RType::Close | RType::Right => 5,
            RType::Punct => 6,
            RType::Inner | RType::Penalty => 7,
        }
    }
}

/// TeX's `math_spacing` string (§764), rows = left type, columns = right.
const SPACING: &[u8; 64] = b"02340001\
22*40001\
33**3**3\
44*04004\
00*00000\
02340001\
11*11111\
12341011";
