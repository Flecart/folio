//! Horizontal material: paragraphs under construction, text encoding, boxes,
//! footnotes, references and links.

use super::{hbox_nat, hbox_to, vbox_nat, Engine, VItem};
use crate::class;
use crate::encoding::{encode, Encoding, Glyphs};
use crate::tree::{BoxKind, Node, ParDecl, RefKind, Size};
use folio_layout::{
    break_paragraph, make_insert, BoxNode, FontId, FontStore, Glue, Glyph, HListBuilder, ImageNode,
    Kern, KernKind, Node as LNode, NodeList, Order, ParParams, Rule, Scaled, TextParams, Whatsit,
    FOOTINS, FOOTINS_B,
};
use std::sync::Arc;

/// One horizontal item, recorded with its font so that the hlist can be built once
/// all fonts are loaded.
#[derive(Clone, Debug, Hash)]
pub enum HItem {
    /// A character of a font.
    Char(FontId, u16),
    /// Interword space in a font.
    Space(FontId),
    /// `\ `
    CtrlSpace(FontId),
    /// `~`
    Tie(FontId),
    /// Set the space factor.
    Sf(i32),
    /// `\spaceskip` and `\xspaceskip` (when set) for the next `Space` only.
    Skips(Option<Glue>, Option<Glue>),
    /// A finished node.
    Node(LNode),
}

/// A paragraph (or LR box) under construction.
#[derive(Clone, Debug, Default, Hash)]
pub struct Par {
    /// Items.
    pub items: Vec<HItem>,
    /// Hyphenation language at the start.
    pub lang: u8,
    /// Hyphen minima.
    pub mins: (u8, u8),
    /// The paragraph starts after a heading (club penalty 10000).
    pub club: bool,
    /// microtype's `item` patch (`\@item`'s `\leftprotrusion`, SPEC §6.2): the first
    /// character after a list label gets a kern of its left protrusion.
    pub left_protrude: bool,
}

impl Par {
    /// An empty paragraph.
    pub fn new(_is_par: bool) -> Par {
        Par::default()
    }

    fn last_char(&self) -> Option<(FontId, u16)> {
        match self.items.last() {
            Some(HItem::Char(f, c)) => Some((*f, *c)),
            _ => None,
        }
    }
}

/// Builds an hlist from recorded items; `french` is `\frenchspacing` (SPEC §6.1: the
/// punctuation's space factor codes are 1000).
pub fn build_hlist(fonts: &FontStore, items: Vec<HItem>, in_par: bool, french: bool) -> NodeList {
    let first = items
        .iter()
        .find_map(|i| match i {
            HItem::Char(f, _) | HItem::Space(f) | HItem::CtrlSpace(f) | HItem::Tie(f) => Some(*f),
            _ => None,
        })
        .unwrap_or(FontId(0));
    if fonts.is_empty() {
        return items
            .into_iter()
            .filter_map(|i| match i {
                HItem::Node(n) => Some(n),
                _ => None,
            })
            .collect();
    }
    let sfcodes = if french {
        folio_layout::SfCodes::latex().french()
    } else {
        folio_layout::SfCodes::latex()
    };
    let params = TextParams {
        hyphen_discs: in_par,
        sfcodes,
        ..TextParams::default()
    };
    let mut b = HListBuilder::new(fonts, first, params);
    let mut skips = false;
    for it in items {
        match it {
            HItem::Char(f, c) => {
                b.set_font(f);
                b.char(c);
            }
            HItem::Space(f) => {
                b.set_font(f);
                b.space();
                if skips {
                    b.set_space_skips(None, None);
                    skips = false;
                }
            }
            HItem::Skips(a, x) => {
                b.set_space_skips(a, x);
                skips = true;
            }
            HItem::CtrlSpace(f) => {
                b.set_font(f);
                b.control_space();
            }
            HItem::Tie(f) => {
                b.set_font(f);
                b.tie();
            }
            HItem::Sf(s) => b.set_space_factor(s),
            HItem::Node(n) => b.push(n),
        }
    }
    b.finish()
}

pub(crate) fn glyph(fonts: &FontStore, f: FontId, c: u16) -> Option<Glyph> {
    let m = fonts.get(f).char(c)?;
    Some(Glyph {
        font: f,
        ch: c,
        width: m.width,
        height: m.height,
        depth: m.depth,
    })
}

impl Engine<'_> {
    /// Starts a paragraph if none is open (TeX's `new_graf`).
    pub(crate) fn ensure_par(&mut self) {
        if self.ctx.last().is_none_or(|c| c.par.is_some()) {
            return;
        }
        let (lang, mins) = (self.st().lang, self.hyphen_mins());
        let parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let indent_w = self.register("parindent").map_or(Scaled::ZERO, |g| g.width);
        let resume = std::mem::take(&mut self.resume_after_display);
        let resume_club = resume && std::mem::take(&mut self.resume_club);
        let c = self.ctx.last_mut().expect("checked above");
        c.mp_top = false;
        let main = matches!(c.kind, super::CtxKind::Main);
        if resume {
            c.no_indent_next = true;
        } else if main || !c.v.items.is_empty() {
            c.v.items.push(VItem::N(LNode::glue_kind(
                parskip,
                folio_layout::GlueKind::ParSkip,
            )));
        }
        let mut par = Par::new(true);
        par.lang = lang;
        par.mins = mins;
        par.club = std::mem::take(&mut c.club_next) || resume_club;
        c.nobreak = false;
        let no_indent = std::mem::take(&mut c.no_indent_next) || std::mem::take(&mut c.endpe);
        if let Some(label) = c.label.take() {
            par.items.push(HItem::Node(label));
            par.items.push(HItem::Node(LNode::Penalty(0)));
            par.left_protrude = true;
        } else if !no_indent {
            par.items.push(HItem::Node(LNode::empty_hbox(indent_w)));
        }
        if let Some(r) = c.runin.take() {
            par.items.extend(r);
        }
        if lang != 0 {
            par.items
                .push(HItem::Node(LNode::Whatsit(Box::new(Whatsit::Language {
                    lang,
                    left_min: mins.0,
                    right_min: mins.1,
                }))));
        }
        c.par = Some(par);
    }

    /// Starts a paragraph without indentation (`\noindent`).
    pub(crate) fn noindent(&mut self) {
        if self.cur_par().is_none() {
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
        }
    }

    pub(crate) fn push_item(&mut self, it: HItem) {
        self.ensure_par();
        let kern = match &it {
            HItem::Char(f, c) if self.cur_par().is_some_and(|p| p.left_protrude) => {
                Some(self.left_protrusion(*f, *c))
            }
            _ => None,
        };
        if let Some(p) = self.cur_par() {
            if p.left_protrude {
                match &it {
                    // zero-width material before the first character (colour, anchors)
                    HItem::Sf(_)
                    | HItem::Skips(..)
                    | HItem::Space(_)
                    | HItem::Node(LNode::Whatsit(_)) => {}
                    _ => p.left_protrude = false,
                }
            }
            if let Some(k) = kern.filter(|k| *k != Scaled::ZERO) {
                p.items.push(HItem::Node(LNode::kern(k)));
            }
            p.items.push(it);
        }
    }

    /// microtype's `\leftprotrusion` before character `c` of font `f`: minus its left
    /// protrusion (pdfTeX's `char_pw`: `\lpcode` thousandths of the font's quad), as an
    /// explicit kern; zero without protrusion codes (SPEC §6.2).
    pub(crate) fn left_protrusion(&self, f: FontId, c: u16) -> Scaled {
        let glyph = LNode::Glyph(Glyph {
            font: f,
            ch: c,
            width: Scaled::ZERO,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
        });
        Scaled(-folio_layout::microtype::char_pw(
            &self.fonts,
            Some(&glyph),
            0,
        ))
    }

    pub(crate) fn push_node(&mut self, n: LNode) {
        self.push_item(HItem::Node(n));
    }

    /// The paragraph parameters for the current state.
    pub(crate) fn par_params(&mut self) -> ParParams {
        let mut p = ParParams::latex_article_10pt();
        p.hsize = self.line_width();
        let left = self.left_margin();
        if left != Scaled::ZERO {
            p.par_shape = vec![(left, p.hsize)];
        }
        let fil = Glue {
            stretch: Scaled::pt(1),
            stretch_order: Order::Fil,
            ..Glue::ZERO
        };
        match self.st().align {
            ParDecl::Centering => {
                p.left_skip = fil;
                p.right_skip = fil;
                p.par_fill_skip = Glue::ZERO;
                p.final_hyphen_demerits = 0;
            }
            ParDecl::RaggedRight => {
                p.right_skip = fil;
            }
            ParDecl::RaggedLeft => {
                p.left_skip = fil;
                p.par_fill_skip = Glue::ZERO;
            }
            ParDecl::Justified => {}
        }
        if let Some(g) = self.st().lengths.get("leftskip") {
            p.left_skip = *g;
        }
        if let Some(g) = self.st().lengths.get("rightskip") {
            p.right_skip = *g;
        }
        p.baseline_skip = self.baselineskip();
        let (l, r) = self.hyphen_mins();
        p.left_hyphen_min = l;
        p.right_hyphen_min = r;
        p.language = self.st().lang;
        if let Some(es) = self.st().sloppy {
            p.tolerance = 9999;
            p.emergency_stretch = es;
        }
        // integer parameters set with TeX's syntax (`#name`, in sp; SPEC §5.1)
        let int = |e: &Self, n: &str| e.st().lengths.get(n).map(|g| g.width.0);
        let fields: [(&str, &mut i32); 10] = [
            ("#tolerance", &mut p.tolerance),
            ("#pretolerance", &mut p.pretolerance),
            ("#looseness", &mut p.looseness),
            ("#hyphenpenalty", &mut p.hyphen_penalty),
            ("#exhyphenpenalty", &mut p.ex_hyphen_penalty),
            ("#clubpenalty", &mut p.club_penalty),
            ("#widowpenalty", &mut p.widow_penalty),
            ("#brokenpenalty", &mut p.broken_penalty),
            ("#linepenalty", &mut p.line_penalty),
            ("#interlinepenalty", &mut p.inter_line_penalty),
        ];
        for (n, f) in fields {
            if let Some(v) = int(self, n) {
                *f = v;
            }
        }
        if let Some(g) = self.st().lengths.get("#emergencystretch") {
            p.emergency_stretch = g.width;
        }
        p
    }

    /// Ends the current paragraph (`\par`): line breaking and vertical list.
    pub(crate) fn par_end(&mut self) {
        let Some(c) = self.ctx.last_mut() else { return };
        if matches!(c.kind, super::CtxKind::HBox) {
            return;
        }
        let Some(par) = c.par.take() else {
            // `\par` ends the empty paragraph TeX resumes after a display
            self.resume_after_display = false;
            return;
        };
        let mut params = self.par_params();
        params.language = par.lang;
        params.left_hyphen_min = par.mins.0;
        params.right_hyphen_min = par.mins.1;
        if par.club {
            params.club_penalty = 10_000;
        }
        if self.before_display {
            self.resume_club = par.club;
            params.widow_penalty = self
                .st()
                .lengths
                .get("#displaywidowpenalty")
                .map_or(50, |g| g.width.0);
        }
        if let Some(g) = self.pending_parfill {
            params.par_fill_skip = g;
        }
        if let Some(v) = self.par_override.take() {
            params.inter_line_penalty = v.inter_line;
            if v.raggedright {
                params.right_skip = Glue {
                    stretch: Scaled::pt(1),
                    stretch_order: Order::Fil,
                    ..Glue::ZERO
                };
            }
            if let Some(h) = v.hang {
                params.hang_indent = h;
            }
        }
        let mut items = par.items;
        // TeX §1096: a paragraph ending in glue loses it; anchors folio records at the end
        // (a `\refstepcounter` of the environment that ends it) are not material LaTeX
        // has there, so the space before them goes too
        let mut anchors = Vec::new();
        while let Some(HItem::Node(LNode::Whatsit(w))) = items.last() {
            if !matches!(**w, Whatsit::Dest { .. }) {
                break;
            }
            anchors.extend(items.pop());
        }
        while matches!(items.last(), Some(HItem::Space(_) | HItem::CtrlSpace(_))) {
            items.pop();
        }
        items.extend(anchors.into_iter().rev());
        // floats met in a paragraph of the main list wait for its end, not for the end of
        // a paragraph inside the next float's body or a footnote
        let main = self.is_main();
        let mut pending_floats = if main {
            std::mem::take(&mut self.pending_floats)
        } else {
            Vec::new()
        };
        let pending_vspace = std::mem::take(&mut self.pending_vspace);
        if items.is_empty() {
            for f in pending_floats {
                self.vitem(VItem::Float(f));
            }
            return;
        }
        let list = build_hlist(&self.fonts, items, true, self.doc.settings.french_spacing);
        // wrapfig (SPEC §5.8): narrowed lines and the figure before the first line
        let mut wrapped = false;
        if self.is_main() {
            let left = params.par_shape.first().map_or(Scaled::ZERO, |s| s.0);
            if let Some((shape, fig)) = self.wrap_shape(params.hsize, left) {
                params.par_shape = shape;
                wrapped = true;
                if let Some((f, size, min_room)) = fig {
                    // wrapfig's \WF@putfigmaybe: the page builder breaks the page here
                    // if the figure does not fit and little room is left (pages.rs)
                    let m = self.marker(super::PageMarker::WrapFigure { size, min_room });
                    self.vpush(m);
                    self.vpush(f.into_hlist());
                }
            }
        }
        let para = if let Some(o) = self.mt_opts {
            // microtype: \pdfprotrudechars=2, \pdfadjustspacing=2 (SPEC §6.2)
            let mt = folio_layout::MtParams {
                protrude_chars: if o.protrusion { 2 } else { 0 },
                adjust_spacing: if o.expansion { 2 } else { 0 },
            };
            folio_layout::break_paragraph_mt(list, &params, mt, &mut self.fonts, Some(&self.hyph))
        } else {
            break_paragraph(list, &params, &self.fonts, Some(&self.hyph))
        };
        if wrapped {
            self.wrap_consume(para.lines.len());
        }
        let bskip = params.baseline_skip;
        for line in para.lines {
            let line_depth = line.hbox.depth;
            self.append_box(line.hbox, bskip);
            let depth = line_depth;
            for m in line.migrated {
                match m {
                    LNode::Insert(i) if i.class == super::pages::MARGIN => {
                        self.vpush(super::margin_box(*i, depth));
                    }
                    LNode::Insert(i) if i.class == super::pages::FLOAT_ANCHOR => {
                        // the float ended in this line: it is placed here (§F.11.2)
                        let f = usize::try_from(i.float_cost).unwrap_or(usize::MAX);
                        if let Some(k) = pending_floats.iter().position(|&g| g == f) {
                            pending_floats.remove(k);
                            self.vitem(VItem::Float(f));
                        }
                    }
                    LNode::Insert(i) if i.class == super::pages::VADJUST => {
                        // \vadjust material: after the line, \prevdepth unchanged
                        let pd = self.ctx_prev_depth();
                        for n in i.list {
                            self.vpush(n);
                        }
                        self.set_ctx_prev_depth(pd);
                    }
                    m => self.vpush(m),
                }
            }
            if line.penalty_after != 0 {
                self.vpush(LNode::Penalty(line.penalty_after));
            }
        }
        for g in pending_vspace {
            self.vpush(LNode::glue(g));
        }
        for f in pending_floats {
            self.vitem(VItem::Float(f));
        }
    }

    /// Text in the current font (encoding, ligatures, accents).
    pub(crate) fn text(&mut self, s: &str) {
        if self.sync_pending.is_some() && s.chars().any(|c| !c.is_whitespace()) {
            if let Some(off) = self.sync_pending.take() {
                // in the paragraph the text starts, right before its first glyph (SPEC §9.4)
                self.push_node(LNode::Whatsit(Box::new(folio_layout::Whatsit::Source(off))));
            }
        }
        let font = self.font();
        let enc = self.enc;
        for ch in s.chars() {
            if ch == '\u{a0}' {
                // a no-break space is `~` (\nobreak\ ), not the slot-32 glyph
                self.push_item(HItem::Tie(font));
                continue;
            }
            if ch.is_whitespace() {
                self.space();
                continue;
            }
            if ch == '\u{ad}' {
                let f = self.fonts.get(font);
                let hc = f.hyphen_char;
                let pre = u16::try_from(hc)
                    .ok()
                    .and_then(|h| glyph(&self.fonts, font, h))
                    .map(LNode::Glyph)
                    .into_iter()
                    .collect();
                self.push_node(LNode::Disc(Box::new(folio_layout::Disc {
                    pre,
                    post: Vec::new(),
                    replace: Vec::new(),
                })));
                continue;
            }
            self.encoded_char(ch, font, enc);
        }
    }

    fn encoded_char(&mut self, ch: char, font: FontId, enc: Encoding) {
        match encode(ch, enc) {
            Glyphs::Code(g) => {
                // drop a pending italic correction before `.` and `,`
                if matches!(g, 46 | 44) {
                    self.drop_icr();
                }
                if enc == Encoding::OT1 && ch == '\u{F05F}' {
                    // \_ in OT1: \kern.06em \vbox{\hrule width.3em}
                    let em = self.fonts.get(font).quad();
                    self.push_node(LNode::kern(em.xn_over_d(6, 100)));
                    self.push_node(LNode::Rule(Rule {
                        width: Some(em.xn_over_d(3, 10)),
                        height: Some(Scaled::ZERO),
                        depth: Some(class::pt("0.4")),
                    }));
                    return;
                }
                if self.fonts.get(font).has_char(g) {
                    self.push_item(HItem::Char(font, g));
                } else {
                    self.missing(ch, font);
                }
            }
            Glyphs::Ts1(g) => match self.ts1_font() {
                Some(f) if self.fonts.get(f).has_char(g) => self.push_item(HItem::Char(f, g)),
                _ => self.missing(ch, font),
            },
            Glyphs::Symbol(name, g) => match self.symbol_font(name) {
                Some(f) => self.push_item(HItem::Char(f, g)),
                None => self.missing(ch, font),
            },
            Glyphs::Accent { accent, base } | Glyphs::Below { accent, base } => {
                let bcode = match encode(base, enc) {
                    Glyphs::Code(b) => b,
                    _ => base as u16,
                };
                self.make_accent(font, accent, font, bcode);
            }
            Glyphs::Ellipsis => {
                let f = self.fonts.get(font);
                let k = f.space_stretch();
                for _ in 0..3 {
                    self.push_item(HItem::Char(font, 46));
                    self.push_node(LNode::Kern(Kern {
                        width: k,
                        kind: KernKind::Explicit,
                    }));
                }
            }
            Glyphs::Missing => self.missing(ch, font),
        }
    }

    fn missing(&mut self, ch: char, font: FontId) {
        let name = self.fonts.get(font).name.clone();
        let key = format!("missing:{ch}:{name}");
        if self.warned.insert(key) {
            self.diags.push(folio_diag::Diagnostic::new(
                folio_diag::codes::DOC_MISSING_CHAR,
                format!(
                    "missing character `{ch}` (U+{:04X}) in font `{name}`",
                    ch as u32
                ),
            ));
        }
    }

    /// TeX's `\accent` (§1123–§1125).
    pub(crate) fn make_accent(&mut self, af: FontId, acode: u16, bf: FontId, bcode: u16) {
        let (Some(a), Some(b)) = (glyph(&self.fonts, af, acode), glyph(&self.fonts, bf, bcode))
        else {
            if let Some(b) = glyph(&self.fonts, bf, bcode) {
                self.push_node(LNode::Glyph(b));
            }
            return;
        };
        let fa = self.fonts.get(af);
        let x = fa.x_height();
        let s = f64::from(fa.slant().0) / 65536.0;
        let t = f64::from(self.fonts.get(bf).slant().0) / 65536.0;
        let h = b.height;
        let w = b.width;
        let aw = a.width;
        let acc_node = if h == x {
            LNode::Glyph(a)
        } else {
            let mut bx = hbox_nat(vec![LNode::Glyph(a)]);
            bx.shift = x - h;
            LNode::HList(Arc::new(bx))
        };
        let delta = ((f64::from((w - aw).0) / 2.0) + f64::from(h.0) * t - f64::from(x.0) * s)
            .round() as i32;
        let delta = Scaled(delta);
        self.push_node(LNode::Kern(Kern {
            width: delta,
            kind: KernKind::Accent,
        }));
        self.push_node(acc_node);
        self.push_node(LNode::Kern(Kern {
            width: -aw - delta,
            kind: KernKind::Accent,
        }));
        self.push_node(LNode::Glyph(b));
    }

    /// `\thepage`, `\leftmark`, `\rightmark` outside a running head, where they are
    /// not evaluated yet. To keep the output of the typed-marker refactor (R6)
    /// unchanged, this typesets what the old in-band encoding produced: a missing
    /// character warning and the variable's name.
    // TODO(behaviour): evaluate \thepage in the body through the page-reference fixpoint
    pub(crate) fn page_var_in_body(&mut self, v: crate::tree::PageVar) {
        let font = self.font();
        self.missing(char::from(4u8), font);
        self.text(match v {
            crate::tree::PageVar::Page => "page",
            crate::tree::PageVar::LeftMark => "leftmark",
            crate::tree::PageVar::RightMark => "rightmark",
        });
    }

    pub(crate) fn logo(&mut self, latex: bool) {
        let font = self.font();
        let push = |e: &mut Self, c: u8| {
            if e.fonts.get(font).has_char(u16::from(c)) {
                e.push_item(HItem::Char(font, u16::from(c)));
            }
        };
        let em = self.fonts.get(font).quad();
        let ex = self.fonts.get(font).x_height();
        if latex {
            push(self, b'L');
            // \kern-.36em {\sbox\z@ T\vbox to\ht\z@{\hbox{\check@mathfonts\fontsize\sf@size..A}\vss}}
            self.push_node(LNode::kern(-em.xn_over_d(36, 100)));
            self.push_state();
            let sz = self.size_sp();
            self.st_mut().size_sp = Some(Scaled(sz).xn_over_d(7, 10).0);
            let af = self.font();
            self.pop_state();
            if let (Some(a), Some(tg)) = (glyph(&self.fonts, af, 65), glyph(&self.fonts, font, 84))
            {
                let mut b = hbox_nat(vec![LNode::Glyph(a)]);
                b.shift = -(tg.height - a.height);
                self.push_node(LNode::HList(Arc::new(b)));
            }
            self.push_node(LNode::kern(-em.xn_over_d(15, 100)));
        }
        push(self, b'T');
        self.push_node(LNode::kern(-em.xn_over_d(1667, 10_000)));
        if let Some(e) = glyph(&self.fonts, font, 69) {
            let mut b = hbox_nat(vec![LNode::Glyph(e)]);
            b.shift = ex.div_int(2);
            self.push_node(LNode::HList(Arc::new(b)));
        }
        self.push_node(LNode::kern(-em.xn_over_d(125, 1000)));
        push(self, b'X');
    }

    fn drop_icr(&mut self) {
        let pending = self.icr_pending;
        if let Some(p) = self.cur_par() {
            if let Some(HItem::Node(LNode::Kern(k))) = p.items.last() {
                if k.kind == KernKind::Explicit && pending {
                    p.items.pop();
                }
            }
        }
        self.icr_pending = false;
    }

    /// LaTeX's `\maybe@ic` (`\check@icl`, `\check@icr`): in an upright font, the
    /// italic correction of the last character, before a trailing skip and penalty
    /// (`\sw@slant`, `\fix@penalty`).
    pub(crate) fn maybe_ic(&mut self) {
        let f = self.font();
        if self.fonts.get(f).slant() > Scaled::ZERO {
            return;
        }
        let Some(p) = self.cur_par() else { return };
        let mut held = Vec::new();
        if matches!(
            p.items.last(),
            Some(HItem::Space(_) | HItem::Tie(_) | HItem::CtrlSpace(_))
        ) {
            held.extend(p.items.pop());
            if matches!(p.items.last(), Some(HItem::Skips(..))) {
                held.extend(p.items.pop());
            }
        }
        if matches!(p.items.last(), Some(HItem::Node(LNode::Penalty(_)))) {
            held.extend(p.items.pop());
        }
        self.italic_corr();
        if !held.is_empty() {
            // a correction before a space is no `\check@icr` (`.` cannot drop it)
            self.icr_pending = false;
        }
        if let Some(p) = self.cur_par() {
            p.items.extend(held.into_iter().rev());
        }
    }

    /// `\/`: italic correction of the last character.
    pub(crate) fn italic_corr(&mut self) {
        let last = self.cur_par().and_then(|p| p.last_char());
        if let Some((f, c)) = last {
            let ic = self.fonts.get(f).char(c).map_or(Scaled::ZERO, |m| m.italic);
            if ic != Scaled::ZERO {
                self.push_node(LNode::Kern(Kern {
                    width: ic,
                    kind: KernKind::Explicit,
                }));
                self.icr_pending = true;
            }
        }
    }

    pub(crate) fn space(&mut self) {
        let Some(p) = self.cur_par() else { return };
        // a float's anchor is invisible to spacing (`\@bsphack`..`\@Esphack`: the space
        // after the environment is ignored when one came before it)
        let last = p.items[..float_anchor_start(&p.items)].last();
        if matches!(last, Some(HItem::Space(_)) | None) {
            return;
        }
        let f = self.font();
        // TeX §1041: a nonzero `\spaceskip` replaces the font's interword glue
        // (`\xspaceskip` after a sentence); TikZ's `align` sets them in node text
        let set = |g: Option<Glue>| g.filter(|g| *g != Glue::ZERO);
        let (ss, xs) = (
            set(self.register("spaceskip")),
            set(self.register("xspaceskip")),
        );
        if ss.is_some() || xs.is_some() {
            self.push_item(HItem::Skips(ss, xs));
        }
        self.push_item(HItem::Space(f));
    }

    /// `\unskip` in a paragraph: the spaces at its end go (an anchor whatsit after
    /// them stays).
    fn unskip_spaces(&mut self) {
        let Some(p) = self.cur_par() else { return };
        let mut i = p.items.len();
        while i > 0 && matches!(p.items[i - 1], HItem::Node(LNode::Whatsit(_))) {
            i -= 1;
        }
        while i > 0
            && matches!(
                p.items[i - 1],
                HItem::Space(_) | HItem::Sf(_) | HItem::Skips(..) | HItem::Node(LNode::Glue(_))
            )
        {
            p.items.remove(i - 1);
            i -= 1;
        }
    }

    /// varioref's `\vref` (`vref`) and `\vpageref` (SPEC §5.5): keys are the label and
    /// the anchor at the call; on the label's page `same` (`\vpageref`'s first optional
    /// argument; `\reftextcurrent` without it, nothing for `\vref`), on the page after
    /// or before `\reftextafter`/`\reftextfaceafter`/`\reftextbefore`/
    /// `\reftextfacebefore` (facing pages in two-sided documents), farther `on page N`.
    /// `\reftextvario{a}{b}` takes `a` when the call count is odd.
    pub(crate) fn vpageref(&mut self, vref: bool, keys: &[String], same: Option<&[Node]>) {
        let key = keys.first().cloned().unwrap_or_default();
        let here = keys.get(1).and_then(|a| self.page_of(a));
        let page = self.page_of(&format!("L:{key}"));
        if vref {
            // `\unskip\nobreakspace\ref{key}`
            self.unskip_spaces();
            self.node(&Node::Tie);
            self.reference(RefKind::Ref, &[key.clone()], None);
        }
        // `\@@vpageref`: `\unskip`, then `\vref@maybe@space`
        self.unskip_spaces();
        self.vrcnt += 1;
        let odd = self.vrcnt % 2 == 1;
        let vario = |a: &str, b: &str| if odd { a.to_string() } else { b.to_string() };
        if page.is_some() && page == here {
            match same {
                Some(t) if !t.is_empty() => {
                    self.space();
                    self.nodes(t);
                }
                Some(_) => {}
                None if vref => {}
                None => {
                    self.space();
                    self.text_with_spaces(&format!("on {} page", vario("this", "the current")));
                }
            }
            return;
        }
        self.space();
        let num = |s: &Option<String>| s.as_deref().and_then(|x| x.parse::<i64>().ok());
        let twoside = self.doc.class.twoside;
        let text = match (num(&here), num(&page)) {
            (Some(c), Some(p)) if p == c + 1 => {
                if p % 2 == 1 && twoside {
                    format!("on the {} page", vario("facing", "next"))
                } else {
                    format!("on the {} page", vario("following", "next"))
                }
            }
            (Some(c), Some(p)) if p == c - 1 => {
                if p % 2 == 1 || !twoside {
                    format!("on the {} page", vario("preceding", "previous"))
                } else {
                    format!("on the {} page", vario("facing", "preceding"))
                }
            }
            _ => {
                self.text_with_spaces("on page");
                self.node(&Node::Tie);
                self.reference(RefKind::PageRef, &[key], None);
                return;
            }
        };
        self.text_with_spaces(&text);
    }

    /// Typesets a reference (§5.5).
    pub(crate) fn reference(&mut self, kind: RefKind, keys: &[String], text: Option<&[Node]>) {
        let doc = self.doc;
        if let Some(t) = text {
            let anchor = keys.first().map(|k| self.ref_target(k));
            self.linked(anchor, super::links::LinkKind::Internal, |e| e.group(t));
            return;
        }
        let mut out = String::new();
        // with several keys, the byte ranges of `out` linked to each key (key index):
        // cleveref's hyperref links the name and first number, then each number
        let mut marks: Vec<(usize, usize, usize)> = Vec::new();
        let lookup = |k: &str| doc.labels.get(k);
        let name_of = |counter: &str, cap: bool, plural: bool| -> String {
            let base = match counter {
                "section" | "subsection" | "subsubsection" => {
                    if cap
                        || doc.settings.packages.get("cleveref").is_some_and(|o| {
                            o.iter().any(|x| x == "capitalise" || x == "capitalize")
                        })
                    {
                        "Section"
                    } else {
                        "section"
                    }
                }
                "chapter" => "chapter",
                "equation" => "eq.",
                "figure" => "fig.",
                "table" => "table",
                "enumi" | "enumii" | "enumiii" => "item",
                "page" => "page",
                c => c,
            };
            let mut s = base.to_string();
            if plural {
                s = match base {
                    "eq." => "eqs.".into(),
                    "fig." => "figs.".into(),
                    "section" | "Section" => format!("{base}s"),
                    "table" => "tables".into(),
                    b => format!("{b}s"),
                };
            }
            s
        };
        let cleveref_cap = doc
            .settings
            .packages
            .get("cleveref")
            .is_some_and(|o| o.iter().any(|x| x == "capitalise" || x == "capitalize"));
        let cap = |s: &str| -> String {
            let mut c = s.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        };
        let missing = |e: &mut Self, k: &str| {
            let key = format!("ref:{k}");
            if e.warned.insert(key) {
                e.diags.push(folio_diag::Diagnostic::new(
                    folio_diag::codes::DOC_UNDEFINED_REF,
                    format!("reference `{k}` is undefined"),
                ));
            }
        };
        let fmt_value = |counter: &str, v: &str| -> String {
            if counter == "equation" {
                format!("({v})")
            } else {
                v.to_string()
            }
        };
        match kind {
            RefKind::Ref
            | RefKind::LabelCref
            | RefKind::SubRef
            | RefKind::VRef
            | RefKind::VPageRef => {
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let start = out.len();
                    if let Some(l) = lookup(k) {
                        if kind == RefKind::SubRef {
                            out.push_str(l.value.trim_start_matches(char::is_numeric));
                        } else if kind == RefKind::LabelCref {
                            out.push_str(&fmt_value(&l.counter, &l.value));
                        } else {
                            out.push_str(&l.value);
                        }
                    } else {
                        missing(self, k);
                        out.push_str("??");
                    }
                    marks.push((start, out.len(), i));
                }
            }
            RefKind::EqRef => {
                let k = keys.first().map_or("", String::as_str);
                if let Some(l) = lookup(k) {
                    out.push_str(&format!("({})", l.value));
                } else {
                    missing(self, k);
                    out.push_str("(??)");
                }
            }
            RefKind::PageRef if keys.len() > 1 => {
                // a page list (glossaries' number list): each page once
                let mut pages: Vec<String> = Vec::new();
                for k in keys {
                    if let Some(p) = self.page_of(&format!("L:{k}")) {
                        if !pages.contains(&p) {
                            pages.push(p);
                        }
                    }
                }
                out.push_str(&pages.join(", "));
            }
            RefKind::PageRef | RefKind::CPageRef => {
                let k = keys.first().map_or("", String::as_str);
                let p = self.page_of(&format!("L:{k}"));
                if kind == RefKind::CPageRef {
                    out.push_str(if cleveref_cap { "Page " } else { "page " });
                }
                match p {
                    Some(p) => out.push_str(&p),
                    None => {
                        if k == "LastPage" {
                            out.push_str(&self.page_of("@lastpage").unwrap_or_else(|| "??".into()));
                        } else {
                            if lookup(k).is_none() {
                                missing(self, k);
                            }
                            out.push_str("??");
                        }
                    }
                }
            }
            RefKind::NameRef => {
                let k = keys.first().map_or("", String::as_str);
                if let Some(l) = lookup(k) {
                    out.push_str(&l.name);
                } else {
                    missing(self, k);
                    out.push_str("??");
                }
            }
            RefKind::AutoRef => {
                let k = keys.first().map_or("", String::as_str);
                if let Some(l) = lookup(k) {
                    let n = match l.counter.as_str() {
                        "section" => "section",
                        "subsection" => "subsection",
                        "subsubsection" => "subsubsection",
                        "chapter" => "chapter",
                        "equation" => "Equation",
                        "figure" => "Figure",
                        "table" => "Table",
                        "enumi" => "item",
                        "footnote" => "footnote",
                        "theorem" => "Theorem",
                        c => c,
                    };
                    out.push_str(n);
                    out.push('\u{a0}');
                    out.push_str(&fmt_value(&l.counter, &l.value));
                } else {
                    missing(self, k);
                    out.push_str("??");
                }
            }
            RefKind::Cref | RefKind::CrefCap | RefKind::CrefRange | RefKind::NameCref => {
                let capital = kind == RefKind::CrefCap || cleveref_cap;
                let infos: Vec<_> = keys.iter().map(|k| (k, lookup(k))).collect();
                if infos.iter().any(|(_, l)| l.is_none()) {
                    for (k, l) in &infos {
                        if l.is_none() {
                            missing(self, k);
                        }
                    }
                    out.push_str("??");
                } else if kind == RefKind::NameCref {
                    let l = infos[0].1.expect("checked");
                    let n = name_of(&l.counter, capital, false);
                    out.push_str(&if capital { cap(&n) } else { n });
                } else {
                    // group consecutive labels by counter type
                    let mut groups: Vec<(String, Vec<(usize, String)>)> = Vec::new();
                    for (ki, (_, l)) in infos.iter().enumerate() {
                        let l = l.expect("checked");
                        let ty = match l.counter.as_str() {
                            "subsection" | "subsubsection" => "section".to_string(),
                            c => c.to_string(),
                        };
                        let v = (ki, fmt_value(&l.counter, &l.value));
                        match groups.last_mut() {
                            Some((t, vs)) if *t == ty => vs.push(v),
                            _ => groups.push((ty, vec![v])),
                        }
                    }
                    let ng = groups.len();
                    for (gi, (ty, vals)) in groups.iter().enumerate() {
                        if gi > 0 {
                            out.push_str(if gi + 1 == ng { " and " } else { ", " });
                        }
                        let plural = vals.len() > 1;
                        let n = name_of(ty, capital, plural);
                        let n = if capital || gi == 0 && kind == RefKind::CrefCap {
                            cap(&n)
                        } else {
                            n
                        };
                        let start = out.len();
                        out.push_str(&n);
                        out.push('\u{a0}');
                        if kind == RefKind::CrefRange && vals.len() == 2 {
                            out.push_str(&vals[0].1);
                            marks.push((start, out.len(), vals[0].0));
                            out.push_str(" to ");
                            let s1 = out.len();
                            out.push_str(&vals[1].1);
                            marks.push((s1, out.len(), vals[1].0));
                        } else {
                            for (i, (ki, v)) in vals.iter().enumerate() {
                                if i > 0 {
                                    out.push_str(if i + 1 == vals.len() { " and " } else { ", " });
                                }
                                let s0 = if i == 0 { start } else { out.len() };
                                out.push_str(v);
                                marks.push((s0, out.len(), *ki));
                            }
                        }
                    }
                }
            }
        }
        if keys.len() < 2 || marks.is_empty() {
            let anchor = keys.first().map(|k| self.ref_target(k));
            self.linked(anchor, super::links::LinkKind::Internal, |e| {
                e.ref_text(&out);
            });
            return;
        }
        let mut pos = 0;
        for (s, e, i) in marks {
            self.ref_text(&out[pos..s]);
            let anchor = Some(self.ref_target(&keys[i]));
            self.linked(anchor, super::links::LinkKind::Internal, |x| {
                x.ref_text(&out[s..e]);
            });
            pos = e;
        }
        self.ref_text(&out[pos..]);
    }

    /// The text of a reference: `\u{a0}` is a tie.
    fn ref_text(&mut self, out: &str) {
        let mut first = true;
        for part in out.split('\u{a0}') {
            if !first {
                let f = self.font();
                self.push_item(HItem::Tie(f));
            }
            first = false;
            self.text_with_spaces(part);
        }
    }

    pub(crate) fn text_with_spaces(&mut self, s: &str) {
        let mut first = true;
        for w in s.split(' ') {
            if !first {
                self.space();
            }
            first = false;
            if !w.is_empty() {
                self.text(w);
            }
        }
    }

    /// `\footnote`: the mark in the text and the insertion (SPEC §6.3 item 3).
    pub(crate) fn footnote(&mut self, mark: &str, body: &[Node], minipage: bool) {
        // with hyperref the mark links to the footnote text (`Hfootnote.<n>`, SPEC §8)
        // an empty mark: a note without a mark or a number (acmart's copyright block)
        let unmarked = mark.is_empty();
        if !unmarked {
            self.footnotes += 1;
        }
        let dest = format!("Hfootnote.{}", self.footnotes);
        let linked = self.doc.settings.hyperref && !minipage && !unmarked;
        if linked {
            self.link_open(&format!("#{dest}"), super::links::LinkKind::Internal);
        }
        if !unmarked {
            self.fn_mark(mark);
        }
        if linked {
            self.link_close(super::links::LinkKind::Internal);
        }
        self.footnote_insert(mark, body, minipage, linked.then_some(dest.as_str()));
    }

    /// The text of a footnote as an insertion (`\footnotetext`), without the mark in the
    /// text; `dest`: its hyperref anchor.
    pub(crate) fn footnote_insert(
        &mut self,
        mark: &str,
        body: &[Node],
        minipage: bool,
        dest: Option<&str>,
    ) {
        let size = self.doc.class.size;
        let width = if minipage {
            self.line_width()
        } else {
            self.column_width()
        };
        let fsep = self
            .register("footnotesep")
            .map_or_else(|| class::footnote_sep(size), |g| g.width);
        self.push_state();
        // \footnotesize: also drops a surrounding `\fontsize`/`\@setsize` baselineskip
        self.font_decl(crate::tree::FontDecl::Size(Size::Footnote));
        self.st_mut().align = ParDecl::Justified;
        self.st_mut().family = crate::tree::Family::Roman;
        self.st_mut().series = crate::tree::Series::Medium;
        self.st_mut().shape = crate::tree::Shape::Upright;
        self.parbox_restore();
        // `\interlinepenalty\interfootnotelinepenalty` (100): the breaks inside a
        // footnote that the page builder may split it at cost that much
        self.st_mut()
            .lengths
            .insert("#interlinepenalty".into(), Glue::fixed(Scaled(100)));
        let em = self.em();
        // a class's `\@makefntext` (SPEC §5.8 "Redefinitions"): its `\parindent` and
        // mark box; the kernel's is `\parindent 1em\noindent\hb@xt@1.8em{\hss\@makefnmark}`
        let fn_text = self.doc.settings.kernel.fn_text.clone();
        let parindent = match fn_text.as_ref().and_then(|t| t.parindent.as_deref()) {
            Some(p) => self.dimen_of(p),
            None => em,
        };
        self.st_mut()
            .lengths
            .insert("parindent".into(), Glue::fixed(parindent));
        let bskip = self.baselineskip().width;
        let strut_dp = bskip.xn_over_d(3, 10);
        // \@makefntext: \noindent\hb@xt@1.8em{\hss\@makefnmark}#1
        let mut inner = vec![
            Node::NoIndent,
            Node::Rule {
                raise: None,
                width: crate::tree::LengthExpr("0pt".into()),
                height: crate::tree::LengthExpr(format!("{}sp", fsep.0)),
            },
        ];
        inner.extend(body.iter().cloned());
        let mark_box = if fn_text.as_ref().is_some_and(|t| t.uses_makefnmark) {
            self.fn_mark_styled(mark)
        } else {
            self.fn_mark_box(mark)
        };
        let mut c = super::Ctx::new(super::CtxKind::VBox, width, Scaled::ZERO);
        c.no_indent_next = true;
        self.ctx.push(c);
        self.ensure_par();
        // acmart's \@makefntext is \noindent\@makefnmark: the mark is not in a 1.8em box
        let acm = matches!(
            self.doc.settings.class_style.module,
            Some("acmart" | "aamas")
        );
        let mb = if let Some(t) = &fn_text {
            match &t.mark_box {
                Some((w, right)) => {
                    let w = self.dimen_of(w);
                    let fil = LNode::glue(
                        Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_both(),
                    );
                    let l = if *right {
                        vec![fil, mark_box.into_hlist()]
                    } else {
                        vec![mark_box.into_hlist(), fil]
                    };
                    hbox_to(l, w).into_hlist()
                }
                None => mark_box.into_hlist(),
            }
        } else if acm && !minipage {
            mark_box.into_hlist()
        } else if self.doc.class.name == "IEEEtran"
            && !minipage
            && !self.doc.class.options.iter().any(|o| o == "compsoc")
        {
            // IEEEtran: `\parindent 1em\indent\hbox{\@makefnmark}`
            super::hbox_nat(vec![LNode::glue(Glue::fixed(em)), mark_box.into_hlist()]).into_hlist()
        } else {
            hbox_to(
                vec![
                    LNode::glue(Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_both()),
                    mark_box.into_hlist(),
                ],
                em.xn_over_d(18, 10),
            )
            .into_hlist()
        };
        self.push_node(LNode::Rule(Rule {
            width: Some(Scaled::ZERO),
            height: Some(fsep),
            depth: Some(Scaled::ZERO),
        }));
        if let Some(d) = dest {
            self.anchor(d);
        }
        if !mark.is_empty() {
            self.push_node(mb);
        }
        // microtype's `footnote` patch: `\ignorespaces\leftprotrusion` before the text
        if let Some(p) = self.cur_par() {
            p.left_protrude = true;
        }
        self.nodes(&inner[2..]);
        self.push_node(LNode::Rule(Rule {
            width: Some(Scaled::ZERO),
            height: Some(Scaled::ZERO),
            depth: Some(strut_dp),
        }));
        self.par_end();
        let c = self.ctx.pop();
        self.pop_state();
        let list: NodeList = c
            .map(|c| c.v.items)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match i {
                VItem::N(n) => Some(n),
                _ => None,
            })
            .collect();
        if minipage {
            if let Some(c) = self
                .ctx
                .iter_mut()
                .rev()
                .find(|c| matches!(c.kind, super::CtxKind::VBox))
            {
                c.mp_footnotes.push(list);
                return;
            }
        }
        // \@makecol sets the footnotes in \normalcolor (SPEC §5.9)
        let mut list = if self.doc.settings.colors.loaded {
            super::color::normal_color(list)
        } else {
            list
        };
        let class = if acm && mark.is_empty() {
            FOOTINS_B
        } else {
            FOOTINS
        };
        if class == FOOTINS_B {
            // acmart's addresses and copyright notes are manyfoot's `authorsaddresses`
            // and `copyrightpermission` classes, set after the footnotes: the class's
            // \skip\footins (`FOOTINS_B`), then \copyrightpermissionfootnoterule
            // (\kern-3pt \hrule width \columnwidth \kern2.6pt)
            let mut pre: NodeList = vec![
                LNode::glue(self.footins_skip()),
                LNode::kern(-Scaled::pt(3)),
                LNode::Rule(Rule {
                    width: Some(width),
                    height: Some(Scaled::from_decimal(0, "4")),
                    depth: Some(Scaled::ZERO),
                }),
                LNode::kern(Scaled::from_decimal(2, "6")),
            ];
            pre.append(&mut list);
            list = pre;
        }
        let ins = make_insert(class, list, Glue::fixed(fsep), strut_dp, 20_000);
        // in vertical mode (a `\footnotetext` after `\maketitle`: the class's `\@thanks`)
        // the insertion goes to the vertical list; it starts no paragraph (SPEC §5.4)
        if self
            .ctx
            .last()
            .is_some_and(|c| c.par.is_none() && !matches!(c.kind, super::CtxKind::HBox))
        {
            self.vpush(ins);
        } else {
            self.push_node(ins);
        }
    }

    fn fn_mark_box(&mut self, mark: &str) -> BoxNode {
        // \textsuperscript{\normalfont mark}: script size, raised like a superscript
        self.push_state();
        let size = self.size_sp();
        let script = crate::class::script_size(Scaled(size));
        self.st_mut().size_sp = Some(script.0);
        self.st_mut().family = crate::tree::Family::Roman;
        self.st_mut().series = crate::tree::Series::Medium;
        self.st_mut().shape = crate::tree::Shape::Upright;
        let b = self.hbox_of(&[Node::Text(mark.to_string())]);
        self.pop_state();
        // $^{..}$: the superscript is followed by \scriptspace (0.5pt)
        let mut outer = hbox_nat(vec![
            b.into_hlist(),
            LNode::kern(Scaled::from_decimal(0, "5")),
        ]);
        let raise = self.sup_shift(size);
        if let Some(LNode::HList(inner)) = outer.list.first_mut() {
            Arc::make_mut(inner).shift = -raise;
        }
        outer.height += raise;
        outer
    }

    /// The superscript shift of `$^{\mbox{..}}$` in text style (TeX §756–§758): `sup2`
    /// of the symbol font at the text size, at least 4/5 of its x-height.
    pub(crate) fn sup_shift(&mut self, size: i32) -> Scaled {
        let pts = (size + 32_768) / 65_536;
        let name = match pts {
            ..=5 => "cmsy5",
            6 => "cmsy6",
            7 => "cmsy7",
            8 => "cmsy8",
            9 => "cmsy9",
            _ => "cmsy10",
        };
        match self.raw_font(name, size) {
            Some(f) => {
                let font = self.fonts.get(f);
                // text style (uncramped) uses sup2 (TeX §758)
                let sup2 = font.param(14);
                let clr = font.x_height().xn_over_d(4, 5);
                sup2.max(clr)
            }
            None => Scaled(size).xn_over_d(412_892, 1_000_000),
        }
    }

    /// The mark as a class's `\@makefnmark` sets it (SPEC §5.8 "Redefinitions"):
    /// superscript or on the line, with text around it, of no width under `\rlap`.
    fn fn_mark_styled(&mut self, mark: &str) -> BoxNode {
        let Some(m) = self.doc.settings.kernel.fn_mark.clone() else {
            return self.fn_mark_box(mark);
        };
        let text = format!("{}{mark}{}", m.before, m.after);
        let b = if m.superscript {
            self.fn_mark_box(&text)
        } else {
            self.hbox_of(&[Node::Text(text)])
        };
        if m.zero_width {
            hbox_to(
                vec![
                    b.into_hlist(),
                    LNode::glue(Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_both()),
                ],
                Scaled::ZERO,
            )
        } else {
            b
        }
    }

    fn fn_mark(&mut self, mark: &str) {
        let b = self.fn_mark_styled(mark);
        self.push_node(b.into_hlist());
        self.push_item(HItem::Sf(1000));
    }

    pub(crate) fn fn_mark_only(&mut self, mark: &str) {
        self.fn_mark(mark);
    }

    /// `\includegraphics` (SPEC §8): size from `width`, `height`, `scale`.
    pub(crate) fn image_node(&mut self, path: &str, opts: &[(String, String)]) {
        let get = |k: &str| opts.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        // wallpaper.sty (`packages/wallpaper.rs`): `clear`, or `<corner>[*]`
        let wallpaper = get("@wallpaper");
        if wallpaper.as_deref() == Some("clear") {
            self.page_marker(super::PageMarker::ClearWallpaper);
            return;
        }
        let Some((idx, nw, nh)) = self.image(path, opts) else {
            return;
        };
        // graphicx `trim={l b r t}` / `viewport={llx lly urx ury}` (bare numbers are bp):
        // the box is the trimmed area, the image keeps its size around it (SPEC §5.8)
        let trim = self.image_trim(get("trim"), get("viewport"), nw, nh);
        let (full_w, full_h) = (nw, nh);
        let (nw, nh) = match trim {
            Some([l, b, r, t]) => ((nw - l - r).max(Scaled(1)), (nh - b - t).max(Scaled(1))),
            None => (nw, nh),
        };
        let mut w = nw;
        let mut h = nh;
        if let Some(s) = get("scale") {
            if let Ok(f) = s.trim().parse::<f64>() {
                w = Scaled((f64::from(w.0) * f).round() as i32);
                h = Scaled((f64::from(h.0) * f).round() as i32);
            }
        }
        let tw = get("width").map(|v| self.dimen_of(&v));
        let th = get("height").map(|v| self.dimen_of(&v));
        let keep = get("keepaspectratio").is_some();
        match (tw, th) {
            (Some(tw), Some(th)) => {
                if keep {
                    let rw = f64::from(tw.0) / f64::from(nw.0.max(1));
                    let rh = f64::from(th.0) / f64::from(nh.0.max(1));
                    let r = rw.min(rh);
                    w = Scaled((f64::from(nw.0) * r).round() as i32);
                    h = Scaled((f64::from(nh.0) * r).round() as i32);
                } else {
                    w = tw;
                    h = th;
                }
            }
            (Some(tw), None) => {
                h = Scaled((i64::from(nh.0) * i64::from(tw.0) / i64::from(nw.0.max(1))) as i32);
                w = tw;
            }
            (None, Some(th)) => {
                w = Scaled((i64::from(nw.0) * i64::from(th.0) / i64::from(nh.0.max(1))) as i32);
                h = th;
            }
            (None, None) => {}
        }
        if get("angle").is_some() {
            self.warn_once(
                "angle",
                "`angle` in `\\includegraphics` is not supported yet; the image is not rotated"
                    .into(),
            );
        }
        if let Some(spec) = wallpaper {
            if let Some(image) = idx {
                let persistent = spec.ends_with('*');
                let corner = spec.trim_end_matches('*').to_string();
                self.page_marker(super::PageMarker::Wallpaper(Box::new(super::Wallpaper {
                    image,
                    width: w,
                    height: h,
                    corner,
                    persistent,
                })));
            }
            return;
        }
        let Some(idx) = idx else {
            // an image that is not drawn (EPS, D-210): its room only
            let mut b = hbox_nat(Vec::new());
            b.width = w;
            b.height = h;
            self.push_node(b.into_hlist());
            self.push_item(HItem::Sf(1000));
            return;
        };
        if let Some([l, b, ..]) = trim {
            if get("clip").is_some_and(|v| v.trim() != "false") {
                self.warn_once(
                    "clip",
                    "`clip` in `\\includegraphics` is not supported yet; the trimmed parts show"
                        .into(),
                );
            }
            let sx = |v: Scaled| Scaled((i64::from(v.0) * i64::from(w.0) / i64::from(nw.0)) as i32);
            let sy = |v: Scaled| Scaled((i64::from(v.0) * i64::from(h.0) / i64::from(nh.0)) as i32);
            let img = LNode::Image(Box::new(ImageNode {
                image: idx,
                width: sx(full_w),
                height: sy(full_h),
                depth: Scaled::ZERO,
            }));
            // the full image, moved left by the left trim and down by the bottom trim
            let mut inner = hbox_nat(vec![img]);
            inner.shift = sy(b);
            let list = vec![
                LNode::kern(-sx(l)),
                inner.into_hlist(),
                LNode::kern(w + sx(l) - sx(full_w)),
            ];
            let mut outer = hbox_nat(list);
            outer.width = w;
            outer.height = h;
            outer.depth = Scaled::ZERO;
            self.push_node(outer.into_hlist());
            self.push_item(HItem::Sf(1000));
            return;
        }
        self.push_node(LNode::Image(Box::new(ImageNode {
            image: idx,
            width: w,
            height: h,
            depth: Scaled::ZERO,
        })));
        self.push_item(HItem::Sf(1000));
    }

    /// `[left, bottom, right, top]` trims of `trim=` or `viewport=` in natural units.
    fn image_trim(
        &mut self,
        trim: Option<String>,
        viewport: Option<String>,
        nw: Scaled,
        nh: Scaled,
    ) -> Option<[Scaled; 4]> {
        let src = trim.as_ref().or(viewport.as_ref())?;
        let src = crate::keyval::strip_braces(src.trim());
        let mut v = [Scaled::ZERO; 4];
        let parts: Vec<&str> = src.split_whitespace().collect();
        if parts.len() != 4 {
            return None;
        }
        for (k, p) in parts.iter().enumerate() {
            let p = if p
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
            {
                format!("{p}bp")
            } else {
                (*p).to_string()
            };
            v[k] = self.dimen_of(&p);
        }
        if trim.is_none() {
            // viewport = {llx lly urx ury}
            let [x0, y0, x1, y1] = v;
            v = [x0, y0, nw - x1, nh - y1];
        }
        Some(v)
    }

    /// Boxes (§5.2).
    pub(crate) fn box_node(&mut self, kind: &BoxKind, body: &[Node]) {
        match kind {
            BoxKind::HBox { width } => {
                let pos = if width.is_some() { 's' } else { 'c' };
                let make = BoxKind::Make {
                    width: width.clone(),
                    pos,
                };
                if self.in_vertical() && !self.in_hbox() {
                    // TeX's `\hbox` in vertical mode: appended with interline glue,
                    // no `\parskip`, indentation or paragraph
                    let b = self.hbox_of(&[Node::Box {
                        kind: make,
                        body: body.to_vec(),
                    }]);
                    let bskip = self.baselineskip();
                    self.append_box(b, bskip);
                } else {
                    self.box_node(&make, body);
                }
            }
            BoxKind::Make { width, pos } => {
                let list = self.hlist_of(body);
                let b = match width {
                    Some(w) => {
                        let w = self.dimen_of(&w.0);
                        // `\hss`: stretch and shrink, so a box narrower than its content
                        // (`\makebox[0pt][r]`, `\llap`) lets it stick out
                        let fil = Glue::ZERO.fil_both();
                        let l = match pos {
                            'l' => {
                                let mut l = list;
                                l.push(LNode::glue(fil));
                                l
                            }
                            'r' => {
                                let mut l = vec![LNode::glue(fil)];
                                l.extend(list);
                                l
                            }
                            's' => list,
                            _ => {
                                let mut l = vec![LNode::glue(fil)];
                                l.extend(list);
                                l.push(LNode::glue(fil));
                                l
                            }
                        };
                        hbox_to(l, w)
                    }
                    None => hbox_nat(list),
                };
                self.push_node(b.into_hlist());
                self.push_item(HItem::Sf(1000));
            }
            BoxKind::Color { frame, bg } => self.color_box(*frame, *bg, body),
            BoxKind::Frame => {
                let frame = true;
                let inner = self.hbox_of(body);
                let sep = self.register("fboxsep").map_or(Scaled::pt(3), |g| g.width);
                let rule = if frame {
                    self.register("fboxrule")
                        .map_or(class::pt("0.4"), |g| g.width)
                } else {
                    Scaled::ZERO
                };
                let b = framed(inner, sep, rule);
                self.push_node(b.into_hlist());
                self.push_item(HItem::Sf(1000));
            }
            BoxKind::Raise(d) => {
                let d = self.dimen_of(&d.0);
                let mut b = self.hbox_of(body);
                b.shift = -d;
                // \raisebox: \hbox{\raise d\box}; hpack already counts the shift
                let outer = hbox_nat(vec![b.into_hlist()]);
                self.push_node(outer.into_hlist());
            }
            BoxKind::Par {
                width,
                pos,
                minipage,
            } => {
                let w = self.dimen_of(&width.0);
                let list = self.vlist_of(body, w, *minipage);
                let mut b = vbox_nat(list);
                b.width = w;
                let b = align_vbox(b, *pos);
                self.push_node(b);
                self.push_item(HItem::Sf(1000));
            }
            BoxKind::Sup => {
                // LaTeX's \@textsuperscript: $^{\mbox{\fontsize\sf@size..}}$
                let size = self.size_sp();
                self.push_state();
                let script = crate::class::script_size(Scaled(size));
                self.st_mut().size_sp = Some(script.0);
                let b = self.hbox_of(body);
                self.pop_state();
                let mut outer = hbox_nat(vec![
                    b.into_hlist(),
                    LNode::kern(Scaled::from_decimal(0, "5")),
                ]);
                let raise = self.sup_shift(size);
                if let Some(LNode::HList(inner)) = outer.list.first_mut() {
                    Arc::make_mut(inner).shift = -raise;
                }
                outer.height += raise;
                outer.depth = (outer.depth - raise).max(Scaled::ZERO);
                self.push_node(outer.into_hlist());
            }
            BoxKind::Line(pos) => {
                // \hbox to\hsize{\hss..\hss} (\leftline: \hss on the right only)
                let w = self.line_width();
                let mut l = Vec::new();
                if *pos != 'l' {
                    l.push(LNode::glue(Glue::ZERO.fil_both()));
                }
                l.extend(self.hlist_of(body));
                if *pos != 'r' {
                    l.push(LNode::glue(Glue::ZERO.fil_both()));
                }
                let b = hbox_to(l, w);
                if self.cur_par().is_none() && !self.in_hbox() {
                    let bskip = self.baselineskip();
                    self.append_box(b, bskip);
                } else {
                    self.push_node(b.into_hlist());
                    self.push_item(HItem::Sf(1000));
                }
            }
            BoxKind::VBox { top, to } => {
                // SPEC §5.7: the current \hsize, the surrounding paragraph settings
                let w = self.line_width();
                let list = self.vlist_in(body, w, false);
                let mut b = match to {
                    // \vbox to <dim>: the list's glue set to the height
                    Some(h) => {
                        let h = self.dimen_of(&h.0);
                        folio_layout::vpack(
                            list,
                            folio_layout::PackSpec::Exactly(h),
                            Scaled::MAX_DIMEN,
                            &super::quiet(),
                        )
                        .node
                    }
                    None => vbox_nat(list),
                };
                b.width = w;
                let b = if *top {
                    align_vbox(b, 't')
                } else {
                    b.into_vlist()
                };
                if self.cur_par().is_none() && !self.in_hbox() {
                    // vertical mode: appended with \baselineskip, no paragraph
                    let bskip = self.baselineskip();
                    self.append_node(b, bskip);
                } else {
                    self.push_node(b);
                    self.push_item(HItem::Sf(1000));
                }
            }
            BoxKind::Scale(x, y) => {
                // graphicx \scalebox through a transformation matrix (SPEC §6.1)
                let b = self.hbox_of(body);
                let f = |v: i32| (i64::from(v) * 65_536 / 1000) as i32;
                let b = super::boxes::scaled_box(b, f(*x), f(*y));
                self.push_node(b.into_hlist());
            }
            BoxKind::MultiRow { rows, width } => {
                let b = self.multirow(*rows, width.as_ref(), body);
                self.push_node(b.into_hlist());
            }
            BoxKind::Stack(pos) => {
                let b = self.shortstack(*pos, body);
                self.push_node(b.into_vlist());
            }
            BoxKind::Adjust(k) => {
                let b = self.hbox_of(body);
                let b = self.adjust(b, k);
                self.push_node(b.into_hlist());
            }
            BoxKind::Rotate(deg) => {
                let b = self.hbox_of(body);
                let d = deg.0.trim().parse::<f64>().unwrap_or(0.0);
                let b = super::boxes::rotated_box(b, d);
                self.push_node(b.into_hlist());
            }
        }
    }

    /// `\url`: typewriter text with break points after `/` and `.`.
    /// `style` overrides `\urlstyle` (`rm` for natbib's `\doi`).
    pub(crate) fn url(&mut self, u: &str, style: Option<&str>) {
        let hyphens = self
            .doc
            .settings
            .packages
            .get("url")
            .is_some_and(|o| o.iter().any(|x| x.trim() == "hyphens"));
        self.push_state();
        // \urlstyle (url.sty): `tt` by default, `rm`/`sf`, or `same` (the current font)
        let style = style.or_else(|| self.doc.settings.names.get("@urlstyle").map(String::as_str));
        match style {
            Some("same") => {}
            style => {
                self.st_mut().family = match style {
                    Some("rm") => crate::tree::Family::Roman,
                    Some("sf") => crate::tree::Family::Sans,
                    _ => crate::tree::Family::Mono,
                };
                self.st_mut().series = crate::tree::Series::Medium;
                self.st_mut().shape = crate::tree::Shape::Upright;
            }
        }
        let f = self.font();
        let chars: Vec<char> = u.chars().collect();
        let classes = url_atoms(&chars, hyphens);
        // `\scriptspace` after the characters of `\verbatim@nolig@list`, which url.sty
        // sets as `\mathchar..\sb{\/}` (an empty subscript)
        let script_space = Scaled::pt(1).div_int(2);
        for (i, &c) in chars.iter().enumerate() {
            if c.is_ascii() && !c.is_ascii_whitespace() {
                if self.fonts.get(f).has_char(c as u16) {
                    self.push_item(HItem::Char(f, c as u16));
                }
            } else {
                self.text(&c.to_string());
            }
            if matches!(c, '`' | '<' | '>' | ',' | '\'' | '-') {
                // the subscript box: `\/` (a zero kern) widened by `\scriptspace`;
                // protrusion looks through it to the character
                let mut b = hbox_nat(vec![LNode::kern(Scaled::ZERO)]);
                b.width = script_space;
                self.push_node(b.into_hlist());
            }
            // url.sty sets the string as a formula: \UrlBreaks are Bin atoms
            // (\binoppenalty 700 after them), \UrlBigBreaks Rel atoms (\relpenalty 500:
            // `:`, and `-` with the `hyphens` option); TeX's rules 5 and 6 turn a Bin
            // into an Ord at the start, after a Bin/Rel/Open and before a Rel, and no
            // penalty follows the last atom or comes before a Rel (SPEC §5.8)
            if classes.get(i + 1).is_some_and(|&n| n != UrlAtom::Rel) {
                match classes.get(i) {
                    Some(UrlAtom::Bin) => self.push_node(LNode::Penalty(700)),
                    Some(UrlAtom::Rel) => self.push_node(LNode::Penalty(500)),
                    _ => {}
                }
            }
        }
        self.pop_state();
    }

    /// Inline verbatim (`\verb`).
    pub(crate) fn verb(&mut self, t: &str) {
        self.push_state();
        self.st_mut().family = crate::tree::Family::Mono;
        self.st_mut().series = crate::tree::Series::Medium;
        self.st_mut().shape = crate::tree::Shape::Upright;
        let f = self.font();
        for c in t.chars() {
            if c == ' ' {
                // `\@xobeysp` is `\nobreakspace`: verbatim text never breaks at a space
                self.push_node(LNode::Penalty(10_000));
                self.push_item(HItem::CtrlSpace(f));
            } else if c.is_ascii() {
                if self.fonts.get(f).has_char(c as u16) {
                    // no ligatures in verbatim: each char separately
                    if let Some(g) = glyph(&self.fonts, f, c as u16) {
                        self.push_node(LNode::Glyph(g));
                    }
                }
            } else {
                self.text(&c.to_string());
            }
        }
        self.pop_state();
    }

    /// `\rule[raise]{w}{h}`.
    pub(crate) fn rule(&mut self, raise: Option<&str>, w: &str, h: &str) {
        let r = raise.map_or(Scaled::ZERO, |r| self.dimen_of(r));
        let w = self.dimen_of(w);
        let h = self.dimen_of(h);
        self.push_node(LNode::Rule(Rule {
            width: Some(w),
            height: Some(h + r),
            depth: Some(-r),
        }));
        self.push_item(HItem::Sf(1000));
    }
}

/// An `\fbox`-style frame around `inner`.
pub fn framed(inner: BoxNode, sep: Scaled, rule: Scaled) -> BoxNode {
    let w = inner.width + sep.mul_int(2);
    let h = inner.height + sep;
    let d = inner.depth + sep;
    let mid = hbox_to(
        vec![
            LNode::kern(sep),
            inner.into_hlist(),
            LNode::glue(Glue::fil()),
        ],
        w,
    );
    let mut col = vec![
        LNode::Rule(Rule {
            width: None,
            height: Some(rule),
            depth: Some(Scaled::ZERO),
        }),
        LNode::kern(sep),
    ];
    let mut midv = mid;
    let inner_h = midv.height;
    let _ = inner_h;
    midv.shift = Scaled::ZERO;
    col.push(midv.into_hlist());
    col.push(LNode::kern(sep));
    col.push(LNode::Rule(Rule {
        width: None,
        height: Some(rule),
        depth: Some(Scaled::ZERO),
    }));
    let mut v = vbox_nat(col);
    // put the baseline of the content on the baseline: depth = d + rule
    let total = v.height + v.depth;
    v.depth = d + rule;
    v.height = total - v.depth;
    let _ = h;
    let side = |hh: Scaled, dd: Scaled| {
        LNode::Rule(Rule {
            width: Some(rule),
            height: Some(hh),
            depth: Some(dd),
        })
    };
    let (vh, vd) = (v.height, v.depth);
    hbox_nat(vec![side(vh, vd), v.into_vlist(), side(vh, vd)])
}

/// Aligns a vbox for `\parbox[pos]`: `t` = first baseline, `b` = last, `c` = centred
/// on the math axis (approximated by the box centre).
pub fn align_vbox(mut b: BoxNode, pos: char) -> LNode {
    let total = b.height + b.depth;
    match pos {
        't' => {
            // \vtop: the height of the first item if it is a box or rule, else 0 (TeX
            // §1087: glue first, as above a subcaption set first, puts the reference
            // point at the top); anchors and marks are not items there
            let first = b
                .list
                .iter()
                .find_map(|n| match n {
                    LNode::HList(x) | LNode::VList(x) => Some(x.height),
                    LNode::Rule(r) => Some(r.height.unwrap_or(Scaled::ZERO)),
                    LNode::Glue(_) | LNode::Kern(_) | LNode::Penalty(_) => Some(Scaled::ZERO),
                    _ => None,
                })
                .unwrap_or(Scaled::ZERO);
            b.height = first;
            b.depth = total - first;
        }
        'b' => {}
        _ => {
            let axis = Scaled::from_decimal(2, "5");
            b.height = total.div_int(2) + axis;
            b.depth = total - b.height;
        }
    }
    b.into_vlist()
}

trait FilBoth {
    fn fil_both(self) -> Glue;
}

impl FilBoth for Glue {
    fn fil_both(self) -> Glue {
        Glue {
            width: Scaled::ZERO,
            stretch: Scaled::pt(1),
            stretch_order: Order::Fil,
            shrink: Scaled::pt(1),
            shrink_order: Order::Fil,
        }
    }
}

/// Where a float anchor at the end of `items` begins (`items.len()` if there is none):
/// the anchor, followed by `\@Esphack`'s `\nobreak\hskip\z@skip` when a space came
/// before the float (floats.md §F.11.2). A `\vspace` in a paragraph (a `\vadjust`
/// between `\@bsphack` and `\@esphack`, SPEC §4.5) is invisible the same way.
pub(crate) fn float_anchor_start(items: &[HItem]) -> usize {
    let mut n = items.len();
    if n >= 3
        && matches!(&items[n - 1], HItem::Node(LNode::Glue(g)) if g.spec.is_zero())
        && matches!(&items[n - 2], HItem::Node(LNode::Penalty(10_000)))
    {
        n -= 2;
    }
    match items[..n].last() {
        Some(HItem::Node(LNode::Insert(i)))
            if i.class == super::pages::FLOAT_ANCHOR || i.class == super::pages::VADJUST =>
        {
            n - 1
        }
        _ => items.len(),
    }
}

/// The math class url.sty gives a character of a URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlAtom {
    Ord,
    Bin,
    Rel,
    Open,
}

/// The atom classes of a URL's characters after TeX's rules 5 and 6 (TeX: The Program
/// §728–§729): `\UrlBreaks` Bin, `\UrlBigBreaks` Rel, `\UrlNoBreaks` Open; a Bin that
/// starts the list, follows a Bin, Rel or Open, comes before a Rel or ends the list
/// is an Ord.
fn url_atoms(chars: &[char], hyphens: bool) -> Vec<UrlAtom> {
    let mut out: Vec<UrlAtom> = chars
        .iter()
        .map(|&c| match c {
            '.' | '@' | '\\' | '/' | '!' | '_' | '|' | ';' | '>' | ']' | ')' | ',' | '?' | '&'
            | '\'' | '+' | '=' | '#' => UrlAtom::Bin,
            ':' => UrlAtom::Rel,
            '-' if hyphens => UrlAtom::Rel,
            '(' | '[' | '{' | '<' => UrlAtom::Open,
            _ => UrlAtom::Ord,
        })
        .collect();
    for i in 0..out.len() {
        let prev = i.checked_sub(1).and_then(|j| out.get(j)).copied();
        match out.get(i) {
            Some(UrlAtom::Bin)
                if prev
                    .is_none_or(|p| matches!(p, UrlAtom::Bin | UrlAtom::Rel | UrlAtom::Open)) =>
            {
                out[i] = UrlAtom::Ord;
            }
            Some(UrlAtom::Rel) if prev == Some(UrlAtom::Bin) => out[i - 1] = UrlAtom::Ord,
            _ => {}
        }
    }
    if out.last() == Some(&UrlAtom::Bin) {
        let n = out.len() - 1;
        out[n] = UrlAtom::Ord;
    }
    out
}

#[cfg(test)]
mod url_tests {
    use super::{url_atoms, UrlAtom};

    // SPEC §5.8 url: url.sty's atom classes after TeX's rules 5 and 6.
    #[test]
    fn s5_8_url_atoms_follow_the_math_rules() {
        let c: Vec<char> = "https://a.b/c-d.".chars().collect();
        let a = url_atoms(&c, true);
        use UrlAtom::{Bin, Ord, Rel};
        // `:` Rel; the first `/` after it Ord, the second a Bin; `.` before `b` Bin;
        // `-` Rel with `hyphens`; the final `.` Ord
        assert_eq!(a[5], Rel);
        assert_eq!(a[6], Ord);
        assert_eq!(a[7], Bin);
        assert_eq!(a[9], Bin);
        assert_eq!(a[13], Rel);
        assert_eq!(a[15], Ord);
        // a Bin before a Rel is an Ord: `.:`
        let c: Vec<char> = "a.:b".chars().collect();
        assert_eq!(url_atoms(&c, false)[1], Ord);
    }
}
