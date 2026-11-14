//! Page building with float placement (SPEC §6.3, `spec/floats.md`) and page
//! composition (head, foot, page numbers, marks).
//!
//! The main vertical list is fed to the TeX page builder one item at a time. Floats are
//! placed with the explicit algorithm of `spec/floats.md` (§F.4 when a float is read,
//! §F.5 when a page starts, §F.6 float pages, §F.7 `\clearpage`); top and bottom floats
//! reserve space on the current page through [`PageBuilder::reserve`]. revtex's last
//! page is balanced as ltxgrid's `\balance@two` (`balance_last_page`; multicol's
//! balancing is `Loop::multicol`).

use super::{hbox_nat, hbox_to, vbox_nat, Engine, FloatBox, PageMarker, PageRefs, VItem};
use crate::class::{self, Geometry};
use crate::counters::NumStyle;
use crate::tree::{Node, PageVar, Size};
use folio_layout::{
    compose_page, vpack, BoxNode, Glue, Node as LNode, NodeList, Order, Page, PageBox, PageBuilder,
    PageLayout, PageParams, Rule, Scaled, Whatsit, FOOTINS, FOOTINS_B,
};

/// The insertion class that carries `\vadjust` material (multicol's `\columnbreak` in
/// a paragraph) out of a line into the vertical list.
pub(crate) const VADJUST: u8 = 253;

/// The insertion class that carries a margin note out of its line (SPEC §5.4).
pub(crate) const MARGIN: u8 = 252;

/// LaTeX's `\@kludgeins`: `\enlargethispage` is an insertion of negative height
/// (`\count` 1000), so the page goal grows where it is read, and a float's
/// `\@reinserts` puts it back after the page's footnotes.
pub(crate) const KLUDGE: u8 = 255;

/// The insertion class that marks where a float environment ended in a paragraph
/// (LaTeX's `\vadjust{\penalty-10004..}` of `\end@float` in horizontal mode): the
/// float is placed after the line that holds the mark (floats.md §F.11.2). The float's
/// number is the insert's `float_cost`; the list is empty.
pub(crate) const FLOAT_ANCHOR: u8 = 251;

/// The `\enlargethispage` amount of a fired page: its `\@kludgeins` insertions (each
/// a `\kern-d`), so the page they landed on grows, not the page being filled when the
/// command was read (a paragraph's last line can still move to the next page).
fn kludge(page: &Page) -> Scaled {
    page.inserts
        .get(&KLUDGE)
        .map_or(Scaled::ZERO, |b| -b.height)
}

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
    /// `\@fptop`
    pub fp_top: Glue,
    /// `\@fpbot`
    pub fp_bot: Glue,
    /// `\@dblfpsep`
    pub dbl_fp_sep: Glue,
    /// `\@dblfptop`
    pub dbl_fp_top: Glue,
    /// `\@dblfpbot`
    pub dbl_fp_bot: Glue,
    /// flafter: a float never goes to the top of the column it appears in.
    pub flafter: bool,
    /// `dbltopnumber`
    pub dbl_top_number: i32,
    /// `\dbltopfraction` (65536 = 1.0)
    pub dbl_top_fraction: i32,
    /// `\dblfloatpagefraction` (65536 = 1.0)
    pub dbl_float_page_fraction: i32,
    /// `\dblfloatsep`
    pub dbl_float_sep: Glue,
    /// `\dbltextfloatsep`
    pub dbl_text_float_sep: Glue,
}

/// article's `\@fpsep` (and `\@dblfpsep`): 8pt plus 2fil.
const FP_SEP: Glue = Glue {
    width: Scaled(8 * 65536),
    stretch: Scaled(2 * 65536),
    shrink: Scaled(0),
    stretch_order: Order::Fil,
    shrink_order: Order::Normal,
};

/// article's `\@fptop` and `\@fpbot` (and the `\@dbl..` ones): 0pt plus 1fil.
const FP_FIL: Glue = Glue {
    width: Scaled(0),
    stretch: Scaled(65536),
    shrink: Scaled(0),
    stretch_order: Order::Fil,
    shrink_order: Order::Normal,
};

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
            fp_sep: FP_SEP,
            fp_top: FP_FIL,
            fp_bot: FP_FIL,
            dbl_fp_sep: FP_SEP,
            dbl_fp_top: FP_FIL,
            dbl_fp_bot: FP_FIL,
            flafter: false,
            dbl_top_number: 2,
            dbl_top_fraction: 45875,
            dbl_float_page_fraction: 32768,
            dbl_float_sep: Glue::new(Scaled::pt(12), Scaled::pt(2), Scaled::pt(2)),
            dbl_text_float_sep: Glue::new(Scaled::pt(20), Scaled::pt(2), Scaled::pt(4)),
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
        if e.doc.class.family == crate::tree::ClassFamily::Ams {
            // amsart.cls/amsbook.cls: four floats of each kind, fractions .97/.03/.9,
            // their own separators, float pages from the top (`\@fptop` 0pt, `\@fpsep`
            // 8pt without the fil) (floats.md §F.1)
            let pt = Scaled::pt;
            let f = |v: &str| crate::keyval::parse_factor(v).unwrap_or(0);
            p.top_number = 4;
            p.bottom_number = 4;
            p.total_number = 4;
            p.dbl_top_number = 4;
            p.top_fraction = f(".97");
            p.bottom_fraction = f(".97");
            p.text_fraction = f(".03");
            p.float_page_fraction = f(".9");
            p.dbl_top_fraction = f(".97");
            p.dbl_float_page_fraction = f(".9");
            p.float_sep = Glue::new(pt(12), pt(6), pt(4));
            p.text_float_sep = Glue::new(pt(15), pt(8), pt(5));
            p.in_text_sep = Glue::new(pt(12), pt(6), pt(4));
            p.dbl_float_sep = Glue::new(pt(12), pt(6), pt(4));
            p.dbl_text_float_sep = Glue::new(pt(15), pt(8), pt(5));
            p.fp_top = Glue::fixed(Scaled::ZERO);
            p.fp_sep = Glue::fixed(pt(8));
        }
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
        p.dbl_top_fraction = frac("dbltopfraction", p.dbl_top_fraction);
        p.dbl_float_page_fraction = frac("dblfloatpagefraction", p.dbl_float_page_fraction);
        let count = |n: &str, d: i32| -> i32 {
            names
                .get(&format!("c@{n}"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(d)
        };
        p.top_number = count("topnumber", p.top_number);
        p.bottom_number = count("bottomnumber", p.bottom_number);
        p.total_number = count("totalnumber", p.total_number);
        p.dbl_top_number = count("dbltopnumber", p.dbl_top_number);
        // size12.clo (bk12.clo, scrsize12pt.clo, mem12.clo): wider separators
        let class = &e.doc.class;
        let family = class.family;
        let standard = matches!(class.name.as_str(), "article" | "report" | "book")
            && family == crate::tree::ClassFamily::Standard;
        if class.size == 12
            && (standard
                || matches!(
                    family,
                    crate::tree::ClassFamily::Koma(_) | crate::tree::ClassFamily::Memoir
                ))
        {
            let pt = Scaled::pt;
            let minus = if family == crate::tree::ClassFamily::Memoir {
                2
            } else {
                4
            };
            p.float_sep = Glue::new(pt(12), pt(2), pt(minus));
            p.in_text_sep = Glue::new(pt(14), pt(4), pt(4));
            p.dbl_float_sep = Glue::new(pt(14), pt(2), pt(4));
            let fp = Glue {
                width: pt(10),
                ..FP_SEP
            };
            p.fp_sep = fp;
            p.dbl_fp_sep = fp;
        }
        if let Some(g) = e.register("dblfloatsep") {
            p.dbl_float_sep = g;
        }
        if let Some(g) = e.register("dbltextfloatsep") {
            p.dbl_text_float_sep = g;
        }
        if let Some(g) = e.register("floatsep") {
            p.float_sep = g;
        }
        if let Some(g) = e.register("textfloatsep") {
            p.text_float_sep = g;
        }
        if let Some(g) = e.register("intextsep") {
            p.in_text_sep = g;
        }
        p.flafter = e.doc.settings.packages.contains_key("flafter");
        for (name, slot) in [
            ("@fpsep", &mut p.fp_sep),
            ("@fptop", &mut p.fp_top),
            ("@fpbot", &mut p.fp_bot),
            ("@dblfpsep", &mut p.dbl_fp_sep),
            ("@dblfptop", &mut p.dbl_fp_top),
            ("@dblfpbot", &mut p.dbl_fp_bot),
        ] {
            if let Some(g) = e.register(name) {
                *slot = g;
            }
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
        /// A blank page of a clearing command: the `\pagecolor`/`\nopagecolor` and
        /// `\pagestyle` given since the last page shipped, which are in force on it
        /// (given after the clearing, they are not).
        blank_markers: Vec<PageMarker>,
    },
    /// A two-column page (`\@outputdblcol`, SPEC §6.3 item 5).
    Double {
        /// The first column.
        left: Col,
        /// The second column.
        right: Col,
        /// Double-column top floats (`\@dbltoplist`).
        dbl: Vec<usize>,
        /// Double-column bottom floats (dblfloatfix/stfloats `\@dblbotlist`).
        dbl_bot: Vec<usize>,
        /// The `\@topnewpage` box.
        top: Option<BoxNode>,
        /// `\@colht` of both columns.
        colht: Scaled,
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
    /// `\@dbltopnum` (−1 after `\@topnewpage`)
    pub dbltopnum: i32,
    /// `\@dbltoproom`
    pub dbltoproom: Scaled,
    /// `\@textmin` of `\@dblfloatplacement` (`\@colht − \@dbltoproom`)
    pub dbltextmin: Scaled,
    /// Double-column top floats of the current page.
    pub dbltoplist: Vec<usize>,
    /// dblfloatfix (or stfloats) is loaded: double-column floats may take `b`.
    pub dbl_bottom: bool,
    /// `\@dblbotnum`
    pub dblbotnum: i32,
    /// Double-column bottom floats of the current page (dblfloatfix's `\@dblbotlist`).
    pub dblbotlist: Vec<usize>,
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
    /// `\textheight`: a float box is never taller (`\@largefloatcheck`).
    pub text_height: Scaled,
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
        // `\@testwrongwidth`: a double-column float never goes into a column
        if only_p || fl.wide {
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
        if folio_layout::debug_var("FOLIO_DBG_FLOATS") {
            eprintln!(
                "DBGF float={f} ht={h} pageht={pageht} next={next_col} colroom={} toproom={} botroom={} colnum={colnum} deferred={:?}",
                self.s.colroom, self.s.toproom, self.s.botroom, blocked_by
            );
        }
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
            // flafter's \@addtocurcol tries the bottom only
            if fl_t
                && topnum > 0
                && (next_col || !self.p.flafter)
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

    /// §F.6 `try_float_page`; `force`: §F.7's `make_float_page`. Only single-column
    /// floats go on a float column (`\@testwrongwidth`).
    pub fn float_page(&mut self, force: bool) -> Option<Vec<usize>> {
        let fpmin = scale(self.colht, self.p.float_page_fraction);
        self.try_fcolumn(force, false, self.colht, fpmin)
    }

    /// §F.9: a page of double-column floats (`\@tryfcolumn` under
    /// `\@dblfloatplacement`: `\textheight` high, `\dblfloatpagefraction`).
    pub fn dbl_float_page(&mut self, force: bool, text_height: Scaled) -> Option<Vec<usize>> {
        let fpmin = scale(text_height, self.p.dbl_float_page_fraction);
        self.try_fcolumn(force, true, text_height, fpmin)
    }

    fn try_fcolumn(
        &mut self,
        force: bool,
        wide: bool,
        colht: Scaled,
        fpmin: Scaled,
    ) -> Option<Vec<usize>> {
        let l = std::mem::take(&mut self.s.deferlist);
        let fpmin = if force { Scaled(-1) } else { fpmin };
        let mut failed: Vec<usize> = Vec::new();
        for (i, &f) in l.iter().enumerate() {
            let ok_p = force || self.floats[f].p;
            // `\@xtryfc`: `\ht > \@colht` fails even under `\@makefcolumn` (a float
            // taller than a column under double-column floats waits for the next page);
            // the box is at most `\textheight` (`\@largefloatcheck`)
            if !ok_p
                || self.floats[f].wide != wide
                || self.blocked(f, &failed)
                || ht(&self.floats[f]).min(self.text_height) > colht
            {
                failed.push(f);
                continue;
            }
            let mut page = vec![f];
            let mut h = ht(&self.floats[f]);
            let mut fail: Vec<usize> = Vec::new();
            let fp_sep = if wide {
                self.p.dbl_fp_sep.width
            } else {
                self.p.fp_sep.width
            };
            for &g in &l[i + 1..] {
                let both: Vec<usize> = failed.iter().chain(&fail).copied().collect();
                let ok = force || self.floats[g].p;
                if !ok
                    || self.floats[g].wide != wide
                    || self.blocked(g, &both)
                    || h + fp_sep + ht(&self.floats[g]) > colht
                {
                    fail.push(g);
                } else {
                    page.push(g);
                    h += fp_sep + ht(&self.floats[g]);
                }
            }
            if h > fpmin {
                // `\@vtryfc`: `\@failedlist\@flfail`, in list order (not by number)
                self.s.deferlist = failed.iter().chain(&fail).copied().collect();
                return Some(page);
            }
            failed.push(f);
        }
        self.s.deferlist = l;
        None
    }

    /// `\@dblfloatplacement` with `\@colht` = `colht` (at the start of a page).
    pub fn dbl_reset(&mut self) {
        self.s.dbltopnum = self.p.dbl_top_number;
        // dblfloatfix: \c@dblbotnumber 2
        self.s.dblbotnum = 2;
        self.s.dbltoproom = scale(self.colht, self.p.dbl_top_fraction);
        self.s.dbltextmin = self.colht - self.s.dbltoproom;
    }

    /// `\@addtodblcol` (floats.md §F.9): a deferred double-column float goes to the
    /// top of the page being started if it has `t`, `\@dbltopnum` allows it and it
    /// fits in `\@dbltoproom` (plus `\@textmin` for `!`); `\@colht` shrinks by its
    /// height and separator. `blocked_by`: the floats re-deferred so far.
    pub fn add_dbl(&mut self, f: usize, blocked_by: &[usize]) -> bool {
        let fl = &self.floats[f];
        if !fl.wide {
            return false;
        }
        if !(fl.t || self.t_added.contains(&f)) {
            return self.add_dbl_bottom(f, blocked_by);
        }
        let num = self.relax(f, self.s.dbltopnum);
        if num <= 0 {
            return self.add_dbl_bottom(f, blocked_by);
        }
        let h = ht(fl);
        let fits = self.s.dbltoproom > h || (fl.bang && self.s.dbltoproom + self.s.dbltextmin > h);
        if !fits || self.blocked(f, blocked_by) {
            return self.add_dbl_bottom(f, blocked_by);
        }
        let sep = if self.s.dbltoplist.is_empty() {
            self.p.dbl_text_float_sep.width
        } else {
            self.p.dbl_float_sep.width
        };
        self.s.dbltoproom -= h + sep;
        self.colht -= h + sep;
        self.s.dbltopnum = num - 1;
        self.s.dbltoplist.push(f);
        true
    }
}

impl Placer<'_> {
    /// dblfloatfix's second half of `\@addtodblcol` (floats.md §F.9): a deferred
    /// double-column float with `b` that did not go to the top goes to the bottom of the
    /// page being started if `\@dblbotnum` allows it and it fits in the double-column
    /// room left (`\@dbltoproom`, shared with the top floats; plus `\@textmin` for `!`).
    fn add_dbl_bottom(&mut self, f: usize, blocked_by: &[usize]) -> bool {
        let fl = &self.floats[f];
        if !self.s.dbl_bottom || !fl.b || self.s.dblbotnum <= 0 {
            return false;
        }
        let h = ht(fl);
        let fits = self.s.dbltoproom > h || (fl.bang && self.s.dbltoproom + self.s.dbltextmin > h);
        if !fits || self.blocked(f, blocked_by) {
            return false;
        }
        let sep = if self.s.dblbotlist.is_empty() {
            self.p.dbl_text_float_sep.width
        } else {
            self.p.dbl_float_sep.width
        };
        self.s.dbltoproom -= h + sep;
        self.colht -= h + sep;
        self.s.dblbotnum -= 1;
        self.s.dblbotlist.push(f);
        true
    }
}

/// A finished column (or, in one-column mode, a page body) before composition.
#[derive(Debug)]
pub enum Col {
    /// Text with its top and bottom floats.
    Text {
        /// The page builder's page.
        page: Page,
        /// Top floats.
        top: Vec<usize>,
        /// Bottom floats.
        bot: Vec<usize>,
        /// `\enlargethispage` amount.
        enlarge: Scaled,
    },
    /// A float column (§F.6).
    Floats(Vec<usize>),
    /// An empty column (`\vbox{}` of `\@doclearpage`).
    Empty,
}

struct Loop<'f> {
    pb: PageBuilder,
    placer: Placer<'f>,
    out: Vec<OutPage>,
    /// Pages the builder fired that are not shipped yet (moved out of it, not copied).
    fired: std::collections::VecDeque<folio_layout::Page>,
    geom: Geometry,
    reserved: Scaled,
    /// The last penalty contributed (glue, kerns and whatsits aside) forbids a break:
    /// LaTeX's `\if@nobreak` after a heading.
    nobreak: bool,
    /// The document's `\parskip` (taken back after a float placed here).
    parskip: Glue,
    /// `\if@twocolumn` (SPEC §6.3 item 5).
    twocol: bool,
    /// The left column of the page being built (`\@leftcolumn`; `None`: the next
    /// column is the first).
    left: Option<Col>,
    /// The `\@topnewpage` box of the page being built.
    top_box: Option<BoxNode>,
    /// `\prevdepth` of the main vertical list (the last box's depth; `None` after a
    /// rule): `\newpage` skips back over it (floats.md §F.7).
    prev_depth: Option<Scaled>,
    /// `\maxdepth`.
    max_depth: Scaled,
    /// ltxgrid (revtex) redefines `\newpage` and `\clearpage` without the kernel's
    /// `\vskip -\prevdepth`.
    ltxgrid: bool,
    /// `1.5\baselineskip`: a column with less room for text holds only its floats.
    min_room: Scaled,
    /// The `\pagecolor`/`\nopagecolor` and `\pagestyle` markers contributed since a
    /// text page was shipped (a clearing command's blank page is shipped with them in
    /// force).
    pending_markers: Vec<PageMarker>,
}

fn page_params(e: &Engine<'_>, g: &Geometry) -> PageParams {
    let size = e.doc.class.size;
    // a class module's \topskip and \maxdepth (SPEC §5.7), else size1x.clo's
    let top = e
        .register("topskip")
        .map_or(Scaled::pt(i32::from(size)), |x| x.width);
    let mut p = PageParams::latex_article_10pt();
    p.vsize = g.text_height;
    p.top_skip = Glue::fixed(top);
    p.max_depth = e.register("maxdepth").map_or(top.div_int(2), |x| x.width);
    if let Some(c) = p.inserts.get_mut(&FOOTINS) {
        c.skip = e.footins_skip();
    }
    // manyfoot's levels (acmart's addresses and copyright notes): each note brings
    // its own `\skip\footins`
    let mut b = folio_layout::page::InsertClass::latex_footnotes();
    b.skip = Glue::ZERO;
    p.inserts.insert(FOOTINS_B, b);
    p.inserts.insert(
        KLUDGE,
        folio_layout::page::InsertClass {
            skip: Glue::ZERO,
            count: 1000,
            max_size: Scaled::MAX_DIMEN,
        },
    );
    p
}

impl Loop<'_> {
    fn pageht(&self) -> Scaled {
        if !self.fired.is_empty() || !self.pb.pages().is_empty() {
            return Scaled::ZERO;
        }
        // \@specialoutput: \ht\@holdpg + \@pagedp + \ht\footins + \skip\footins
        self.pb.page_total() + self.pb.page_depth() + self.pb.inserts_height()
    }

    fn contribute(&mut self, n: LNode) {
        match &n {
            LNode::Penalty(p) => self.nobreak = *p >= 10_000,
            LNode::Glue(_) | LNode::Kern(_) | LNode::Whatsit(_) | LNode::Mark(_) => {}
            _ => self.nobreak = false,
        }
        match &n {
            LNode::HList(b) | LNode::VList(b) => self.prev_depth = Some(b.depth),
            LNode::Rule(_) => self.prev_depth = None,
            _ => {}
        }
        self.pb.contribute([n]);
        self.check_fired();
    }

    fn check_fired(&mut self) {
        loop {
            self.fire_pending();
            if !self.pb.has_pending() {
                return;
            }
            // the builder paused after a page, as TeX runs \output there
            self.pb.resume();
        }
    }

    fn fire_pending(&mut self) {
        loop {
            self.fired.extend(self.pb.take_pages());
            let Some(page) = self.fired.pop_front() else {
                break;
            };
            if folio_layout::debug_var("FOLIO_DBG_PAGES") {
                eprintln!(
                    "DBGP col goal={} cost={} pen={} ht={} top={:?} bot={:?} colht={}",
                    page.goal,
                    page.cost,
                    page.output_penalty,
                    page.body.height,
                    self.placer.s.toplist,
                    self.placer.s.botlist,
                    self.placer.colht
                );
            }
            let top = std::mem::take(&mut self.placer.s.toplist);
            let bot = std::mem::take(&mut self.placer.s.botlist);
            let enlarge = kludge(&page);
            self.ship(Col::Text {
                page,
                top,
                bot,
                enlarge,
            });
            self.start_column();
        }
    }

    /// `\@opcol`: a column is finished. In one column it is a page; in two columns
    /// the first is kept and the second completes the page (`\@outputdblcol`), after
    /// which the next page starts with its double-column floats (`\@startdblcolumn`).
    fn ship(&mut self, col: Col) {
        let geom = Box::new(self.geom.clone());
        if matches!(col, Col::Text { .. }) {
            self.pending_markers.clear();
        }
        if !self.twocol {
            match col {
                Col::Text {
                    page,
                    top,
                    bot,
                    enlarge,
                } => self.out.push(OutPage::Text {
                    page,
                    top,
                    bot,
                    geom,
                    enlarge,
                }),
                Col::Floats(floats) => self.out.push(OutPage::Floats {
                    floats,
                    geom,
                    blank_markers: Vec::new(),
                }),
                Col::Empty => {}
            }
            return;
        }
        let Some(left) = self.left.take() else {
            self.left = Some(col);
            return;
        };
        self.out.push(OutPage::Double {
            left,
            right: col,
            dbl: std::mem::take(&mut self.placer.s.dbltoplist),
            dbl_bot: std::mem::take(&mut self.placer.s.dblbotlist),
            top: self.top_box.take(),
            colht: self.placer.colht,
            geom,
        });
        self.placer.colht = self.geom.text_height;
        self.start_dbl();
    }

    /// `\@dblfloatplacement` + `\@startdblcolumn` (floats.md §F.9).
    fn start_dbl(&mut self) {
        loop {
            self.placer.dbl_reset();
            if let Some(fp) = self.placer.dbl_float_page(false, self.geom.text_height) {
                self.out.push(OutPage::Floats {
                    floats: fp,
                    geom: Box::new(self.geom.clone()),
                    blank_markers: Vec::new(),
                });
                continue;
            }
            let pending = std::mem::take(&mut self.placer.s.deferlist);
            for f in pending {
                let redeferred = self.placer.s.deferlist.clone();
                if !self.placer.add_dbl(f, &redeferred) {
                    self.placer.s.deferlist.push(f);
                }
            }
            return;
        }
    }

    /// §F.5 (`\@floatplacement` + `\@startcolumn`, repeated while float columns are
    /// made).
    fn start_column(&mut self) {
        self.start_column_with(true);
    }

    /// [`Self::start_column`]; `check`: end the column when its floats leave too little
    /// room for text (not inside `\@doclearpage`, which returns them to the deferred
    /// list anyway).
    fn start_column_with(&mut self, check: bool) {
        loop {
            self.placer.reset();
            self.pb.set_vsize(self.placer.colht);
            if self.reserved != Scaled::ZERO {
                // the builder has already applied the reservation to the fired page
                self.reserved = Scaled::ZERO;
            }
            if let Some(fp) = self.placer.float_page(false) {
                self.ship(Col::Floats(fp));
                continue;
            }
            let pending = std::mem::take(&mut self.placer.s.deferlist);
            for f in pending {
                let redeferred = self.placer.s.deferlist.clone();
                let res = self.placer.add(f, Scaled::ZERO, true, &redeferred);
                match res {
                    Placed::Top(h) => {
                        self.pb.reserve(h);
                        self.reserved += h;
                    }
                    Placed::Bottom(h) => {
                        self.pb.reserve(h);
                        self.pb.bottom_float();
                        self.reserved += h;
                    }
                    Placed::Here | Placed::Deferred => {
                        if self.placer.floats[f].wide {
                            self.placer.s.deferlist.push(f);
                        } else {
                            self.placer.defer(f);
                        }
                    }
                }
            }
            if check {
                self.check_room();
            }
            return;
        }
    }

    /// The end of LaTeX's `\output`: when the floats leave less than
    /// `1.5\baselineskip` (and less than `\textheight`) for text, "Text page contains
    /// only floats" and `\@emptycol` (`\vbox{}\penalty-\@M` ahead of the waiting
    /// material) ends the column (floats.md §F.4). `true` if it did.
    fn check_room(&mut self) -> bool {
        let room = self.placer.s.colroom;
        if room < self.min_room && room < self.geom.text_height {
            self.pb
                .contribute_front([LNode::empty_hbox(Scaled::ZERO), LNode::Penalty(-10_000)]);
            return true;
        }
        false
    }

    fn float(&mut self, f: usize) {
        // the float's \penalty-10004 is a breakpoint: an overfull page fires first
        self.pb.float_point();
        self.check_fired();
        let pageht = self.pageht();
        // otherwise \output holds the page and puts it back (`\@holdpg`): it is built
        // again with the goal the placement leaves
        self.pb.restart();
        let deferred = self.placer.s.deferlist.clone();
        if self.placer.floats[f].wide {
            // \end@dblfloat: always deferred to a later page (§F.9)
            self.placer.s.deferlist.push(f);
            self.after_float();
            return;
        }
        let res = self.placer.add(f, pageht, false, &deferred);
        match res {
            Placed::Here => {
                // the float's box does not change `\prevdepth` (`\@specialoutput`
                // restores it)
                let prev_depth = self.prev_depth;
                let sep = self.placer.p.in_text_sep;
                let b = self.placer.floats[f].vbox.clone();
                // \@addtocurcol: \nobreak after a heading, else \addpenalty\interlinepenalty
                self.output_addpenalty();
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
                self.prev_depth = prev_depth;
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
        if matches!(res, Placed::Top(_) | Placed::Bottom(_)) {
            self.check_room();
        }
        if res != Placed::Here {
            self.after_float();
        }
    }

    /// The end of `\@specialoutput` for a float not placed here: `\nobreak` after a
    /// heading, else `\addpenalty\interlinepenalty` (a breakpoint at the float, even
    /// between two lines of a paragraph whose club or widow penalty would cost more);
    /// then the page held back is built again.
    fn after_float(&mut self) {
        self.output_addpenalty();
    }

    /// `\nobreak` after a heading, else `\addpenalty\interlinepenalty` as the output
    /// routine runs it after `\unvbox\@holdpg` (and `\@reinserts`): when the held
    /// page ends with a skip `L` (`\lastskip` ≠ 0; an insertion after it hides it),
    /// `\vskip-L \penalty \vskip L` with no depth term (`\prevdepth` is `-1000pt` in
    /// `\output`), so the breakpoint lies before that skip (floats.md §F.4).
    fn output_addpenalty(&mut self) {
        if self.nobreak {
            self.contribute(LNode::Penalty(10_000));
            return;
        }
        let last = match self.pb.last_contribution() {
            Some(LNode::Glue(g)) if g.spec.width != Scaled::ZERO => Some(*g),
            _ => None,
        };
        let Some(l) = last else {
            self.contribute(LNode::Penalty(0));
            return;
        };
        let back = Glue {
            width: -l.spec.width,
            stretch: -l.spec.stretch,
            shrink: -l.spec.shrink,
            ..l.spec
        };
        self.contribute(LNode::glue(back));
        self.contribute(LNode::Penalty(0));
        self.contribute(LNode::Glue(l));
    }

    /// Floats wait for a later column: on the bottom list of this one, or deferred
    /// (single- and double-column).
    fn floats_waiting(&self) -> bool {
        !self.placer.s.botlist.is_empty() || !self.placer.s.deferlist.is_empty()
    }

    /// `\newpage` (`\vfil\penalty-\@M`): ends the column; nothing on an empty one.
    /// `null`: `\null\newpage`, which ends an empty column too.
    fn newpage(&mut self, null: bool) {
        if null {
            self.contribute(LNode::empty_hbox(Scaled::ZERO));
        }
        self.depth_skip();
        self.contribute(LNode::glue(Glue::fil()));
        self.contribute(LNode::Penalty(-10_000));
    }

    /// placeins' `\FloatBarrier` (floats.md §F.7): when floats wait, the column ends
    /// (`\newpage`), so they get the top of the next one (`\@startcolumn`, and a page's
    /// double-column floats `\@startdblcolumn`); if some still wait, a first column is
    /// `\clearpage`d and a second ends too (`\null\newpage`) before the same test. Then
    /// `\suppressfloats[t]`: later floats do not go above the barrier.
    fn float_barrier(&mut self) {
        if self.floats_waiting() {
            self.newpage(false);
            if self.floats_waiting() {
                if self.twocol && self.left.is_some() {
                    self.newpage(true);
                    if self.floats_waiting() {
                        self.clear(0);
                    }
                } else {
                    self.clear(0);
                }
            }
        }
        self.placer.s.topnum = 0;
    }

    /// §F.7: `\clearpage` (`\@doclearpage`, with its two-column cases).
    /// LaTeX's `\newpage` (since 2020-10) before its `\vfil`: `\vskip -\prevdepth`
    /// (at most `\maxdepth`), so the last line's depth does not count against the
    /// page goal (a page that fits only without it still breaks at the `\newpage`).
    fn depth_skip(&mut self) {
        if self.ltxgrid {
            return;
        }
        if let Some(d) = self.prev_depth.filter(|d| *d > Scaled::ZERO) {
            self.contribute(LNode::glue(Glue::fixed(-d.min(self.max_depth))));
        }
    }

    fn clear(&mut self, double: u8) {
        self.depth_skip();
        self.contribute(LNode::glue(Glue::fil()));
        self.contribute(LNode::Penalty(-10_000));
        // `\clearpage`'s `\vbox{}`
        self.prev_depth = Some(Scaled::ZERO);
        // `\global\@colroom\@colht` of the last `\@doclearpage`: the two-column branch
        // resets `\@colht` to `\textheight` but not `\@colroom`, so the next column's
        // `\vsize` keeps the height the page's double-column floats left
        let mut colroom = self.placer.colht;
        // the `\@doclearpage`s still to run: one, plus the `\vbox{}\clearpage` of an
        // empty second column, plus the `\clearpage` each one queues while floats wait
        // (bounded: each round empties a column or a page)
        let mut pending = 1;
        let mut rounds = 0;
        while pending > 0 && rounds < 16 {
            pending -= 1;
            rounds += 1;
            colroom = self.placer.colht;
            // floats placed on the (empty) new column go to float columns too
            let mut d = std::mem::take(&mut self.placer.s.toplist);
            d.extend(std::mem::take(&mut self.placer.s.botlist));
            d.extend(std::mem::take(&mut self.placer.s.deferlist));
            // `\xdef\@deferlist{\@toplist\@botlist\@deferlist}`: not sorted by number,
            // so a top float goes on the float page before earlier deferred ones
            self.placer.s.deferlist = d;
            if self.reserved != Scaled::ZERO {
                self.pb.reserve(-self.reserved);
                self.reserved = Scaled::ZERO;
            }
            while !self.placer.s.deferlist.is_empty() {
                match self.placer.float_page(true) {
                    Some(fp) => self.ship(Col::Floats(fp)),
                    None => break,
                }
            }
            if self.twocol {
                if self.left.is_some() {
                    // the second column is empty: `\vbox{}\clearpage`, whose `\newpage`
                    // outputs it (`\@startdblcolumn`, `\@startcolumn`) before its own
                    // `\@doclearpage`; this one's `\clearpage` for waiting floats follows
                    let waiting = !self.placer.s.deferlist.is_empty();
                    self.ship(Col::Empty);
                    self.start_column_with(false);
                    pending += 1 + usize::from(waiting);
                    continue;
                }
                // the first column: the double-column floats go to float pages
                let mut d = std::mem::take(&mut self.placer.s.dbltoplist);
                d.extend(std::mem::take(&mut self.placer.s.dblbotlist));
                d.extend(std::mem::take(&mut self.placer.s.deferlist));
                self.placer.s.deferlist = d;
                self.placer.colht = self.geom.text_height;
                if let Some(top) = self.top_box.take() {
                    // `\twocolumn[..]` followed by nothing: its page alone
                    let colht = self.geom.text_height
                        - top.height.min(self.geom.text_height)
                        - self.placer.p.dbl_text_float_sep.width;
                    self.out.push(OutPage::Double {
                        left: Col::Empty,
                        right: Col::Empty,
                        dbl: Vec::new(),
                        dbl_bot: Vec::new(),
                        top: Some(top),
                        colht,
                        geom: Box::new(self.geom.clone()),
                    });
                    // that page is output through `\@outputdblcol` (`\clearpage` adds an
                    // `\hbox{}` while `\@dbltopnum` is -1), whose `\@startcolumn` takes
                    // the full `\@colht` of the next page
                    colroom = self.geom.text_height;
                }
                while !self.placer.s.deferlist.is_empty() {
                    match self.placer.dbl_float_page(true, self.geom.text_height) {
                        Some(fp) => self.out.push(OutPage::Floats {
                            floats: fp,
                            geom: Box::new(self.geom.clone()),
                            blank_markers: Vec::new(),
                        }),
                        None => break,
                    }
                }
            }
            if !self.placer.s.deferlist.is_empty() {
                pending += 1;
            }
        }
        self.placer.reset();
        if self.twocol {
            self.placer.s.colroom = colroom;
        }
        self.pb.set_vsize(self.placer.s.colroom);
        if double > 0 {
            self.out.push(OutPage::Floats {
                floats: vec![match double {
                    2 => usize::MAX - 1,
                    3 => usize::MAX - 2,
                    _ => usize::MAX,
                }],
                geom: Box::new(self.geom.clone()),
                blank_markers: self.pending_markers.clone(),
            });
        }
    }

    /// `multicols` (SPEC §6.3 item 5): the body is split into columns of the room left
    /// on the page, page after page; the last part is balanced (multicol's
    /// `\balance@columns`: the least height, in 1pt steps, at which `n − 1` splits
    /// leave a remainder that fits) unless `multicols*`, whose last columns fill the
    /// page. Footnotes in the body go to the foot of the page, across the region; a
    /// region that starts with less than `\premulticols` (50pt) left starts a page.
    fn multicol(&mut self, m: super::MultiColItem) {
        let mut ins = Vec::new();
        let mut rest: NodeList = Vec::new();
        for n in m.list {
            match n {
                LNode::Insert(i) if i.class == VADJUST => rest.extend(i.list),
                LNode::Insert(i) => ins.push(LNode::Insert(i)),
                other => rest.push(other),
            }
        }
        let mut top_skip = Glue::fixed(m.first_top_skip.unwrap_or(Scaled::pt(10)));
        let room = |lp: &Self| {
            let total = lp.pb.page_total();
            lp.pb.page_goal() - total
        };
        if self.pb.page_total() > Scaled::ZERO && room(self) < Scaled::pt(50) {
            self.contribute(LNode::Penalty(-10_000));
        }
        for i in ins {
            self.contribute(i);
        }
        let mut rest = folio_layout::page::prune_page_top(rest, top_skip);
        // a `\newpage` (`\vfil\penalty-\@M`) that ends the body: multicol's output
        // routine sets the columns at full height, unbalanced (amsbook's `\@starttoc`)
        let mut balanced = m.balance;
        while matches!(rest.last(), Some(LNode::Glue(g)) if g.spec.stretch_order == Order::Normal) {
            rest.pop();
        }
        if matches!(rest.last(), Some(LNode::Penalty(p)) if *p <= -10_000)
            && matches!(rest.iter().rev().nth(1), Some(LNode::Glue(g)) if g.spec.stretch_order == Order::Fil)
        {
            rest.truncate(rest.len() - 2);
            balanced = false;
        }
        if folio_layout::debug_var("FOLIO_DBG_MC") {
            for n in &rest {
                if let LNode::HList(b) = n {
                    eprintln!("DBGMC w={} gs={:?}", b.width, b.glue_set);
                }
            }
        }
        for _ in 0..1000 {
            if rest.is_empty() {
                return;
            }
            let h = room(self).max(Scaled::pt(12));
            let fits = hd(&rest) <= h.mul_int(i32::from(m.n));
            let (cols, left, colh) = if fits && balanced {
                balance(&rest, m.n, h, top_skip)
            } else {
                let (c, l) = split_columns(rest, m.n, h, top_skip);
                (c, l, h)
            };
            rest = left;
            top_skip = Glue::fixed(Scaled::pt(10));
            let mut row: NodeList = Vec::new();
            for (k, col) in cols.into_iter().enumerate() {
                if k > 0 {
                    row.push(LNode::glue(Glue::fixed(m.sep)));
                }
                let mut l = col;
                l.push(LNode::glue(Glue::fil()));
                let mut b = vpack(
                    l,
                    folio_layout::PackSpec::Exactly(colh),
                    Scaled::MAX_DIMEN,
                    &super::quiet(),
                )
                .node;
                b.width = m.colw;
                row.push(b.into_vlist());
            }
            let rowbox = hbox_to(row, m.width);
            self.contribute(rowbox.into_hlist());
            if rest.is_empty() && balanced {
                return;
            }
            self.contribute(LNode::Penalty(-10_000));
        }
    }

    /// `\onecolumn` / `\twocolumn[top]` (`\@topnewpage`): clear, then the new mode.
    fn columns(&mut self, n: u8, top: Option<BoxNode>) {
        self.clear(0);
        self.twocol = n == 2;
        self.left = None;
        self.placer.colht = self.geom.text_height;
        if self.twocol {
            if let Some(b) = top {
                let h = b.height.min(self.geom.text_height);
                self.placer.colht -= h + self.placer.p.dbl_text_float_sep.width;
                self.placer.s.dbltopnum = -1;
                self.top_box = Some(b);
            }
        }
        self.placer.reset();
        self.pb.set_vsize(self.placer.colht);
    }

    /// revtex's `\onecolumngrid`/`\twocolumngrid` (ltxgrid's `\do@columngrid`, SPEC
    /// §6.3 item 5): no new page. The page so far is taken back from the builder
    /// (`\pagesofar`); leaving two columns, its columns are balanced as on the last page
    /// (`balance_split`) and set as one full-width row; leaving one column, it becomes
    /// the page's top box above the two columns. The new mode continues on the room
    /// left. A page that already holds floats or footnotes is ended in each column
    /// instead (`\newpage`), as folio does not split such a page.
    fn grid(&mut self, n: u8, top_skip: Glue, marry: Scaled) {
        let two = n == 2;
        if two == self.twocol {
            return;
        }
        let s = &self.placer.s;
        let floats_here = !s.toplist.is_empty()
            || !s.botlist.is_empty()
            || !s.dbltoplist.is_empty()
            || !s.dblbotlist.is_empty()
            || self.top_box.is_some()
            || self.reserved != Scaled::ZERO
            || self.pb.inserts_height() != Scaled::ZERO
            || !self.fired.is_empty()
            || !self.pb.pages().is_empty()
            || self.left.as_ref().is_some_and(|c| match c {
                Col::Text { page, top, bot, .. } => {
                    !top.is_empty()
                        || !bot.is_empty()
                        || page.inserts.values().any(|b| !b.list.is_empty())
                }
                _ => true,
            });
        let empty = self.left.is_none() && self.pb.page_total() == Scaled::ZERO;
        let mut sofar: Option<NodeList> = None;
        if !empty && floats_here {
            self.newpage(false);
            if self.twocol && self.left.is_some() {
                self.newpage(true);
            }
        } else if !empty {
            // `\pagesofar`: the current column, ended here
            self.pb.contribute([LNode::Penalty(-10_000)]);
            let mut pages: Vec<Page> = self.fired.drain(..).collect();
            pages.extend(self.pb.take_pages());
            if self.pb.has_pending() {
                self.pb.resume();
            }
            let mut cols: Vec<Page> = Vec::new();
            if let Some(Col::Text { page, .. }) = self.left.take() {
                cols.push(page);
            }
            cols.extend(pages);
            let width = cols.first().map_or(Scaled::ZERO, |p| p.body.width);
            let mut all: NodeList = Vec::new();
            for (i, p) in cols.iter().enumerate() {
                let Some(list) = recover_column(p, false) else {
                    continue;
                };
                if i > 0 && !all.is_empty() && !list.is_empty() {
                    let dp = all
                        .iter()
                        .rev()
                        .find_map(|n| match n {
                            LNode::HList(b) | LNode::VList(b) => Some(b.depth),
                            _ => None,
                        })
                        .unwrap_or_default();
                    all.push(LNode::kern(-dp));
                    all.push(LNode::glue(Glue::fixed(marry)));
                }
                all.extend(list);
            }
            if self.twocol {
                let (first, rest) = balance_split(&all, top_skip);
                let d = nat_height(&first)
                    .max(nat_height(&rest))
                    .min(self.placer.colht);
                let column = |mut list: NodeList| {
                    let dp = folio_layout::vnatural(&list).2;
                    list.push(LNode::kern(-dp));
                    let mut b = vpack(
                        list,
                        folio_layout::PackSpec::Exactly(d),
                        Scaled::MAX_DIMEN,
                        &super::quiet(),
                    )
                    .node;
                    b.width = width;
                    b.into_vlist()
                };
                let row = hbox_to(
                    vec![column(first), LNode::glue(Glue::fil()), column(rest)],
                    self.geom.text_width,
                );
                sofar = Some(vec![row.into_hlist()]);
            } else {
                sofar = Some(all);
            }
        }
        self.twocol = two;
        self.left = None;
        self.placer.colht = self.geom.text_height;
        if let Some(list) = sofar {
            if two {
                // the page so far is the top box (`\@topnewpage`'s accounting: the
                // box ends with `\vskip-\dbltextfloatsep`, which the page adds back)
                let sep = self.placer.p.dbl_text_float_sep;
                let mut list = list;
                let h = nat_height(&list);
                list.push(LNode::glue(neg_glue(sep)));
                let mut b = vbox_nat(list);
                b.width = self.geom.text_width;
                self.placer.colht -= h.min(self.geom.text_height);
                self.top_box = Some(b);
            } else {
                self.placer.reset();
                self.pb.set_vsize(self.placer.colht);
                for n in list {
                    self.contribute(n);
                }
                return;
            }
        }
        self.placer.reset();
        self.pb.set_vsize(self.placer.colht);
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
    let mut twocol = e.doc.class.twocolumn;
    // the double-clear placeholder `usize::MAX` marks "blank page if needed"
    while items.peek().is_some() {
        let params = page_params(e, &geom);
        let mut pb = PageBuilder::new(params);
        pb.pause_after_pages();
        let mut lp = Loop {
            pb,
            placer: Placer {
                p: fparams,
                colht: geom.text_height,
                floats: &floats,
                s: FloatState::default(),
                t_added: Vec::new(),
                text_height: geom.text_height,
            },
            out: Vec::new(),
            fired: std::collections::VecDeque::new(),
            geom: geom.clone(),
            reserved: Scaled::ZERO,
            nobreak: false,
            parskip: e.register("parskip").unwrap_or(Glue::ZERO),
            twocol,
            left: None,
            top_box: None,
            prev_depth: None,
            max_depth: page_params(e, &geom).max_depth,
            ltxgrid: e.doc.class.name == "revtex4-2",
            min_room: scale(e.baselineskip().width, 98_304),
            pending_markers: Vec::new(),
        };
        lp.placer.s.dbl_bottom = ["dblfloatfix", "stfloats"]
            .iter()
            .any(|p| e.doc.settings.packages.contains_key(*p));
        lp.placer.reset();
        let mut next_geom = None;
        // material since the last `\clearpage`: the end of the document ships it (an
        // explicit `\clearpage` before shipped the rest unbalanced)
        let mut boxes_since_clear = false;
        for it in items.by_ref() {
            match it {
                VItem::Clear(_) => boxes_since_clear = false,
                VItem::N(LNode::HList(_) | LNode::VList(_)) | VItem::Float(_) => {
                    boxes_since_clear = true;
                }
                _ => {}
            }
            match it {
                VItem::N(n) => {
                    if folio_layout::debug_var("FOLIO_DBG_VLIST") {
                        let d = match &n {
                            LNode::HList(b) => {
                                format!("HList h={} d={} n={}", b.height, b.depth, b.list.len())
                            }
                            LNode::VList(b) => format!("VList h={}", b.height),
                            LNode::Glue(g) => format!(
                                "Glue {:?} {} plus {} minus {}",
                                g.kind, g.spec.width, g.spec.stretch, g.spec.shrink
                            ),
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
                        // left starts the next page when that room is small; a page
                        // already past its goal has fired in TeX before `\pagetotal`
                        // is read (the material up to here starts the next one)
                        let total = lp.pb.page_total();
                        let room = lp.pb.page_goal() - total;
                        if total > Scaled::ZERO
                            && room >= Scaled::ZERO
                            && size > room
                            && min_room > room
                        {
                            lp.contribute(LNode::Penalty(-10_000));
                        }
                    }
                    lp.contribute(n);
                    if let Some(
                        m @ (PageMarker::PageColor(_)
                        | PageMarker::PageStyle {
                            this_page: false, ..
                        }),
                    ) = marker
                    {
                        lp.pending_markers.push(m);
                    }
                }
                VItem::Float(f) => lp.float(f),
                VItem::Clear(d) => lp.clear(d),
                VItem::FloatBarrier => lp.float_barrier(),
                VItem::Columns(n, top) => lp.columns(n, top),
                VItem::Grid(n) => {
                    let top_skip = page_params(e, &geom).top_skip;
                    let marry = (e.baselineskip().width - top_skip.width).max(Scaled::ZERO);
                    lp.grid(n, top_skip, marry);
                }
                VItem::MultiCol(m) => lp.multicol(*m),
                VItem::Tcb(mut t) => loop {
                    // TeX's \vsplit to the room left on the page (tcolorbox's
                    // \tcb@split): one framed part per page
                    let total = lp.pb.page_total();
                    let room = lp.pb.page_goal() - total;
                    match t.next_part(room, total <= Scaled::ZERO) {
                        None => lp.contribute(LNode::Penalty(-10_000)),
                        Some((part, more)) => {
                            lp.contribute(part.into_hlist());
                            if !more {
                                break;
                            }
                            lp.contribute(LNode::Penalty(-10_000));
                        }
                    }
                },
                VItem::Enlarge(d) => {
                    // LaTeX's \@enlargepage: \insert\@kludgeins{\vskip-d} (this page)
                    // the kern records the amount: the page the insertion lands on
                    // (not the one being filled when it is read) is enlarged
                    lp.contribute(LNode::Insert(Box::new(folio_layout::Insert {
                        class: KLUDGE,
                        list: vec![LNode::kern(-d)],
                        height: -d,
                        depth: Scaled::ZERO,
                        split_top_skip: Glue::ZERO,
                        float_cost: 0,
                    })));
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
        let pb = std::mem::replace(&mut lp.pb, PageBuilder::new(page_params(e, &geom)));
        let rest: Vec<_> = lp.fired.drain(..).chain(pb.finish()).collect();
        for p in rest {
            let enlarge = kludge(&p);
            lp.ship(Col::Text {
                page: p,
                top: Vec::new(),
                bot: Vec::new(),
                enlarge,
            });
        }
        if lp.left.is_some() {
            lp.ship(Col::Empty);
        }
        if next_geom.is_none() && lp.twocol && e.doc.class.name == "revtex4-2" && boxes_since_clear
        {
            // ltxgrid balances the last page's columns at the end of the document
            let top_skip = page_params(e, &geom).top_skip;
            let marry = (e.baselineskip().width - top_skip.width).max(Scaled::ZERO);
            if let Some(last) = lp.out.last_mut() {
                balance_last_page(last, top_skip, marry);
            }
        }
        twocol = lp.twocol;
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
    // `\pagecolor` in effect (SPEC §5.9): from the page a marker lands on
    let mut page_color: Option<folio_layout::Color> = None;
    // wallpaper.sty's persistent wallpapers (SPEC §5.8)
    let mut wallpapers: Vec<super::Wallpaper> = Vec::new();
    let mut phys = 0usize;
    let twoside = e.doc.class.twoside;
    let fp = FloatParams::from_engine(e);
    let mut ruler_count = 0i32;
    // a `\pagecolor`/`\nopagecolor` given before a clearing command's blank page is
    // in force on it (it is shipped after the declaration ran), though its marker lands
    // at the top of the next text page: `OutPage::Floats::blank_markers`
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
                let fskip = e.footins_skip();
                let p = attach_floats(
                    page,
                    &top,
                    &bot,
                    floats,
                    &fp,
                    fskip,
                    e.register("@footnoterule").map(|g| g.width),
                );
                (p, geom, false)
            }
            OutPage::Double {
                left,
                right,
                dbl,
                dbl_bot,
                top,
                colht,
                geom,
            } => {
                let p = double_page(
                    e,
                    left,
                    right,
                    (&dbl, &dbl_bot),
                    top,
                    colht,
                    floats,
                    &fp,
                    &geom,
                );
                (p, geom, false)
            }
            OutPage::Floats {
                floats: fl,
                geom,
                blank_markers,
            } => {
                for m in &blank_markers {
                    match m {
                        PageMarker::PageColor(c) if fl.len() == 1 && fl[0] >= usize::MAX - 2 => {
                            page_color = *c;
                        }
                        PageMarker::PageStyle { style: s, .. }
                            if fl.len() == 1 && fl[0] >= usize::MAX - 2 =>
                        {
                            page_style.clone_from(s);
                        }
                        _ => {}
                    }
                }
                if fl == [usize::MAX] {
                    // blank page for \cleardoublepage, only if the next page would be even
                    // (it has the current page style, as LaTeX's \hbox{}\newpage; memoir's
                    // `cleared` and KOMA-Script's `cleardoublepage=empty` styles are empty)
                    if (counter + 1) % 2 == 0 {
                        let empty = e.doc.class.family != crate::tree::ClassFamily::Standard;
                        (empty_page(&geom), geom, empty)
                    } else {
                        continue;
                    }
                } else if fl == [usize::MAX - 2] {
                    // nextpage's `\cleartoevenpage`: a blank page if the next page
                    // would be odd
                    if (counter + 1) % 2 != 0 {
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
        for class in [FOOTINS, FOOTINS_B] {
            if let Some(ins) = page.inserts.get(&class) {
                find_markers(&ins.list, &mut markers);
            }
        }
        let mut this_style: Option<String> = None;
        let mut this_walls: Vec<super::Wallpaper> = Vec::new();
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
                Some(PageMarker::PageColor(c)) => page_color = *c,
                Some(PageMarker::Wallpaper(w)) => {
                    if w.persistent {
                        wallpapers.push((**w).clone());
                    } else {
                        this_walls.push((**w).clone());
                    }
                }
                Some(PageMarker::ClearWallpaper) => wallpapers.clear(),
                Some(
                    PageMarker::NoTopFloats
                    | PageMarker::WrapFigure { .. }
                    | PageMarker::Leaders
                    | PageMarker::Cover(_)
                    | PageMarker::TikzOverlay(_)
                    | PageMarker::Deferred(_),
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
        // package (or the document) sets \pdfpagewidth/\pdfpageheight: geometry, hyperref, and the
        // packages that load the pdftex.def driver (graphics, color, tikz, ...) (SPEC §8)
        let sets_media = [
            "geometry", "hyperref", "graphicx", "graphics", "color", "xcolor", "colortbl", "tikz",
            "pgfplots", "siunitx",
        ];
        let (mw, mh) = if sets_media
            .iter()
            .any(|p| e.doc.settings.packages.contains_key(*p))
            || e.register("#pdfmedia").is_some()
            // IEEEtran.cls sets `\pdfpagewidth\paperwidth` (and the height) itself
            || e.doc.class.name == "IEEEtran"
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
            ragged_bottom: e.ragged_bottom(),
            footins_skip: e.footins_skip(),
            footnote_rule: e.register("@footnoterule").map(|g| g.width),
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
        e.place_tikz_overlays(&mut pb);
        let walls: Vec<&super::Wallpaper> = wallpapers.iter().chain(&this_walls).collect();
        page_wallpapers(&mut pb, &walls);
        Engine::page_background(&mut pb, page_color);
        ruler_count = e.page_ruler(&mut pb, &layout, ruler_count);
        boxes.push(pb);
        refs.insert("@lastpage".into(), num.clone());
    }
    (boxes, refs)
}

/// Puts wallpaper images behind the page's material (after its background colour,
/// which [`Engine::page_background`] puts in front of them): each image's lower-left
/// corner at its place on the paper (SPEC §5.8, wallpaper.sty).
fn page_wallpapers(page: &mut folio_layout::PageBox, walls: &[&super::Wallpaper]) {
    if walls.is_empty() {
        return;
    }
    let mut head = Vec::new();
    for w in walls {
        let (x0, y0) = match w.corner.as_str() {
            "UL" => (Scaled::ZERO, page.height - w.height),
            "LR" => (page.width - w.width, Scaled::ZERO),
            "UR" => (page.width - w.width, page.height - w.height),
            "Center" => (
                (page.width - w.width).div_int(2),
                (page.height - w.height).div_int(2),
            ),
            _ => (Scaled::ZERO, Scaled::ZERO),
        };
        let img = BoxNode {
            list: vec![
                LNode::kern(x0 - page.x),
                LNode::Image(Box::new(folio_layout::ImageNode {
                    image: w.image,
                    width: w.width,
                    height: w.height,
                    depth: Scaled::ZERO,
                })),
            ],
            ..BoxNode::default()
        };
        // the box's baseline is the image's bottom edge, `y0` above the paper's
        let down = page.height - page.y - y0;
        head.extend([LNode::kern(down), img.into_hlist(), LNode::kern(-down)]);
    }
    head.append(&mut page.content.list);
    page.content.list = head;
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
    fn_rule: Option<Scaled>,
) -> Page {
    if top.is_empty() && bot.is_empty() {
        return page;
    }
    // \@makecol puts the footnotes under box255 before \@combinefloats adds the
    // bottom floats, so these come below the footnotes (SPEC §6.3)
    let (footnotes, footnotes_b) = if bot.is_empty() {
        (None, None)
    } else {
        (
            page.inserts.remove(&FOOTINS),
            page.inserts.remove(&FOOTINS_B),
        )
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
    // \@combinefloats unboxes \@outputbox: the text keeps its own glue, which the
    // page box sets (\flushbottom) or leaves natural (\raggedbottom)
    list.extend(body.list);
    if let Some(fn_box) = footnotes {
        list.push(LNode::glue(footins_skip));
        list.extend(folio_layout::output::footnote_rule_of(fn_rule));
        list.extend(fn_box.list);
    }
    if let Some(b) = footnotes_b {
        list.extend(b.list);
    }
    if !bot.is_empty() {
        // \@cflb: \textfloatsep, each float followed by \floatsep, then -\floatsep (so
        // the last float's depth counts in the height, as the page box needs)
        list.push(LNode::glue(p.text_float_sep));
        for &f in bot {
            list.push(floats[f].vbox.clone().into_vlist());
            list.push(LNode::glue(p.float_sep));
        }
        list.push(LNode::glue(neg_glue(p.float_sep)));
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

/// Splits `list` into `n` columns of height `h` (`\vsplit`, with `\splittopskip` at
/// the top of each next part): the columns and what is left.
fn split_columns(list: NodeList, n: u8, h: Scaled, top_skip: Glue) -> (Vec<NodeList>, NodeList) {
    let mut out = Vec::new();
    let mut cur = list;
    for _ in 0..n {
        if cur.is_empty() {
            out.push(Vec::new());
            continue;
        }
        let (brk, _) = folio_layout::page::vert_break(&cur, h, Scaled::pt(5));
        let at = brk.unwrap_or(cur.len()).clamp(1, cur.len());
        let tail = cur.split_off(at);
        out.push(cur);
        cur = folio_layout::page::prune_page_top(tail, top_skip);
    }
    (out, cur)
}

fn hd(list: &[LNode]) -> Scaled {
    let (_, h, d) = folio_layout::vnatural(list);
    h + d
}

/// The natural height of a vertical list ([`vbox_nat`]'s, without building the box).
fn nat_height<'a>(list: impl IntoIterator<Item = &'a LNode>) -> Scaled {
    folio_layout::vnatural(list).1
}

/// multicol's `\balance@columns`: the least column height (from the even share, in
/// 1pt steps, at most `max`) at which `n − 1` splits leave a last column that fits.
fn balance(
    list: &NodeList,
    n: u8,
    max: Scaled,
    top_skip: Glue,
) -> (Vec<NodeList>, NodeList, Scaled) {
    let mut h = Scaled(hd(list).0 / i32::from(n)).max(Scaled::pt(1));
    loop {
        let (cols, rest) = split_columns(list.clone(), n, h, top_skip);
        if rest.is_empty() || h >= max {
            return (cols, rest, h.min(max));
        }
        h += Scaled::pt(1);
    }
}

/// The material of a text column without what `\clearpage` left at its end (ltxgrid's
/// `\recover@column`: trailing glue, kerns and penalties; whatsits and marks stay).
fn recover_column(page: &Page, keep_tail: bool) -> Option<NodeList> {
    if page.inserts.values().any(|b| !b.list.is_empty()) {
        return None;
    }
    let mut list = page.body.list.clone();
    if keep_tail {
        // the column that ends the document keeps its last skip (an environment's
        // `\@endparenv`): ltxgrid balances it with that skip and the last line's depth
        // (its `\clearpage` adds no `\vskip-\prevdepth`); only the `\vfil` goes
        while matches!(
            list.last(),
            Some(LNode::Glue(g)) if g.spec.stretch_order != folio_layout::Order::Normal
        ) {
            list.pop();
        }
        return Some(list);
    }
    let mut tail = Vec::new();
    while let Some(n) = list.pop() {
        match n {
            LNode::Glue(_) | LNode::Kern(_) | LNode::Penalty(_) => {}
            LNode::Whatsit(_) | LNode::Mark(_) => tail.push(n),
            other => {
                list.push(other);
                break;
            }
        }
    }
    list.extend(tail.into_iter().rev());
    Some(list)
}

/// revtex's last page (ltxgrid's `\balance@two`, SPEC §6.3 item 5): the material of
/// both columns, joined at a baseline distance (`\marry@baselines`: `\kern-\dp` of the
/// last line, `\baselineskip − \topskip`, the second column's `\topskip` glue), is split
/// by `\vsplit` at a height found by bisection from half its natural height (steps
/// halved each round, until the two parts' natural heights differ by less than .5pt or
/// the step is under .5pt); both columns are then set to the taller part's height (at
/// most `\@colht`), so the shorter one's glue stretches. A page with floats or
/// footnotes, or whose material fits the first column, is left as it is.
fn balance_last_page(last: &mut OutPage, top_skip: Glue, marry: Scaled) {
    let OutPage::Double {
        left,
        right,
        dbl,
        dbl_bot,
        colht,
        ..
    } = last
    else {
        return;
    };
    if !dbl.is_empty() || !dbl_bot.is_empty() {
        return;
    }
    let Col::Text {
        page: lpage,
        top,
        bot,
        ..
    } = left
    else {
        return;
    };
    if !top.is_empty() || !bot.is_empty() {
        return;
    }
    let Some(mut all) = recover_column(lpage, matches!(right, Col::Empty)) else {
        return;
    };
    match right {
        Col::Empty => {}
        Col::Text { page, top, bot, .. } if top.is_empty() && bot.is_empty() => {
            let Some(r) = recover_column(page, true) else {
                return;
            };
            if !r.is_empty() {
                let dp = all
                    .iter()
                    .rev()
                    .find_map(|n| match n {
                        LNode::HList(b) | LNode::VList(b) => Some(b.depth),
                        _ => None,
                    })
                    .unwrap_or_default();
                all.push(LNode::kern(-dp));
                all.push(LNode::glue(Glue::fixed(marry)));
                all.extend(r);
            }
        }
        _ => return,
    }
    let (first, rest) = balance_split(&all, top_skip);
    let (h1, h2) = (nat_height(&first), nat_height(&rest));
    if h2 == Scaled::ZERO {
        return;
    }
    let d = h1.max(h2).min(*colht);
    let width = lpage.body.width;
    let column = |list: NodeList| -> Page {
        let mut list = list;
        let dp = folio_layout::vnatural(&list).2;
        list.push(LNode::kern(-dp));
        let mut b = vpack(
            list,
            folio_layout::PackSpec::Exactly(d),
            Scaled::MAX_DIMEN,
            &super::quiet(),
        )
        .node;
        b.width = width;
        let mut body = vbox_nat(vec![b.into_vlist(), LNode::glue(Glue::fil())]);
        body.width = width;
        Page {
            body,
            inserts: Default::default(),
            marks: Default::default(),
            output_penalty: 10_000,
            cost: 0,
            goal: d,
        }
    };
    let marks = std::mem::take(&mut lpage.marks);
    *lpage = column(first);
    lpage.marks = marks;
    *right = Col::Text {
        page: column(rest),
        top: Vec::new(),
        bot: Vec::new(),
        enlarge: Scaled::ZERO,
    };
}

/// ltxgrid's `\balance@two` split (SPEC §6.3 item 5): `all` cut by `\vsplit` at a
/// height found by bisection from half its natural height (steps halved each round,
/// until the two parts' natural heights differ by less than .5pt or the step is under
/// .5pt); the second part starts with `\topskip`.
fn balance_split(all: &[LNode], top_skip: Glue) -> (NodeList, NodeList) {
    let total = nat_height(all);
    if std::env::var_os("FOLIO_DBG_BALANCE").is_some() {
        for n in all.iter().rev().take(3) {
            eprintln!(
                "DBGB tail {}",
                format!("{n:?}").chars().take(100).collect::<String>()
            );
        }
    }
    let mut h = Scaled(total.0 / 2);
    let mut step = h;
    // the break at height `h` and the natural heights of the two parts (the second
    // as `prune_page_top` leaves it), measured without building them
    let split = |h: Scaled| -> (usize, Scaled, Scaled) {
        let (brk, _) = folio_layout::page::vert_break(all, h, Scaled::MAX_DIMEN);
        let at = brk.unwrap_or(all.len());
        let rest = &all[at..];
        let first_box = rest.iter().position(|n| {
            matches!(
                n,
                LNode::HList(_) | LNode::VList(_) | LNode::Rule(_) | LNode::Image(_)
            )
        });
        let rest_h = first_box.map_or(Scaled::ZERO, |j| {
            let (bh, _) = folio_layout::page::box_hd(&rest[j]);
            let mut g = top_skip;
            g.width = if g.width > bh {
                g.width - bh
            } else {
                Scaled::ZERO
            };
            let skip = LNode::glue(g);
            nat_height(std::iter::once(&skip).chain(&rest[j..]))
        });
        (at, nat_height(&all[..at]), rest_h)
    };
    let half = Scaled::pt(1).div_int(2);
    let at = loop {
        let (at, h1, h2) = split(h);
        let diff = h1 - h2;
        step = Scaled(step.0 / 2);
        if std::env::var_os("FOLIO_DBG_BALANCE").is_some() {
            eprintln!(
                "DBGB total={total} h={h} step={step} diff={diff} first={h1} rest={h2} at={at}"
            );
        }
        if (diff < half && diff > -half) || step < half {
            break at;
        }
        if diff < Scaled::ZERO {
            h += step;
        } else {
            h -= step;
        }
    };
    let first = all[..at].to_vec();
    let rest = folio_layout::page::prune_page_top(all[at..].to_vec(), top_skip);
    (first, rest)
}

/// `\@makecol` for one column of a two-column page: the column's floats
/// (§F.8), its footnotes under `\footnoterule`, in a `\vbox to\@colht` of
/// `\columnwidth`.
#[allow(clippy::too_many_arguments)]
fn column_box(
    e: &Engine<'_>,
    col: Col,
    colht: Scaled,
    colw: Scaled,
    floats: &[FloatBox],
    p: &FloatParams,
    g: &Geometry,
) -> BoxNode {
    let fskip = e.footins_skip();
    let page = match col {
        Col::Empty => Page {
            body: BoxNode::default(),
            inserts: Default::default(),
            marks: Default::default(),
            output_penalty: 10_000,
            cost: 0,
            goal: colht,
        },
        Col::Floats(fl) => {
            let mut g2 = g.clone();
            g2.text_height = colht;
            let mut b = float_page(&fl, floats, p, &g2).body;
            b.width = colw;
            return b;
        }
        Col::Text { page, top, bot, .. } => attach_floats(
            page,
            &top,
            &bot,
            floats,
            p,
            fskip,
            e.register("@footnoterule").map(|g| g.width),
        ),
    };
    let Page {
        body, mut inserts, ..
    } = page;
    let mut list = body.list;
    let mut depth = body.depth;
    if let Some(fn_box) = inserts.remove(&FOOTINS) {
        list.push(LNode::glue(fskip));
        list.extend(folio_layout::output::footnote_rule_of(
            e.register("@footnoterule").map(|g| g.width),
        ));
        depth = fn_box.depth;
        list.extend(fn_box.list);
    }
    if let Some(b) = inserts.remove(&FOOTINS_B) {
        depth = b.depth;
        list.extend(b.list);
    }
    list.push(LNode::Kern(folio_layout::Kern {
        width: -depth,
        kind: folio_layout::KernKind::Explicit,
    }));
    if e.ragged_bottom() {
        // \raggedbottom's \@textbottom
        list.push(LNode::glue(Glue {
            stretch: Scaled(7),
            ..Glue::fil()
        }));
    }
    let mut b = vpack(
        list,
        folio_layout::PackSpec::Exactly(colht),
        Scaled::MAX_DIMEN,
        &super::quiet(),
    )
    .node;
    b.width = colw;
    b
}

/// `\@outputdblcol` + `\@combinedblfloats`: the two columns side by side in a box of
/// `\textwidth` (`\hfil`, `\vrule` of `\columnseprule`, `\hfil` between them), under
/// the `\@topnewpage` box and the double-column top floats.
#[allow(clippy::too_many_arguments)]
fn double_page(
    e: &Engine<'_>,
    left: Col,
    right: Col,
    (dbl, dbl_bot): (&[usize], &[usize]),
    top: Option<BoxNode>,
    colht: Scaled,
    floats: &[FloatBox],
    p: &FloatParams,
    g: &Geometry,
) -> Page {
    let sep = e.register("columnsep").map_or(Scaled::pt(10), |x| x.width);
    let colw = Scaled((g.text_width - sep).0 / 2);
    let rule = e
        .register("columnseprule")
        .map_or(Scaled::ZERO, |x| x.width);
    let l = column_box(e, left, colht, colw, floats, p, g);
    let r = column_box(e, right, colht, colw, floats, p, g);
    let col_hbox = |b: BoxNode| {
        hbox_to(
            vec![
                b.into_vlist(),
                LNode::glue(Glue {
                    shrink: Scaled::pt(1),
                    shrink_order: Order::Fil,
                    ..Glue::fil()
                }),
            ],
            colw,
        )
    };
    let row = hbox_to(
        vec![
            col_hbox(l).into_hlist(),
            LNode::glue(Glue::fil()),
            LNode::Rule(Rule {
                width: Some(rule),
                height: None,
                depth: None,
            }),
            LNode::glue(Glue::fil()),
            col_hbox(r).into_hlist(),
        ],
        g.text_width,
    );
    let mut list: NodeList = Vec::new();
    let has_top = top.is_some() || !dbl.is_empty();
    let has_dbl = has_top || !dbl_bot.is_empty();
    if let Some(t) = top {
        list.push(t.into_vlist());
        list.push(LNode::glue(p.dbl_float_sep));
    }
    for &f in dbl {
        list.push(floats[f].vbox.clone().into_vlist());
        list.push(LNode::glue(p.dbl_float_sep));
    }
    let body = if has_dbl {
        if has_top {
            list.push(LNode::glue(neg_glue(p.dbl_float_sep)));
            list.push(LNode::glue(p.dbl_text_float_sep));
        }
        list.push(row.into_hlist());
        for (i, &f) in dbl_bot.iter().enumerate() {
            list.push(LNode::glue(if i == 0 {
                p.dbl_text_float_sep
            } else {
                p.dbl_float_sep
            }));
            list.push(floats[f].vbox.clone().into_vlist());
        }
        vpack(
            list,
            folio_layout::PackSpec::Exactly(g.text_height),
            Scaled::MAX_DIMEN,
            &super::quiet(),
        )
        .node
    } else {
        vbox_nat(vec![row.into_hlist()])
    };
    Page {
        body,
        inserts: Default::default(),
        marks: Default::default(),
        output_penalty: 10_000,
        cost: 0,
        goal: g.text_height,
    }
}

fn neg_glue(g: Glue) -> Glue {
    Glue {
        width: -g.width,
        stretch: -g.stretch,
        shrink: -g.shrink,
        ..g
    }
}

fn float_page(fl: &[usize], floats: &[FloatBox], p: &FloatParams, g: &Geometry) -> Page {
    // \@vtryfc: \vbox to\@colht{\vskip\@fptop \vskip-\@fpsep, then \vskip\@fpsep
    // before every float, \vskip\@fpbot}
    let wide = fl.first().is_some_and(|&f| floats[f].wide);
    let (top, sep, bot) = if wide {
        (p.dbl_fp_top, p.dbl_fp_sep, p.dbl_fp_bot)
    } else {
        (p.fp_top, p.fp_sep, p.fp_bot)
    };
    let mut list = vec![LNode::glue(top)];
    for (i, &f) in fl.iter().enumerate() {
        if i > 0 {
            list.push(LNode::glue(sep));
        }
        list.push(floats[f].vbox.clone().into_vlist());
    }
    list.push(LNode::glue(bot));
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
    /// LaTeX's `\newpage` before its `\vfil` (floats.md §F.7): `\vskip -\prevdepth`,
    /// at most `\maxdepth`, when `\prevdepth` is positive (not in revtex: ltxgrid's
    /// `\newpage` has none).
    pub(crate) fn newpage_depth_skip(&mut self) {
        if self.doc.class.name == "revtex4-2" {
            return;
        }
        let Some(d) = self.ctx_prev_depth().filter(|d| *d > Scaled::ZERO) else {
            return;
        };
        let top = self
            .register("topskip")
            .map_or(Scaled::pt(i32::from(self.doc.class.size)), |x| x.width);
        let max = self
            .register("maxdepth")
            .map_or(top.div_int(2), |x| x.width);
        self.vpush(LNode::glue(Glue::fixed(-d.min(max))));
    }

    /// The submission ruler (SPEC §6.3 item 6): `\makevruler[12pt][count][1][3][h]`
    /// as the conference styles put it, in gray .7, 35pt left of the text block. The
    /// numbers continue from page to page; returns the next number.
    fn page_ruler(&mut self, page: &mut PageBox, layout: &PageLayout, count: i32) -> i32 {
        let Some(r) = self.doc.settings.ruler else {
            return count;
        };
        let (frac, below, sans) = r.params();
        let th = layout.text_height;
        let h = th.xn_over_d(frac, 1000);
        let step = Scaled::pt(12);
        // \cv@tot = h / 12pt + 2 boxes, the loop sets \cv@tot − 1 of them
        let n = h.0 / step.0 + 1;
        let inch = Scaled::parse("1in").unwrap_or_default();
        let text_top = layout.top + layout.head_height + layout.head_sep;
        let bottom = text_top + th + below;
        let top = bottom - h;
        self.push_state();
        self.font_decl(crate::tree::FontDecl::Normal);
        self.font_decl(crate::tree::FontDecl::Size(Size::Normal));
        let ex = self.ex();
        if sans {
            self.font_decl(crate::tree::FontDecl::Family(crate::tree::Family::Sans));
            self.font_decl(crate::tree::FontDecl::Series(crate::tree::Series::Bold));
            let st = self.st_mut();
            st.size_sp = Some(Scaled::pt(8).0);
        }
        // \vskip-12pt \vskip1ex, then boxes of height 12pt, depth 0
        let mut list = vec![
            LNode::kern(top - inch - step + ex),
            LNode::Whatsit(Box::new(Whatsit::Color(folio_layout::ColorOp::Push(
                folio_layout::Color::Gray(45875),
            )))),
        ];
        for k in 0..n {
            let num = format!("{:03}", count + k);
            let digits = self.hlist_of(&[Node::Text(num)]);
            let mut b = hbox_to(
                vec![LNode::glue(Glue::fil()), hbox_nat(digits).into_hlist()],
                Scaled::ZERO,
            );
            b.height = step;
            b.depth = Scaled::ZERO;
            list.push(b.into_hlist());
        }
        list.push(LNode::Whatsit(Box::new(Whatsit::Color(
            folio_layout::ColorOp::Pop,
        ))));
        self.pop_state();
        let rb = BoxNode {
            list,
            shift: layout.left - inch - Scaled::pt(35),
            ..BoxNode::default()
        };
        // after the page's material, as eso-pic's picture is drawn (pdftotext then reads
        // the numbers apart from the text): back up over the page box
        let back = page.content.height + page.content.depth;
        let mut rb = rb;
        if let Some(LNode::Kern(k)) = rb.list.first_mut() {
            k.width -= back;
        }
        page.content.list.push(rb.into_vlist());
        count + n
    }

    /// `\raggedbottom` in effect (SPEC §6.3 item 1): the last `\raggedbottom` or
    /// `\flushbottom`, else article's default (`\flushbottom` with `twoside` or
    /// `twocolumn`). Under `\flushbottom` the text block is the page's material
    /// with its own glue set to `\textheight`.
    pub(crate) fn ragged_bottom(&self) -> bool {
        match self.doc.settings.flush_bottom {
            Some(flush) => !flush,
            None => !self.doc.class.twoside && !self.doc.class.twocolumn,
        }
    }

    /// `\skip\footins`: a class module's value, else size1x.clo's.
    pub(crate) fn footins_skip(&self) -> Glue {
        self.register("footins")
            .unwrap_or_else(|| class::footins_skip(self.doc.class.size))
    }

    fn mark_nodes(s: &str) -> Vec<Node> {
        // marks carry `\quad` as U+2003 and `\enskip` as U+2002
        let mut out = Vec::new();
        for (i, part) in s.split(['\u{2003}', '\u{2002}']).enumerate() {
            if i > 0 {
                let at = s
                    .match_indices(['\u{2003}', '\u{2002}'])
                    .nth(i - 1)
                    .map_or("\u{2003}", |m| m.1);
                let len = if at == "\u{2002}" { ".5em" } else { "1em" };
                out.push(Node::HSpace {
                    len: crate::tree::LengthExpr(len.into()),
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
        let koma = self.doc.class.family.koma().is_some();
        let res = match style {
            "empty" => (Vec::new(), Vec::new()),
            // scrlayer-scrpage's `scrheadings`/`scrplain` (its head and foot fields are not
            // modelled, SPEC §5.8): KOMA-Script's `headings`/`plain`
            "headings" | "plain" | "scrheadings" | "scrplain" if koma => {
                // KOMA-Script: the slanted mark at the outer edge of the head (`headings`),
                // the page number at the outer edge of the foot (centred one-sided)
                let twoside = self.doc.class.twoside;
                let outer = |v: Vec<Node>| {
                    if !twoside {
                        let mut r = vec![fil()];
                        r.extend(v);
                        r.push(fil());
                        r
                    } else if even {
                        let mut r = v;
                        r.push(fil());
                        r
                    } else {
                        let mut r = vec![fil()];
                        r.extend(v);
                        r
                    }
                };
                let head = if matches!(style, "headings" | "scrheadings") {
                    let m = if (twoside && even) || right.is_empty() {
                        left
                    } else {
                        right
                    };
                    let mut v = vec![Node::Font(crate::tree::FontDecl::Shape(
                        crate::tree::Shape::Slanted,
                    ))];
                    v.extend(Self::mark_nodes(m));
                    let v = if twoside {
                        outer(vec![Node::Group(v)])
                    } else {
                        let mut r = vec![fil()];
                        r.push(Node::Group(v));
                        r
                    };
                    self.hlist_of(&v)
                } else {
                    Vec::new()
                };
                let foot = self.hlist_of(&outer(vec![Node::Text(num.to_string())]));
                (head, foot)
            }
            "headings" | "myheadings" | "plain" | "firstpage"
                if self.doc.class.family == crate::tree::ClassFamily::Ams =>
            {
                // amsart/amsbook (both `twoside`): `\ps@plain`/`\ps@firstpage` the
                // number centred in the foot; `\ps@headings` the mark centred in the head,
                // the number `\rlap`ped at the left (even pages, `\leftmark`) or `\llap`ped
                // at the right (odd pages, `\rightmark`), all `\scriptsize` (SPEC §6.4)
                let even = num.parse::<i64>().map_or(even, |n| n % 2 == 0);
                let script = |v: Vec<Node>| {
                    let mut r = vec![Node::Font(crate::tree::FontDecl::Size(Size::Script))];
                    r.extend(v);
                    Node::Group(r)
                };
                if matches!(style, "plain" | "firstpage") {
                    let foot = vec![fil(), script(vec![Node::Text(num.to_string())]), fil()];
                    (Vec::new(), self.hlist_of(&foot))
                } else {
                    let m = if even || right.is_empty() {
                        left
                    } else {
                        right
                    };
                    let mark = self.hlist_of(&[script(Self::mark_nodes(m))]);
                    let n = self.hlist_of(&[script(vec![Node::Text(num.to_string())])]);
                    let nw: Scaled = n.iter().map(LNode::width).sum();
                    let mut h = Vec::new();
                    if even {
                        h.extend(n.iter().cloned());
                        h.push(LNode::kern(-nw));
                    }
                    h.push(LNode::glue(Glue::fil()));
                    h.extend(mark);
                    h.push(LNode::glue(Glue::fil()));
                    if !even {
                        h.push(LNode::kern(-nw));
                        h.extend(n);
                    }
                    (h, Vec::new())
                }
            }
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
                        raise: Some(Box::new(crate::tree::LengthExpr(format!(
                            "-{}sp",
                            bs.xn_over_d(3, 10).0
                        )))),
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
            "pprintTitle" => {
                // elsarticle's title page: \footnotesize\itshape Preprint submitted to
                // Elsevier \hfill \today
                let lang = self.st().lang_name.clone();
                let date = crate::build::today(&lang, self.doc.settings.today);
                let it = |t: String| {
                    let mut v = vec![
                        Node::Font(crate::tree::FontDecl::Size(Size::Footnote)),
                        Node::Font(crate::tree::FontDecl::Shape(crate::tree::Shape::Italic)),
                    ];
                    v.extend(super::titles::words(&t));
                    Node::Group(v)
                };
                let journal = self
                    .doc
                    .settings
                    .names
                    .get("@journal")
                    .cloned()
                    .unwrap_or_else(|| "Elsevier".into());
                let foot = vec![
                    it(format!("Preprint submitted to {journal}")),
                    fil(),
                    it(date),
                ];
                let f = self.hlist_of(&foot);
                (Vec::new(), f)
            }
            _ => {
                // plain
                let foot = vec![fil(), Node::Text(num.to_string()), fil()];
                let f = self.hlist_of(&foot);
                (Vec::new(), f)
            }
        };
        let res = if self.doc.class.family == crate::tree::ClassFamily::Memoir
            && style != "fancy"
            && !res.0.is_empty()
        {
            // memoir sets the head line with a \strut in a box of \headheight: its
            // baseline is the strut's depth (.3\baselineskip) above the box bottom
            let bs = self.baselineskip().width;
            let mut line = res.0;
            line.push(LNode::Rule(Rule {
                width: Some(Scaled::ZERO),
                height: Some(bs.xn_over_d(7, 10)),
                depth: Some(bs.xn_over_d(3, 10)),
            }));
            let line = hbox_to(line, g.text_width);
            let mut v = vbox_nat(vec![line.into_hlist()]);
            v.height += v.depth;
            v.depth = Scaled::ZERO;
            (vec![v.into_vlist()], res.1)
        } else {
            res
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
            wide: false,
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
            text_height: Scaled::pt(550),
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
    fn s6_3_floats_f9_double_column_float_goes_to_the_next_page_top() {
        let mut f = fb(100, true, false, true, false);
        f.wide = true;
        let fl = [f];
        let mut p = placer(&fl);
        // never into a column (\@testwrongwidth), never onto a column float page
        assert_eq!(p.add(0, Scaled::ZERO, false, &[]), Placed::Deferred);
        p.defer(0);
        assert_eq!(p.float_page(true), None);
        // at the start of the next page: on top, both columns lose its height + sep
        p.s.deferlist.clear();
        p.dbl_reset();
        assert!(p.add_dbl(0, &[]));
        assert_eq!(p.s.dbltoplist, vec![0]);
        assert_eq!(p.colht, Scaled::pt(550 - 100 - 20));
    }

    #[test]
    fn s6_3_floats_f9_dblfloatfix_bottom_double_float() {
        // `table*[b]`: only with dblfloatfix (or stfloats) at the bottom of the next page
        let mut f = fb(100, false, true, false, false);
        f.wide = true;
        let fl = [f];
        let mut p = placer(&fl);
        p.dbl_reset();
        assert!(!p.add_dbl(0, &[]));
        p.s.dbl_bottom = true;
        assert!(p.add_dbl(0, &[]));
        assert_eq!(p.s.dblbotlist, vec![0]);
        assert!(p.s.dbltoplist.is_empty());
        assert_eq!(p.colht, Scaled::pt(550 - 100 - 20));
    }

    #[test]
    fn s6_3_floats_f9_dbltopfraction_and_kind_order() {
        // too tall for \dbltopfraction × \@colht (0.7 × 550 = 385)
        let mut f = fb(400, true, false, true, false);
        f.wide = true;
        let mut g = fb(50, true, false, true, false);
        g.wide = false;
        let fl = [f, g];
        let mut p = placer(&fl);
        p.dbl_reset();
        assert!(!p.add_dbl(0, &[]));
        // a deferred figure* blocks a later figure of its kind (one \@deferlist)
        assert_eq!(p.add(1, Scaled::ZERO, false, &[0]), Placed::Deferred);
        // a page of double-column floats takes it (\@dblfloatpagefraction)
        p.s.deferlist = vec![0];
        assert_eq!(p.dbl_float_page(false, Scaled::pt(550)), Some(vec![0]));
    }

    #[test]
    fn s6_3_multicol_balance_finds_the_least_height() {
        let line = |h: i32| {
            LNode::HList(std::sync::Arc::new(BoxNode {
                height: Scaled::pt(h),
                ..BoxNode::default()
            }))
        };
        let mut list = Vec::new();
        for i in 0..9 {
            if i > 0 {
                list.push(LNode::glue(Glue::fixed(Scaled::pt(2))));
            }
            list.push(line(10));
        }
        let (cols, rest, h) = balance(&list, 3, Scaled::pt(500), Glue::fixed(Scaled::pt(10)));
        assert!(rest.is_empty());
        assert_eq!(cols.len(), 3);
        // three lines of 10pt with 2pt between them per column
        assert!(h >= Scaled::pt(34) && h <= Scaled::pt(36), "{h}");
        let n: Vec<usize> = cols
            .iter()
            .map(|c| c.iter().filter(|x| matches!(x, LNode::HList(_))).count())
            .collect();
        assert_eq!(n, vec![3, 3, 3]);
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
    fn s6_3_floats_f6_makefcolumn_keeps_the_colht_test_and_list_order() {
        // a column shortened to 200pt: the 300pt float cannot go on its float column
        let mut fl = [
            fb(300, true, false, true, false),
            fb(100, true, false, true, false),
        ];
        fl[1].kind = 1; // a table: not blocked by the figure that waits
        let mut p = placer(&fl);
        p.colht = Scaled::pt(200);
        p.defer(0);
        p.defer(1);
        assert_eq!(p.float_page(true), Some(vec![1]));
        assert_eq!(p.s.deferlist, vec![0]);
        // the rest keeps the list's order, not the numbers
        let fl = [
            fb(400, true, false, true, false),
            fb(400, true, false, true, false),
            fb(100, true, false, true, false),
        ];
        let mut p = placer(&fl);
        for f in [2, 1, 0] {
            p.defer(f);
        }
        assert_eq!(p.float_page(true), Some(vec![2, 1]));
        assert_eq!(p.s.deferlist, vec![0]);
        let mut p = placer(&fl);
        for f in [1, 2, 0] {
            p.defer(f);
        }
        assert_eq!(p.float_page(true), Some(vec![1, 2]));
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
