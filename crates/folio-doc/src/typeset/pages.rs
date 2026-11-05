//! Page building with float placement (SPEC §6.3, `spec/floats.md`) and page
//! composition (head, foot, page numbers, marks).
//!
//! The main vertical list is fed to the TeX page builder one item at a time. Floats are
//! placed with the explicit algorithm of `spec/floats.md` (§F.4 when a float is read,
//! §F.5 when a page starts, §F.6 float pages, §F.7 `\clearpage`); top and bottom floats
//! reserve space on the current page through [`PageBuilder::reserve`].

use super::{hbox_nat, hbox_to, vbox_nat, Engine, FloatBox, PageMarker, PageRefs, VItem};
use crate::class::{self, Geometry};
use crate::counters::NumStyle;
use crate::tree::{Node, PageVar, Size};
use folio_layout::{
    compose_page, vpack, BoxNode, Glue, Node as LNode, NodeList, Order, Page, PageBox, PageBuilder,
    PageLayout, PageParams, Rule, Scaled, Whatsit, FOOTINS,
};

/// Float placement parameters (floats.md §F.1).
#[derive(Clone, Copy, Debug)]
pub struct FloatParams {
    /// `topnumber`
    pub top_number: i32,
    /// `bottomnumber`
    pub bottom_number: i32,
    /// `totalnumber`
    pub total_number: i32,
    /// `\topfraction` as a fixed-point factor (65536 = 1.0, TeX's `0.7\@colht`)
    pub top_fraction: i32,
    /// `\bottomfraction` (65536 = 1.0)
    pub bottom_fraction: i32,
    /// `\textfraction` (65536 = 1.0)
    pub text_fraction: i32,
    /// `\floatpagefraction` (65536 = 1.0)
    pub float_page_fraction: i32,
    /// `\floatsep`
    pub float_sep: Glue,
    /// `\textfloatsep`
    pub text_float_sep: Glue,
    /// `\intextsep`
    pub in_text_sep: Glue,
    /// `\@fpsep`
    pub fp_sep: Glue,
}

impl Default for FloatParams {
    fn default() -> Self {
        FloatParams {
            top_number: 2,
            bottom_number: 1,
            total_number: 3,
            top_fraction: 45875,        // .7
            bottom_fraction: 19661,     // .3
            text_fraction: 13107,       // .2
            float_page_fraction: 32768, // .5
            float_sep: Glue::new(Scaled::pt(12), Scaled::pt(2), Scaled::pt(2)),
            text_float_sep: Glue::new(Scaled::pt(20), Scaled::pt(2), Scaled::pt(4)),
            in_text_sep: Glue::new(Scaled::pt(12), Scaled::pt(2), Scaled::pt(2)),
            fp_sep: Glue {
                width: Scaled::pt(8),
                stretch: Scaled::pt(2),
                stretch_order: Order::Fil,
                ..Glue::ZERO
            },
        }
    }
}

impl FloatParams {
    /// The parameters in effect for a document: `\renewcommand{\topfraction}{..}` (and
    /// the other fractions) and `\setlength{\floatsep}{..}` (and the other separators)
    /// from the preamble, `\setcounter{topnumber}{..}` (and the other counts), over
    /// the class defaults (floats.md §F.1).
    pub(crate) fn from_engine(e: &Engine<'_>) -> FloatParams {
        let mut p = FloatParams::default();
        let names = &e.doc.settings.names;
        let frac = |n: &str, d: i32| -> i32 {
            names
                .get(n)
                .and_then(|v| crate::keyval::parse_factor(v))
                .unwrap_or(d)
        };
        p.top_fraction = frac("topfraction", p.top_fraction);
        p.bottom_fraction = frac("bottomfraction", p.bottom_fraction);
        p.text_fraction = frac("textfraction", p.text_fraction);
        p.float_page_fraction = frac("floatpagefraction", p.float_page_fraction);
        let count = |n: &str, d: i32| -> i32 {
            names
                .get(&format!("c@{n}"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(d)
        };
        p.top_number = count("topnumber", p.top_number);
        p.bottom_number = count("bottomnumber", p.bottom_number);
        p.total_number = count("totalnumber", p.total_number);
        if let Some(g) = e.register("floatsep") {
            p.float_sep = g;
        }
        if let Some(g) = e.register("textfloatsep") {
            p.text_float_sep = g;
        }
        if let Some(g) = e.register("intextsep") {
            p.in_text_sep = g;
        }
        p
    }
}

/// `f × x` for a fixed-point factor (TeX's `nx_plus_y(i, x, xn_over_d(x, frac, unity))`).
fn scale(x: Scaled, f: i32) -> Scaled {
    let int = f / 65536;
    let fr = f % 65536;
    x.mul_int(int) + x.xn_over_d(fr, 65536)
}

/// An output page before composition.
#[derive(Debug)]
pub enum OutPage {
    /// A text page with its top and bottom floats.
    Text {
        /// The page builder's page.
        page: Page,
        /// Top floats.
        top: Vec<usize>,
        /// Bottom floats.
        bot: Vec<usize>,
        /// Geometry in effect.
        geom: Box<Geometry>,
        /// `\enlargethispage` amount.
        enlarge: Scaled,
    },
    /// A float page.
    Floats {
        /// Floats on it.
        floats: Vec<usize>,
        /// Geometry in effect.
        geom: Box<Geometry>,
    },
}

/// The float placement state (floats.md §F.3).
#[derive(Debug, Default)]
pub struct FloatState {
    /// `\@colroom`
    pub colroom: Scaled,
    /// `\@toproom`
    pub toproom: Scaled,
    /// `\@botroom`
    pub botroom: Scaled,
    /// `\@topnum`
    pub topnum: i32,
    /// `\@botnum`
    pub botnum: i32,
    /// `\@colnum`
    pub colnum: i32,
    /// `\@textfloatsheight`
    pub textfloatsheight: Scaled,
    /// Top floats of the current page.
    pub toplist: Vec<usize>,
    /// Bottom floats of the current page.
    pub botlist: Vec<usize>,
    /// `h` floats of the current page.
    pub midlist: Vec<usize>,
    /// Deferred floats.
    pub deferlist: Vec<usize>,
}

fn ht(f: &FloatBox) -> Scaled {
    f.vbox.height + f.vbox.depth
}

/// The placement algorithm over an abstract page (floats.md), independent of the page
/// builder so that it can be tested on its own.
#[derive(Debug)]
pub struct Placer<'f> {
    /// Parameters.
    pub p: FloatParams,
    /// `\@colht`
    pub colht: Scaled,
    /// The floats.
    pub floats: &'f [FloatBox],
    /// State.
    pub s: FloatState,
    /// Floats whose `h` was changed to `ht` when deferred (`\@resethfps`).
    pub t_added: Vec<usize>,
}

/// What `add_to_current` decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// In the text here (`h`).
    Here,
    /// At the top; reserve this much.
    Top(Scaled),
    /// At the bottom; reserve this much.
    Bottom(Scaled),
    /// Deferred.
    Deferred,
}

impl Placer<'_> {
    /// `placement_reset` (§F.3), at the start of every column.
    pub fn reset(&mut self) {
        let c = self.colht;
        self.s.colroom = c;
        self.s.topnum = self.p.top_number;
        self.s.toproom = scale(c, self.p.top_fraction);
        self.s.botnum = self.p.bottom_number;
        self.s.botroom = scale(c, self.p.bottom_fraction);
        self.s.colnum = self.p.total_number;
        self.s.textfloatsheight = Scaled::ZERO;
        self.s.toplist.clear();
        self.s.botlist.clear();
        self.s.midlist.clear();
    }

    fn blocked(&self, f: usize, list: &[usize]) -> bool {
        let k = self.floats[f].kind;
        list.iter().any(|&g| self.floats[g].kind == k)
    }

    fn relax(&self, f: usize, n: i32) -> i32 {
        if self.floats[f].bang && n == 0 {
            1
        } else {
            n
        }
    }

    fn textmin(&self, f: usize) -> Scaled {
        if self.floats[f].bang {
            Scaled::ZERO
        } else {
            scale(self.colht, self.p.text_fraction)
        }
    }

    fn check_space(&self, f: usize, room: Scaled, list_empty: bool, reqroom: Scaled) -> bool {
        let sep = if list_empty {
            self.p.text_float_sep.width
        } else {
            self.p.float_sep.width
        };
        let req = reqroom + sep;
        self.s.colroom > req && (room > ht(&self.floats[f]) || self.floats[f].bang)
    }

    /// §F.4 `add_to_current(F)` with the current page height `pageht`
    /// (`next_col`: §F.5's `add_to_next`).
    pub fn add(
        &mut self,
        f: usize,
        pageht: Scaled,
        next_col: bool,
        blocked_by: &[usize],
    ) -> Placed {
        let fl = &self.floats[f];
        let fl_t = fl.t || self.t_added.contains(&f);
        let only_p = fl.p && !fl.h && !fl_t && !fl.b;
        if only_p {
            return Placed::Deferred;
        }
        let textmin = self.textmin(f) + self.s.textfloatsheight;
        let h = ht(fl);
        let reqroom = if next_col {
            h + textmin
        } else {
            pageht.max(textmin) + h
        };
        let colnum = self.relax(f, self.s.colnum);
        if self.s.colroom <= reqroom || colnum <= 0 || self.blocked(f, blocked_by) {
            return Placed::Deferred;
        }
        let bot_blocked = self.blocked(f, &self.s.botlist);
        if !bot_blocked {
            if fl.h && !next_col {
                let req2 = reqroom + self.p.in_text_sep.width;
                if self.s.colroom > req2 {
                    self.s.colnum -= 1;
                    self.s.textfloatsheight += h + self.p.in_text_sep.width.mul_int(2);
                    self.s.midlist.push(f);
                    return Placed::Here;
                }
            }
            // try_top_or_bottom
            let topnum = self.relax(f, self.s.topnum);
            let mid_bot: Vec<usize> = self
                .s
                .midlist
                .iter()
                .chain(&self.s.botlist)
                .copied()
                .collect();
            if fl_t
                && topnum > 0
                && self.check_space(f, self.s.toproom, self.s.toplist.is_empty(), reqroom)
                && !self.blocked(f, &mid_bot)
            {
                let sep = if self.s.toplist.is_empty() {
                    self.p.text_float_sep.width
                } else {
                    self.p.float_sep.width
                };
                self.s.topnum = topnum - 1;
                self.s.colnum -= 1;
                self.s.toproom -= h + sep;
                self.s.colroom -= h + sep;
                self.s.toplist.push(f);
                return Placed::Top(h + sep);
            }
        }
        // try_bottom
        let botnum = self.relax(f, self.s.botnum);
        if fl.b
            && botnum > 0
            && self.check_space(f, self.s.botroom, self.s.botlist.is_empty(), reqroom)
        {
            let sep = if self.s.botlist.is_empty() {
                self.p.text_float_sep.width
            } else {
                self.p.float_sep.width
            };
            self.s.botnum = botnum - 1;
            self.s.colnum -= 1;
            self.s.botroom -= h + sep;
            self.s.colroom -= h + sep;
            self.s.botlist.push(f);
            return Placed::Bottom(h + sep);
        }
        Placed::Deferred
    }

    /// `defer(F)` with `\@resethfps`: a float that may only go here (`h` or `!h`)
    /// gets `t` added.
    pub fn defer(&mut self, f: usize) {
        let fl = &self.floats[f];
        if fl.h && !fl.t && !fl.b && !fl.p && !self.t_added.contains(&f) {
            self.t_added.push(f);
        }
        self.s.deferlist.push(f);
    }

    /// §F.6 `try_float_page`; `force`: §F.7's `make_float_page`.
    pub fn float_page(&mut self, force: bool) -> Option<Vec<usize>> {
        let l = std::mem::take(&mut self.s.deferlist);
        let fpmin = if force {
            Scaled(-1)
        } else {
            scale(self.colht, self.p.float_page_fraction)
        };
        let mut failed: Vec<usize> = Vec::new();
        for (i, &f) in l.iter().enumerate() {
            let ok_p = force || self.floats[f].p;
            if !ok_p || self.blocked(f, &failed) || (ht(&self.floats[f]) > self.colht && !force) {
                failed.push(f);
                continue;
            }
            let mut page = vec![f];
            let mut h = ht(&self.floats[f]);
            let mut fail: Vec<usize> = Vec::new();
            for &g in &l[i + 1..] {
                let both: Vec<usize> = failed.iter().chain(&fail).copied().collect();
                let ok = force || self.floats[g].p;
                if !ok
                    || self.blocked(g, &both)
                    || h + self.p.fp_sep.width + ht(&self.floats[g]) > self.colht
                {
                    fail.push(g);
                } else {
                    page.push(g);
                    h += self.p.fp_sep.width + ht(&self.floats[g]);
                }
            }
            if h > fpmin {
                let mut rest: Vec<usize> = failed.iter().chain(&fail).copied().collect();
                rest.sort_unstable();
                self.s.deferlist = rest;
                return Some(page);
            }
            failed.push(f);
        }
        self.s.deferlist = l;
        None
    }
}

struct Loop<'f> {
    pb: PageBuilder,
    placer: Placer<'f>,
    out: Vec<OutPage>,
    seen: usize,
    geom: Geometry,
    reserved: Scaled,
    /// `\enlargethispage` total for the page being built.
    enlarge: Scaled,
    /// The last penalty contributed (glue, kerns and whatsits aside) forbids a break:
    /// LaTeX's `\if@nobreak` after a heading.
    nobreak: bool,
    /// The document's `\parskip` (taken back after a float placed here).
    parskip: Glue,
}

fn page_params(e: &Engine<'_>, g: &Geometry) -> PageParams {
    let size = e.doc.class.size;
    let top = Scaled::pt(i32::from(size));
    let mut p = PageParams::latex_article_10pt();
    p.vsize = g.text_height;
    p.top_skip = Glue::fixed(top);
    p.max_depth = top.div_int(2);
    if let Some(c) = p.inserts.get_mut(&FOOTINS) {
        c.skip = class::footins_skip(size);
    }
    p
}

impl Loop<'_> {
    fn pageht(&self) -> Scaled {
        if self.pb.pages().len() > self.seen {
            return Scaled::ZERO;
        }
        self.pb.page_total()
    }

    fn contribute(&mut self, n: LNode) {
        match &n {
            LNode::Penalty(p) => self.nobreak = *p >= 10_000,
            LNode::Glue(_) | LNode::Kern(_) | LNode::Whatsit(_) | LNode::Mark(_) => {}
            _ => self.nobreak = false,
        }
        self.pb.contribute([n]);
        self.check_fired();
    }

    fn check_fired(&mut self) {
        while self.pb.pages().len() > self.seen {
            let page = self.pb.pages()[self.seen].clone();
            self.seen += 1;
            let top = std::mem::take(&mut self.placer.s.toplist);
            let bot = std::mem::take(&mut self.placer.s.botlist);
            let enlarge = std::mem::take(&mut self.enlarge);
            self.out.push(OutPage::Text {
                page,
                top,
                bot,
                geom: Box::new(self.geom.clone()),
                enlarge,
            });
            self.start_column();
        }
    }

    /// §F.5.
    fn start_column(&mut self) {
        self.placer.reset();
        if self.reserved != Scaled::ZERO {
            // the builder has already applied the reservation to the fired page
            self.reserved = Scaled::ZERO;
        }
        while let Some(fp) = self.placer.float_page(false) {
            self.out.push(OutPage::Floats {
                floats: fp,
                geom: Box::new(self.geom.clone()),
            });
            self.placer.reset();
        }
        let pending = std::mem::take(&mut self.placer.s.deferlist);
        for f in pending {
            let redeferred = self.placer.s.deferlist.clone();
            match self.placer.add(f, Scaled::ZERO, true, &redeferred) {
                Placed::Top(h) => {
                    self.pb.reserve(h);
                    self.reserved += h;
                }
                Placed::Bottom(h) => {
                    self.pb.reserve(h);
                    self.pb.bottom_float();
                    self.reserved += h;
                }
                Placed::Here | Placed::Deferred => self.placer.defer(f),
            }
        }
    }

    fn float(&mut self, f: usize) {
        let pageht = self.pageht();
        let deferred = self.placer.s.deferlist.clone();
        match self.placer.add(f, pageht, false, &deferred) {
            Placed::Here => {
                let sep = self.placer.p.in_text_sep;
                let b = self.placer.floats[f].vbox.clone();
                // \@addtocurcol: \nobreak after a heading, else \addpenalty\interlinepenalty
                let pen = if self.nobreak { 10_000 } else { 0 };
                self.contribute(LNode::Penalty(pen));
                self.contribute(LNode::glue(sep));
                self.contribute(b.into_vlist());
                self.contribute(LNode::Penalty(0));
                self.contribute(LNode::glue(sep));
                // \@addtocurcol for a float in vertical mode: \vskip -\parskip (the next
                // paragraph adds it again)
                let ps = if self.placer.floats[f].in_par {
                    Glue::ZERO
                } else {
                    self.parskip
                };
                self.contribute(LNode::glue(Glue {
                    width: -ps.width,
                    stretch: -ps.stretch,
                    shrink: -ps.shrink,
                    ..ps
                }));
            }
            Placed::Top(h) => {
                self.pb.reserve(h);
                self.reserved += h;
            }
            Placed::Bottom(h) => {
                // \@addtobot: \global\maxdepth\z@
                self.pb.reserve(h);
                self.pb.bottom_float();
                self.reserved += h;
            }
            Placed::Deferred => self.placer.defer(f),
        }
    }

    /// §F.7: `\clearpage`.
    fn clear(&mut self, double: u8) {
        self.contribute(LNode::glue(Glue::fil()));
        self.contribute(LNode::Penalty(-10_000));
        // floats placed on the (empty) new page go to float pages too
        let mut d = std::mem::take(&mut self.placer.s.toplist);
        d.extend(std::mem::take(&mut self.placer.s.botlist));
        d.extend(std::mem::take(&mut self.placer.s.deferlist));
        d.sort_unstable();
        self.placer.s.deferlist = d;
        if self.reserved != Scaled::ZERO {
            self.pb.reserve(-self.reserved);
            self.reserved = Scaled::ZERO;
        }
        while !self.placer.s.deferlist.is_empty() {
            match self.placer.float_page(true) {
                Some(fp) => self.out.push(OutPage::Floats {
                    floats: fp,
                    geom: Box::new(self.geom.clone()),
                }),
                None => break,
            }
        }
        self.placer.reset();
        if double > 0 {
            self.out.push(OutPage::Floats {
                floats: vec![if double == 2 {
                    usize::MAX - 1
                } else {
                    usize::MAX
                }],
                geom: Box::new(self.geom.clone()),
            });
        }
    }
}

/// Paginates the main vertical list, composes pages, and records the page of every
/// anchor.
pub fn paginate(e: &mut Engine<'_>, main: Vec<VItem>) -> (Vec<PageBox>, PageRefs) {
    let floats = std::mem::take(&mut e.floats);
    let mut out_pages: Vec<OutPage> = Vec::new();
    let mut geom = e.base_geom.clone();
    let mut items = main.into_iter().peekable();
    let fparams = FloatParams::from_engine(e);
    // the double-clear placeholder `usize::MAX` marks "blank page if needed"
    while items.peek().is_some() {
        let params = page_params(e, &geom);
        let mut lp = Loop {
            pb: PageBuilder::new(params),
            placer: Placer {
                p: fparams,
                colht: geom.text_height,
                floats: &floats,
                s: FloatState::default(),
                t_added: Vec::new(),
            },
            out: Vec::new(),
            seen: 0,
            geom: geom.clone(),
            reserved: Scaled::ZERO,
            enlarge: Scaled::ZERO,
            nobreak: false,
            parskip: e.register("parskip").unwrap_or(Glue::ZERO),
        };
        lp.placer.reset();
        let mut next_geom = None;
        for it in items.by_ref() {
            match it {
                VItem::N(n) => {
                    if std::env::var_os("FOLIO_DBG_VLIST").is_some() {
                        let d = match &n {
                            LNode::HList(b) => {
                                format!("HList h={} d={} n={}", b.height, b.depth, b.list.len())
                            }
                            LNode::VList(b) => format!("VList h={}", b.height),
                            LNode::Glue(g) => format!("Glue {:?} {}", g.kind, g.spec.width),
                            LNode::Penalty(p) => format!("Penalty {p}"),
                            LNode::Whatsit(w) => format!("Whatsit {w:?}"),
                            LNode::Kern(k) => format!("Kern {}", k.width),
                            other => format!("{other:?}").chars().take(40).collect(),
                        };
                        eprintln!("DBGV {d}");
                    }
                    let marker = e.marker_of(&n).cloned();
                    if marker == Some(PageMarker::NoTopFloats) {
                        lp.placer.s.topnum = 0;
                    }
                    if let Some(PageMarker::WrapFigure { size, min_room }) = marker {
                        // wrapfig (SPEC §5.8): a figure that does not fit in the room
                        // left starts the next page when that room is small
                        let total = lp.pb.page_total();
                        let room = lp.pb.page_goal() - total;
                        if total > Scaled::ZERO && size > room && min_room > room {
                            lp.contribute(LNode::Penalty(-10_000));
                        }
                    }
                    lp.contribute(n);
                }
                VItem::Float(f) => lp.float(f),
                VItem::Clear(d) => lp.clear(d),
                VItem::Enlarge(d) => {
                    // LaTeX's \@enlargepage: \advance\pagegoal (this page only)
                    lp.pb.reserve(-d);
                    lp.enlarge += d;
                }
                VItem::Geometry(g) => {
                    lp.clear(0);
                    next_geom = Some(*g);
                    break;
                }
            }
        }
        if next_geom.is_none() {
            lp.clear(0);
        }
        // \clearpage at the end left pages in the builder
        let pages = lp.pb.finish();
        if pages.len() > lp.seen {
            for p in pages.into_iter().skip(lp.seen) {
                let enlarge = std::mem::take(&mut lp.enlarge);
                lp.out.push(OutPage::Text {
                    page: p,
                    top: Vec::new(),
                    bot: Vec::new(),
                    geom: Box::new(lp.geom.clone()),
                    enlarge,
                });
            }
        }
        out_pages.extend(lp.out);
        if let Some(g) = next_geom {
            geom = g;
        }
    }
    compose(e, out_pages, &floats)
}

/// A destination or a marker found on a page.
enum Found {
    Dest(String),
    Marker(folio_layout::MarkerId),
}

fn find_markers(list: &[LNode], out: &mut Vec<Found>) {
    for n in list {
        match n {
            LNode::Whatsit(w) => match &**w {
                Whatsit::Dest { name } => out.push(Found::Dest(name.clone())),
                Whatsit::Marker(id) => out.push(Found::Marker(*id)),
                _ => {}
            },
            LNode::HList(b) | LNode::VList(b) => find_markers(&b.list, out),
            LNode::Insert(i) => find_markers(&i.list, out),
            LNode::Disc(d) => find_markers(&d.replace, out),
            _ => {}
        }
    }
}

fn find_marks(list: &[LNode], out: &mut Vec<String>) {
    for n in list {
        match n {
            LNode::Mark(m) => out.push(m.text.clone()),
            LNode::HList(b) | LNode::VList(b) => find_marks(&b.list, out),
            _ => {}
        }
    }
}

#[allow(clippy::too_many_lines)]
fn compose(
    e: &mut Engine<'_>,
    pages: Vec<OutPage>,
    floats: &[FloatBox],
) -> (Vec<PageBox>, PageRefs) {
    let mut refs = PageRefs::new();
    let mut boxes = Vec::new();
    let mut counter: i64 = 0;
    let mut style = NumStyle::Arabic;
    let mut page_style = if e.doc.settings.start_page_style.is_empty() {
        "plain".to_string()
    } else {
        e.doc.settings.start_page_style.clone()
    };
    let mut last_mark: Option<String> = None;
    let mut phys = 0usize;
    let twoside = e.doc.class.twoside;
    let fp = FloatParams::from_engine(e);
    for op in pages {
        // body and markers
        let (page, geom, is_blank) = match op {
            OutPage::Text {
                page,
                top,
                bot,
                mut geom,
                enlarge,
            } => {
                // \@makespecialcolbox: the text is set to \@colht + l and sticks
                // out of a box of \@colht, so the foot stays where it was
                geom.text_height += enlarge;
                geom.foot_skip -= enlarge;
                let fskip = class::footins_skip(e.doc.class.size);
                let p = attach_floats(page, &top, &bot, floats, &fp, fskip);
                (p, geom, false)
            }
            OutPage::Floats { floats: fl, geom } => {
                if fl == [usize::MAX] {
                    // blank page for \cleardoublepage, only if the next page would be even
                    // (it has the current page style, as LaTeX's \hbox{}\newpage)
                    if (counter + 1) % 2 == 0 {
                        (empty_page(&geom), geom, false)
                    } else {
                        continue;
                    }
                } else if fl == [usize::MAX - 1] {
                    (empty_page(&geom), geom, true)
                } else {
                    (float_page(&fl, floats, &fp, &geom), geom, false)
                }
            }
        };
        counter += 1;
        phys += 1;
        let mut markers = Vec::new();
        find_markers(&page.body.list, &mut markers);
        if let Some(ins) = page.inserts.get(&FOOTINS) {
            find_markers(&ins.list, &mut markers);
        }
        let mut this_style: Option<String> = None;
        for m in &markers {
            let Found::Marker(id) = m else { continue };
            match e.markers.get(id.0 as usize) {
                Some(PageMarker::PageNumbering(s)) => {
                    counter = 1;
                    style = match s.as_str() {
                        "roman" => NumStyle::Roman,
                        "Roman" => NumStyle::RomanUpper,
                        "alph" => NumStyle::Alph,
                        "Alph" => NumStyle::AlphUpper,
                        _ => NumStyle::Arabic,
                    };
                }
                // \setcounter{page}{n}: the number of the page it lands on
                Some(PageMarker::SetPage(n)) => counter = i64::from(*n),
                Some(PageMarker::PageStyle {
                    style: s,
                    this_page: true,
                }) => {
                    this_style = Some(s.clone());
                }
                Some(PageMarker::PageStyle {
                    style: s,
                    this_page: false,
                }) => {
                    page_style.clone_from(s);
                }
                Some(
                    PageMarker::NoTopFloats | PageMarker::WrapFigure { .. } | PageMarker::Leaders,
                )
                | None => {}
            }
        }
        let num = style.format(counter);
        for m in &markers {
            if let Found::Dest(a) = m {
                refs.entry(a.to_string()).or_insert_with(|| num.clone());
                refs.entry(format!("@phys{a}"))
                    .or_insert_with(|| (phys - 1).to_string());
            }
        }
        let mut marks = Vec::new();
        find_marks(&page.body.list, &mut marks);
        let first_mark = marks.first().cloned().or_else(|| last_mark.clone());
        let bot_mark = marks.last().cloned().or_else(|| last_mark.clone());
        if let Some(m) = marks.last() {
            last_mark = Some(m.clone());
        }
        let left_mark = bot_mark
            .as_deref()
            .map(|m| m.split('\u{1f}').next().unwrap_or("").to_string())
            .unwrap_or_default();
        let right_mark = first_mark
            .as_deref()
            .map(|m| m.split('\u{1f}').nth(1).unwrap_or("").to_string())
            .unwrap_or_default();
        let st = if is_blank {
            "empty".to_string()
        } else {
            this_style.unwrap_or_else(|| page_style.clone())
        };
        let even = twoside && phys % 2 == 0;
        let (head, foot) = e.head_foot(&st, &num, &left_mark, &right_mark, even, &geom);
        // pdfTeX's media box is its configured default (A4 in TeX Live) unless a
        // package sets \pdfpagewidth/\pdfpageheight: geometry, hyperref, and the
        // packages that load the pdftex.def driver (graphics, color, tikz, ...) (SPEC §8)
        let sets_media = [
            "geometry", "hyperref", "graphicx", "graphics", "color", "xcolor", "colortbl", "tikz",
            "pgfplots", "siunitx",
        ];
        let (mw, mh) = if sets_media
            .iter()
            .any(|p| e.doc.settings.packages.contains_key(*p))
        {
            (geom.paper_width, geom.paper_height)
        } else {
            class::paper("a4paper")
        };
        let layout = PageLayout {
            paper_width: mw,
            paper_height: mh,
            left: if even { geom.even_left } else { geom.odd_left },
            top: geom.top,
            head_height: geom.head_height,
            head_sep: geom.head_sep,
            text_height: geom.text_height,
            text_width: geom.text_width,
            foot_skip: geom.foot_skip,
            ragged_bottom: !twoside,
            footins_skip: class::footins_skip(e.doc.class.size),
        };
        // \@outputpage sets the head and foot in \normalcolor (SPEC §6.6)
        let (head, foot) = if e.doc.settings.colors.loaded {
            (
                super::color::normal_color(head),
                super::color::normal_color(foot),
            )
        } else {
            (head, foot)
        };
        let mut pb = compose_page(page, &layout, head, foot);
        e.page_background(&mut pb);
        boxes.push(pb);
        refs.insert("@lastpage".into(), num.clone());
    }
    (boxes, refs)
}

fn empty_page(g: &Geometry) -> Page {
    Page {
        body: BoxNode {
            height: g.text_height,
            ..BoxNode::default()
        },
        inserts: Default::default(),
        marks: Default::default(),
        output_penalty: 10_000,
        cost: 0,
        goal: g.text_height,
    }
}

fn attach_floats(
    mut page: Page,
    top: &[usize],
    bot: &[usize],
    floats: &[FloatBox],
    p: &FloatParams,
    footins_skip: Glue,
) -> Page {
    if top.is_empty() && bot.is_empty() {
        return page;
    }
    // \@makecol puts the footnotes under box255 before \@combinefloats adds the
    // bottom floats, so these come below the footnotes (SPEC §6.3)
    let footnotes = if bot.is_empty() {
        None
    } else {
        page.inserts.remove(&FOOTINS)
    };
    let body = std::mem::take(&mut page.body);
    let depth = body.depth;
    let mut list: NodeList = Vec::new();
    for (i, &f) in top.iter().enumerate() {
        if i > 0 {
            list.push(LNode::glue(p.float_sep));
        }
        list.push(floats[f].vbox.clone().into_vlist());
    }
    if !top.is_empty() {
        list.push(LNode::glue(p.text_float_sep));
    }
    list.push(body.into_vlist());
    if let Some(fn_box) = footnotes {
        list.push(LNode::glue(footins_skip));
        list.extend(folio_layout::output::footnote_rule());
        list.extend(fn_box.list);
    }
    if !bot.is_empty() {
        list.push(LNode::glue(p.text_float_sep));
        for (i, &f) in bot.iter().enumerate() {
            if i > 0 {
                list.push(LNode::glue(p.float_sep));
            }
            list.push(floats[f].vbox.clone().into_vlist());
        }
    }
    let mut b = vpack(
        list,
        folio_layout::PackSpec::Natural,
        Scaled::MAX_DIMEN,
        &super::quiet(),
    )
    .node;
    if bot.is_empty() {
        b.depth = depth;
    }
    page.body = b;
    page
}

fn float_page(fl: &[usize], floats: &[FloatBox], p: &FloatParams, g: &Geometry) -> Page {
    let fil = Glue {
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        ..Glue::ZERO
    };
    let mut list = vec![LNode::glue(fil)];
    for (i, &f) in fl.iter().enumerate() {
        if i > 0 {
            list.push(LNode::glue(p.fp_sep));
        }
        list.push(floats[f].vbox.clone().into_vlist());
    }
    list.push(LNode::glue(fil));
    let body = vpack(
        list,
        folio_layout::PackSpec::Exactly(g.text_height),
        Scaled::MAX_DIMEN,
        &super::quiet(),
    )
    .node;
    Page {
        body,
        inserts: Default::default(),
        marks: Default::default(),
        output_penalty: 10_000,
        cost: 0,
        goal: g.text_height,
    }
}

fn subst(nodes: &[Node], page: &str, left: &str, right: &str) -> Vec<Node> {
    nodes
        .iter()
        .map(|n| match n {
            Node::PageVar(v) => Node::Text(
                match v {
                    PageVar::Page => page,
                    PageVar::LeftMark => left,
                    PageVar::RightMark => right,
                }
                .to_string(),
            ),
            Node::Group(c) => Node::Group(subst(c, page, left, right)),
            Node::Ref { kind, keys, text } if keys.iter().any(|k| k == "LastPage") => Node::Ref {
                kind: *kind,
                keys: keys.clone(),
                text: text.clone(),
            },
            other => other.clone(),
        })
        .collect()
}

impl Engine<'_> {
    fn mark_nodes(s: &str) -> Vec<Node> {
        // marks carry `\quad` as U+2003
        let mut out = Vec::new();
        for (i, part) in s.split('\u{2003}').enumerate() {
            if i > 0 {
                out.push(Node::HSpace {
                    len: crate::tree::LengthExpr("1em".into()),
                    star: false,
                });
            }
            for (j, w) in part.split(' ').enumerate() {
                if j > 0 {
                    out.push(Node::Space);
                }
                for (k, x) in w.split('\u{a0}').enumerate() {
                    if k > 0 {
                        out.push(Node::ControlSpace);
                    }
                    if !x.is_empty() {
                        out.push(Node::Text(x.to_string()));
                    }
                }
            }
        }
        out
    }

    /// The head and foot lines of a page in `style`.
    #[allow(clippy::too_many_lines)]
    fn head_foot(
        &mut self,
        style: &str,
        num: &str,
        left: &str,
        right: &str,
        even: bool,
        g: &Geometry,
    ) -> (NodeList, NodeList) {
        self.ctx.push(super::Ctx::new(
            super::CtxKind::HBox,
            g.text_width,
            Scaled::ZERO,
        ));
        self.push_state();
        self.font_decl(crate::tree::FontDecl::Normal);
        self.font_decl(crate::tree::FontDecl::Size(Size::Normal));
        let fil = || Node::HFill(1);
        let res = match style {
            "empty" => (Vec::new(), Vec::new()),
            "headings" | "myheadings" => {
                let twoside = self.doc.class.twoside;
                let mk = |e: &mut Self, s: &str| -> Vec<Node> {
                    let mut v = vec![Node::Font(crate::tree::FontDecl::Shape(
                        crate::tree::Shape::Slanted,
                    ))];
                    v.extend(Self::mark_nodes(s));
                    let _ = e;
                    v
                };
                let head = if twoside && even {
                    let mut v = vec![Node::Text(num.to_string()), fil()];
                    v.push(Node::Group(mk(self, left)));
                    v
                } else {
                    let m = if twoside {
                        right
                    } else if right.is_empty() {
                        left
                    } else {
                        right
                    };
                    let mut v = vec![Node::Group(mk(self, m))];
                    v.push(fil());
                    v.push(Node::Text(num.to_string()));
                    v
                };
                let h = self.hlist_of(&head);
                (h, Vec::new())
            }
            "fancy" => {
                let fancy = self.doc.settings.fancy.clone();
                let pick = |fields: &[(String, Vec<Node>)], pos: char| -> Vec<Node> {
                    let eo = if even { 'E' } else { 'O' };
                    let mut r = Vec::new();
                    for (sel, c) in fields {
                        let has_pos = sel.contains(pos) || !sel.contains(['L', 'C', 'R']);
                        let has_eo = sel.contains(eo) || !sel.contains(['E', 'O']);
                        if has_pos && has_eo {
                            r = c.clone();
                        }
                    }
                    subst(&r, num, left, right)
                };
                let build = |e: &mut Self, fields: &[(String, Vec<Node>)]| -> NodeList {
                    // fancyhdr sets each field as \parbox[b]{..}{..\strut}
                    let bs = e.baselineskip().width;
                    let strut = || Node::Rule {
                        raise: Some(crate::tree::LengthExpr(format!(
                            "-{}sp",
                            bs.xn_over_d(3, 10).0
                        ))),
                        width: crate::tree::LengthExpr("0pt".into()),
                        height: crate::tree::LengthExpr(format!("{}sp", bs.0)),
                    };
                    let with_strut = |mut v: Vec<Node>| {
                        v.push(strut());
                        v
                    };
                    let l = e.hbox_of(&with_strut(pick(fields, 'L')));
                    let c = e.hbox_of(&with_strut(pick(fields, 'C')));
                    let r = e.hbox_of(&with_strut(pick(fields, 'R')));
                    let w = g.text_width;
                    let lw = l.width;
                    let rw = r.width;
                    let cw = c.width;
                    let _ = (w, cw);
                    vec![
                        l.into_hlist(),
                        LNode::kern(-lw),
                        LNode::glue(Glue::fill_both()),
                        c.into_hlist(),
                        LNode::glue(Glue::fill_both()),
                        LNode::kern(-rw),
                        r.into_hlist(),
                    ]
                };
                let mut head = build(self, &fancy.head);
                let mut foot = build(self, &fancy.foot);
                let hr = fancy
                    .head_rule
                    .clone()
                    .or_else(|| self.doc.settings.names.get("headrulewidth").cloned())
                    .unwrap_or_else(|| "0.4pt".into());
                let hr = self
                    .doc
                    .settings
                    .names
                    .get("headrulewidth")
                    .cloned()
                    .unwrap_or(hr);
                let hrw = self.dimen_of(&hr);
                if hrw > Scaled::ZERO {
                    // \headrule under the head line: a vbox with the line and the rule
                    let line = hbox_to(std::mem::take(&mut head), g.text_width);
                    let v = vbox_nat(vec![
                        line.into_hlist(),
                        LNode::Rule(Rule {
                            width: Some(g.text_width),
                            height: Some(hrw),
                            depth: Some(Scaled::ZERO),
                        }),
                        LNode::kern(-hrw),
                    ]);
                    let mut v = v;
                    let h = v.height + v.depth;
                    v.depth = Scaled::ZERO;
                    v.height = h;
                    head = vec![v.into_vlist()];
                }
                let fr = self
                    .doc
                    .settings
                    .names
                    .get("footrulewidth")
                    .cloned()
                    .unwrap_or_else(|| "0pt".into());
                let frw = self.dimen_of(&fr);
                if frw > Scaled::ZERO {
                    let skip = self.baselineskip().width.xn_over_d(3, 10);
                    let line = hbox_to(std::mem::take(&mut foot), g.text_width);
                    let lh = line.height;
                    let v = vbox_nat(vec![
                        LNode::kern(-skip - frw),
                        LNode::Rule(Rule {
                            width: Some(g.text_width),
                            height: Some(frw),
                            depth: Some(Scaled::ZERO),
                        }),
                        LNode::kern(skip),
                        line.into_hlist(),
                    ]);
                    let mut v = v;
                    let total = v.height + v.depth;
                    let d = v.depth;
                    v.height = lh.max(total - d);
                    foot = vec![v.into_vlist()];
                }
                (head, foot)
            }
            _ => {
                // plain
                let foot = vec![fil(), Node::Text(num.to_string()), fil()];
                let f = self.hlist_of(&foot);
                (Vec::new(), f)
            }
        };
        self.pop_state();
        self.ctx.pop();
        let _ = hbox_nat;
        res
    }
}

trait FillBoth {
    fn fill_both() -> Glue;
}

impl FillBoth for Glue {
    fn fill_both() -> Glue {
        Glue {
            stretch: Scaled::pt(1),
            stretch_order: Order::Fill,
            shrink: Scaled::pt(1),
            shrink_order: Order::Fill,
            ..Glue::ZERO
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fb(h: i32, t: bool, b: bool, p: bool, here: bool) -> FloatBox {
        FloatBox {
            kind: 0,
            vbox: BoxNode {
                height: Scaled::pt(h),
                ..BoxNode::default()
            },
            h: here,
            t,
            b,
            p,
            bang: false,
            in_par: false,
        }
    }

    fn placer(fl: &[FloatBox]) -> Placer<'_> {
        let mut p = Placer {
            p: FloatParams::default(),
            colht: Scaled::pt(550),
            floats: fl,
            s: FloatState::default(),
            t_added: Vec::new(),
        };
        p.reset();
        p
    }

    #[test]
    fn s6_3_floats_f4_top_float_when_room() {
        let fl = [fb(100, true, true, true, false)];
        let mut p = placer(&fl);
        assert_eq!(
            p.add(0, Scaled::pt(50), false, &[]),
            Placed::Top(Scaled::pt(120))
        );
        assert_eq!(p.s.toplist, vec![0]);
    }

    #[test]
    fn s6_3_floats_f4_too_big_for_topfraction_goes_bottom_or_defers() {
        // 400pt > 0.7 × 550pt = 385pt: not on top; 400 > 0.3 × 550: not at the bottom
        let fl = [fb(400, true, true, true, false)];
        let mut p = placer(&fl);
        assert_eq!(p.add(0, Scaled::pt(10), false, &[]), Placed::Deferred);
        p.defer(0);
        // §F.6: a float page needs more than floatpagefraction × colht = 275pt
        assert_eq!(p.float_page(false), Some(vec![0]));
    }

    #[test]
    fn s6_3_floats_f4_here_float() {
        let fl = [fb(50, true, true, true, true)];
        let mut p = placer(&fl);
        assert_eq!(p.add(0, Scaled::pt(100), false, &[]), Placed::Here);
    }

    #[test]
    fn s6_3_floats_f3_order_within_kind() {
        let fl = [
            fb(400, false, false, true, false),
            fb(50, true, true, true, false),
        ];
        let mut p = placer(&fl);
        assert_eq!(p.add(0, Scaled::pt(10), false, &[]), Placed::Deferred);
        p.defer(0);
        let deferred = p.s.deferlist.clone();
        // the second figure may not overtake the deferred first one
        assert_eq!(p.add(1, Scaled::pt(10), false, &deferred), Placed::Deferred);
    }

    #[test]
    fn s6_3_floats_f6_small_floats_need_clearpage() {
        let fl = [fb(50, false, false, true, false)];
        let mut p = placer(&fl);
        p.defer(0);
        assert_eq!(p.float_page(false), None);
        assert_eq!(p.float_page(true), Some(vec![0]));
    }

    #[test]
    fn s6_3_floats_f4_bang_relaxes_textfraction() {
        let mut f = fb(500, true, false, false, false);
        f.bang = true;
        let fl = [f];
        let mut p = placer(&fl);
        assert_eq!(
            p.add(0, Scaled::pt(10), false, &[]),
            Placed::Top(Scaled::pt(520))
        );
    }

    #[test]
    fn s6_3_floats_f4_resethfps_h_becomes_ht() {
        // floats.md §F.11.9: a deferred `h`-only float gets `t`
        let fl = [fb(300, false, false, false, true)];
        let mut p = placer(&fl);
        assert_eq!(p.add(0, Scaled::pt(400), false, &[]), Placed::Deferred);
        p.defer(0);
        p.reset();
        let pending = std::mem::take(&mut p.s.deferlist);
        assert_eq!(pending, vec![0]);
        assert_eq!(
            p.add(0, Scaled::ZERO, true, &[]),
            Placed::Top(Scaled::pt(320))
        );
    }

    #[test]
    fn s6_3_floats_f1_fractions_scale_like_tex() {
        // floats.md §F.11.8: 0.85\@colht with TeX's decimal scanning
        let f = crate::keyval::parse_factor("0.85").unwrap_or_default();
        assert_eq!(f, 55_706);
        assert_eq!(
            scale(Scaled::pt(100), f),
            Scaled::pt(100).xn_over_d(f, 65_536)
        );
        assert_eq!(scale(Scaled::pt(100), 65_536), Scaled::pt(100));
        assert_eq!(scale(Scaled::pt(100), 2 * 65_536 + 32_768), Scaled::pt(250));
    }
}
