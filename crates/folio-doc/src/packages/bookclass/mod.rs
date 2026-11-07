//! Native modules of the book-class families (SPEC §5.7): memoir, KOMA-Script
//! (`scrbook`, `scrreprt`, `scrartcl`) and `amsbook`; the tufte-latex classes' entry
//! (`lookup`), whose data and commands are `packages/tufte.rs`.
//!
//! These classes are far outside the class-author subset (§5.8), so folio never
//! executes them. Each one is laid out as the standard class of its family (`book`,
//! `report` or `article`: chapters, front/main/back matter, `openright`, running heads)
//! plus the data here: the default options, the page geometry of the class's own layout
//! algorithm (memoir's default type block, KOMA-Script's typearea, the fixed AMS block),
//! the heading styles and the page styles (typeset in `typeset/pages.rs`). The numbers
//! were read off the `.cls`/`.sty` sources of TeX Live 2023 and checked against
//! pdflatex's values (`\typeout{\the\textwidth}`, `pdftotext -bbox` positions).

mod build;
mod glossary;

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::Node;

use crate::class::{Geometry, SectionStyle};
use crate::tree::{ClassFamily, ClassInfo, KomaLayout, Size};
use folio_layout::Scaled;

/// A class of a book family: its standard base class and the defaults it sets before
/// the document's options are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookClass {
    /// The standard class it is laid out as: `book`, `report` or `article`.
    pub base: &'static str,
    /// The family (with the KOMA-Script layout options).
    pub family: ClassFamily,
    /// The base font size.
    pub size: u8,
    /// The paper.
    pub paper: &'static str,
    /// `twoside` by default.
    pub twoside: bool,
    /// `openright` by default.
    pub openright: bool,
    /// The page style at `\begin{document}`.
    pub page_style: &'static str,
}

/// The book class `name` with the document's `options` (`None` for other classes).
pub fn lookup(name: &str, options: &[String]) -> Option<BookClass> {
    let mut c = match name {
        "memoir" => BookClass {
            base: "book",
            family: ClassFamily::Memoir,
            size: 10,
            paper: "letterpaper",
            twoside: true,
            openright: true,
            page_style: "headings",
        },
        "scrbook" | "scrreprt" | "scrartcl" => BookClass {
            base: match name {
                "scrbook" => "book",
                "scrreprt" => "report",
                _ => "article",
            },
            family: ClassFamily::Koma(KomaLayout {
                enddot: false,
                ..KomaLayout::default()
            }),
            size: 11,
            paper: "a4paper",
            twoside: name == "scrbook",
            openright: name == "scrbook",
            page_style: if name == "scrbook" {
                "headings"
            } else {
                "plain"
            },
        },
        // amsart (and amsproc, which loads it): article-like, the AMS block and
        // headings; its front matter is packages/amsart.rs
        "amsart" | "amsproc" => BookClass {
            base: "amsart",
            family: ClassFamily::Ams,
            size: 10,
            paper: "letterpaper",
            twoside: false,
            openright: false,
            page_style: "myheadings",
        },
        "amsbook" => BookClass {
            base: "book",
            family: ClassFamily::Ams,
            size: 10,
            paper: "letterpaper",
            twoside: true,
            openright: true,
            page_style: "headings",
        },
        // tufte-latex: book or article with its own layout (packages/tufte.rs)
        "tufte-book" | "tufte-handout" => BookClass {
            base: if name == "tufte-book" {
                "book"
            } else {
                "article"
            },
            family: ClassFamily::Tufte,
            size: 10,
            paper: "letterpaper",
            twoside: name == "tufte-book" || options.iter().any(|o| o == "twoside"),
            openright: name == "tufte-book",
            page_style: "headings",
        },
        _ => return None,
    };
    if let ClassFamily::Koma(k) = &mut c.family {
        for o in options {
            let (key, val) = o
                .split_once('=')
                .map_or((o.as_str(), ""), |(a, b)| (a.trim(), b.trim()));
            match key {
                "DIV" | "div" => k.div = val.parse().ok(),
                "BCOR" | "bcor" => {
                    k.bcor = Scaled::parse(val).map_or(0, |s| s.0);
                }
                "headinclude" => k.head_include = val != "false",
                "footinclude" => k.foot_include = val != "false",
                "headexclude" => k.head_include = false,
                "footexclude" => k.foot_include = false,
                "chapterprefix" => k.chapter_prefix = !matches!(val, "false" | "off" | "no"),
                "numbers" => match val {
                    "enddot" | "endperiod" => k.enddot = true,
                    "noenddot" | "noendperiod" | "auto" | "autoendperiod" => k.enddot = false,
                    _ => {}
                },
                "fontsize" => {
                    if let Ok(n) = val.trim_end_matches("pt").parse::<f32>() {
                        c.size = (n.round() as u8).clamp(10, 12);
                    }
                }
                "paper" => {
                    c.paper = match val {
                        "letter" | "letterpaper" => "letterpaper",
                        "a5" | "a5paper" => "a5paper",
                        "b5" | "b5paper" => "b5paper",
                        "legal" | "legalpaper" => "legalpaper",
                        "executive" | "executivepaper" => "executivepaper",
                        _ => "a4paper",
                    };
                }
                "open" => c.openright = val == "right",
                "twoside" => c.twoside = !matches!(val, "false" | "off" | "no"),
                "headings" | "parskip" | "abstract" | "cleardoublepage" | "toc" | "listof"
                | "bibliography" | "index" | "captions" | "titlepage" | "headsepline"
                | "footsepline" | "headlines" => {}
                _ => {}
            }
        }
    }
    Some(c)
}

fn inch() -> Scaled {
    Scaled::parse("1in").unwrap_or_default()
}

fn settopoint(s: Scaled) -> Scaled {
    Scaled(s.0 / 65536 * 65536)
}

/// The default typearea `DIV` for a font size (`typearea.sty`'s table for A4).
fn koma_default_div(size: u8) -> u16 {
    match size {
        10 => 8,
        12 => 12,
        _ => 10,
    }
}

/// The geometry of a book-family class whose layout does not depend on the fonts
/// (KOMA-Script's typearea, `amsbook`); `None` for the standard and memoir layouts
/// (`class::class_geometry`, [`memoir_block`]).
pub fn geometry(c: &ClassInfo) -> Option<Geometry> {
    match &c.family {
        ClassFamily::Koma(k) => Some(typearea(c, k)),
        ClassFamily::Ams if c.name == "amsart" => Some(amsart(c)),
        ClassFamily::Ams => Some(ams(c)),
        ClassFamily::Tufte => Some(super::tufte::geometry(c)),
        ClassFamily::Standard | ClassFamily::Memoir => None,
    }
}

/// `typearea.sty`'s `\typearea@`: the paper in `DIV` stripes; the text is
/// `DIV-3` stripes wide (less `BCOR`) and at least `DIV-3` high in whole lines; the
/// inner (or, one-sided, half the) margin is one stripe, the top margin one stripe.
/// `\headheight` is 1.25, `\headsep` 1.5 and `\footskip` 3.5 `\baselineskip`.
fn typearea(c: &ClassInfo, k: &KomaLayout) -> Geometry {
    let (pw, ph) = crate::class::paper(&c.paper);
    let (fsize, bskip) = crate::class::size_table(c.size)[Size::Normal.index()];
    let div = i32::from(k.div.unwrap_or_else(|| koma_default_div(c.size)).max(4));
    let bcor = Scaled(k.bcor);
    let head_height = bskip.xn_over_d(125, 100);
    let head_sep = bskip.xn_over_d(150, 100);
    let foot_skip = bskip.xn_over_d(350, 100);
    // \ta@hblk: (\paperwidth - BCOR) / DIV; \ta@vblk: \paperheight / DIV
    let hblk = Scaled((pw - bcor).0 / div);
    let vblk = Scaled(ph.0 / div);
    let text_width = pw - bcor - hblk.mul_int(3);
    let (odd, even) = if c.twoside {
        (hblk + bcor, hblk.mul_int(2))
    } else {
        let m = Scaled(hblk.0 * 3 / 2) + bcor;
        (m, m)
    };
    let mut top = vblk;
    if !k.head_include {
        top = top - head_height - head_sep;
    }
    let mut avail = ph - vblk.mul_int(3);
    if k.head_include {
        avail = avail - head_height - head_sep;
    }
    if k.foot_include {
        avail -= foot_skip;
    }
    // \topskip is the font size; whole lines until the height is reached
    let top_skip = Scaled::pt(i32::from(c.size)).max(Scaled(fsize.0 / 65536 * 65536));
    let mut text_height = top_skip;
    while text_height < avail {
        text_height += bskip;
    }
    Geometry {
        paper_width: pw,
        paper_height: ph,
        text_width,
        text_height,
        odd_left: odd,
        even_left: even,
        top,
        head_height,
        head_sep,
        foot_skip,
    }
}

/// `amsbook`: a 30pc by 50.5pc block (head included: `\textheight` is 50.5pc less
/// `\headheight` 8pt and `\headsep` 14pt, 584pt), centred, `\footskip` 18pt (pdflatex
/// probe: `\topmargin` 22.215pt on letter paper).
fn ams(c: &ClassInfo) -> Geometry {
    let (pw, ph) = crate::class::paper(&c.paper);
    let pc = |n: i32, d: i32| Scaled::pt(12).xn_over_d(n, d);
    let text_width = pc(30, 1);
    let block = pc(505, 10);
    let head_height = Scaled::pt(8);
    let head_sep = Scaled::pt(14);
    let text_height = block - head_height - head_sep;
    let foot_skip = Scaled::pt(18);
    let left = (pw - text_width).div_int(2);
    // 1in + \topmargin: the block (head included) centred on the paper
    let top = (ph - block).div_int(2);
    Geometry {
        paper_width: pw,
        paper_height: ph,
        text_width,
        text_height,
        odd_left: left,
        even_left: left,
        top,
        head_height,
        head_sep,
        foot_skip,
    }
}

/// `amsart`: amsbook's block with `\footskip` 12pt (pdflatex probe).
fn amsart(c: &ClassInfo) -> Geometry {
    Geometry {
        foot_skip: Scaled::pt(12),
        ..ams(c)
    }
}

/// memoir's default type block (memoir.cls): (`\textwidth`, `\headheight`). The text
/// is `1.14\lxvchars` wide (at most `\paperwidth - 2in`), where `\lxvchars` is the
/// `mem1x.clo` constant (300pt, 324pt, 336pt for 10, 11, 12pt); the margins follow
/// from it as in `book`. `\headheight` is the `\baselineskip`.
pub fn memoir_block(paper_width: Scaled, size: u8) -> (Scaled, Scaled) {
    let lxv = Scaled::pt(match size {
        11 => 324,
        12 => 336,
        _ => 300,
    });
    // TeX's `1.14\lxvchars`: the factor is rounded to 74711/65536
    let tw = lxv
        .xn_over_d(74711, 65536)
        .min(paper_width - inch().mul_int(2));
    (
        settopoint(tw),
        crate::class::size_table(size)[Size::Normal.index()].1,
    )
}

/// memoir's page-layout commands that [`memoir_layout`] applies.
pub fn is_memoir_layout(name: &str) -> bool {
    MEMOIR_LAYOUT.contains(&name)
}

/// memoir's layout commands (see [`memoir_layout`]).
pub(crate) const MEMOIR_LAYOUT: &[&str] = &[
    "settypeblocksize",
    "settrimmedsize",
    "setlrmargins",
    "setlrmarginsandblock",
    "setulmargins",
    "setulmarginsandblock",
    "setheadfoot",
    "setheaderspaces",
    "checkandfixthelayout",
    "checkthelayout",
];

/// memoir's layout commands (memoir.cls, "Laying out the page"), applied in order to
/// the class's geometry: `\settypeblocksize{h}{w}{ratio}`, `\setlrmargins{spine}{edge}
/// {ratio}` (the block's width fixed), `\setlrmarginsandblock` (the width follows),
/// `\setulmargins{upper}{lower}{ratio}`, `\setulmarginsandblock`, `\setheadfoot{headheight}
/// {footskip}`, `\setheaderspaces{drop}{headsep}{ratio}`; `*` leaves a value to be
/// computed (`ratio` is edge/spine and lower/upper, 1 when not given). Nothing changes
/// until `\checkandfixthelayout`, which also sets `\textheight` to `\topskip` plus the
/// nearest whole number of `\baselineskip`s. `\settrimmedsize{h}{w}{ratio}` sets the
/// paper. `eval` evaluates a length.
pub fn memoir_layout(
    g: &mut Geometry,
    calls: &[(String, Vec<String>)],
    eval: &mut dyn FnMut(&str) -> Option<Scaled>,
    top_skip: Scaled,
    bskip: Scaled,
    twoside: bool,
) {
    let mut pw = g.paper_width;
    let mut ph = g.paper_height;
    let mut tw = g.text_width;
    let mut th = g.text_height;
    let mut spine = g.odd_left;
    let mut edge = pw - tw - spine;
    let mut upper = g.top + g.head_height + g.head_sep;
    let mut hh = g.head_height;
    let mut hs = g.head_sep;
    let mut fs = g.foot_skip;
    let val = |s: &str, e: &mut dyn FnMut(&str) -> Option<Scaled>| -> Option<Scaled> {
        let t = s.trim();
        if t.is_empty() || t == "*" {
            None
        } else {
            e(t)
        }
    };
    let ratio = |s: &str| -> Option<(i64, i64)> {
        let t = s.trim();
        if t.is_empty() || t == "*" {
            return None;
        }
        // `a` or `a/b`... memoir takes a decimal; keep three places
        let f: f64 = t.parse().ok()?;
        Some(((f * 1000.0).round() as i64, 1000))
    };
    let scale = |x: Scaled, r: (i64, i64)| Scaled((i64::from(x.0) * r.0 / r.1) as i32);
    for (name, args) in calls {
        let a = |i: usize| args.get(i).map_or("", String::as_str);
        match name.as_str() {
            "settypeblocksize" => {
                let h = val(a(0), eval);
                let w = val(a(1), eval);
                if let Some(h) = h {
                    th = h;
                }
                match (w, ratio(a(2))) {
                    (Some(w), _) => tw = w,
                    (None, Some(r)) => tw = scale(th, r),
                    (None, None) => {}
                }
            }
            // the trimmed page is the paper (`\paperheight`, `\paperwidth`)
            "settrimmedsize" => {
                let h = val(a(0), eval);
                let w = val(a(1), eval);
                let r = ratio(a(2));
                if let Some(h) = h {
                    g.paper_height = h;
                }
                match (w, r) {
                    (Some(w), _) => g.paper_width = w,
                    (None, Some(r)) => g.paper_width = scale(g.paper_height, r),
                    (None, None) => {}
                }
                pw = g.paper_width;
                ph = g.paper_height;
                edge = pw - tw - spine;
            }
            "setlrmargins" | "setlrmarginsandblock" => {
                let sp = val(a(0), eval);
                let ed = val(a(1), eval);
                let r = ratio(a(2)).unwrap_or((1, 1));
                if name == "setlrmargins" {
                    let sum = pw - tw;
                    match (sp, ed) {
                        (Some(s), Some(e)) => (spine, edge) = (s, e),
                        (Some(s), None) => (spine, edge) = (s, sum - s),
                        (None, Some(e)) => (spine, edge) = (sum - e, e),
                        (None, None) => {
                            spine = Scaled((i64::from(sum.0) * r.1 / (r.0 + r.1)) as i32);
                            edge = sum - spine;
                        }
                    }
                } else {
                    match (sp, ed) {
                        (Some(s), Some(e)) => (spine, edge) = (s, e),
                        (Some(s), None) => (spine, edge) = (s, scale(s, r)),
                        (None, Some(e)) => {
                            (spine, edge) = (Scaled((i64::from(e.0) * r.1 / r.0.max(1)) as i32), e);
                        }
                        (None, None) => {}
                    }
                    tw = pw - spine - edge;
                }
            }
            "setulmargins" | "setulmarginsandblock" => {
                let up = val(a(0), eval);
                let lo = val(a(1), eval);
                let r = ratio(a(2)).unwrap_or((1, 1));
                if name == "setulmargins" {
                    let sum = ph - th;
                    upper = match (up, lo) {
                        (Some(u), _) => u,
                        (None, Some(l)) => sum - l,
                        (None, None) => Scaled((i64::from(sum.0) * r.1 / (r.0 + r.1)) as i32),
                    };
                } else {
                    let (u, l) = match (up, lo) {
                        (Some(u), Some(l)) => (u, l),
                        (Some(u), None) => (u, scale(u, r)),
                        (None, Some(l)) => (Scaled((i64::from(l.0) * r.1 / r.0.max(1)) as i32), l),
                        (None, None) => (upper, ph - th - upper),
                    };
                    upper = u;
                    th = ph - u - l;
                }
            }
            "setheadfoot" => {
                if let Some(x) = val(a(0), eval) {
                    hh = x;
                }
                if let Some(x) = val(a(1), eval) {
                    fs = x;
                }
            }
            "setheaderspaces" => {
                if let Some(x) = val(a(1), eval) {
                    hs = x;
                }
                if let Some(drop) = val(a(0), eval) {
                    if val(a(1), eval).is_none() {
                        hs = upper - drop - hh;
                    }
                }
            }
            // \checkandfixthelayout (and \checkthelayout, which only checks)
            _ => {
                if name == "checkandfixthelayout" && bskip > Scaled::ZERO && th > top_skip {
                    // whole lines, rounded to the nearest (7.75in at 10pt: 46 lines)
                    let n = ((th - top_skip).0 + bskip.0 / 2) / bskip.0;
                    th = top_skip + Scaled(bskip.0 * n);
                }
                g.text_width = tw;
                g.text_height = th;
                // \oddsidemargin and \evensidemargin in whole points
                let side = |m: Scaled| inch() + settopoint(m - inch());
                g.odd_left = side(spine);
                g.even_left = side(if twoside { edge } else { spine });
                g.head_height = hh;
                g.head_sep = hs;
                g.foot_skip = fs;
                g.top = upper - hh - hs;
            }
        }
    }
}

/// The family's own size table (`\tiny`..`\Huge`: font size, `\baselineskip` in pt),
/// where it differs from `size1x.clo`: memoir's `mem10/11/12.clo`, whose `\large` and
/// above are one step smaller.
pub fn size_table(family: &ClassFamily, size: u8) -> Option<[(&'static str, &'static str); 10]> {
    if *family == ClassFamily::Tufte {
        return Some(super::tufte::SIZES);
    }
    if *family == ClassFamily::Ams {
        // amsart.cls/amsbook.cls `\@typesizes` (from `\Tiny`; folio's table starts at
        // `\tiny`): `\large` is the next size up, with AMS baselines (11pt: 10.95/13)
        return Some(match size {
            11 => [
                ("7", "8"),
                ("8", "10"),
                ("9", "11"),
                ("10", "12"),
                ("10.95", "13"),
                ("12", "14"),
                ("14.4", "17"),
                ("17.28", "20"),
                ("20.74", "24"),
                ("24.88", "30"),
            ],
            12 => [
                ("8", "10"),
                ("9", "11"),
                ("10", "12"),
                ("10.95", "13"),
                ("12", "14"),
                ("14.4", "17"),
                ("17.28", "20"),
                ("20.74", "24"),
                ("24.88", "30"),
                ("24.88", "30"),
            ],
            _ => [
                ("6", "7"),
                ("7", "8"),
                ("8", "10"),
                ("9", "11"),
                ("10", "12"),
                ("10.95", "13"),
                ("12", "14"),
                ("14.4", "17"),
                ("17.28", "20"),
                ("20.74", "24"),
            ],
        });
    }
    if *family != ClassFamily::Memoir {
        return None;
    }
    Some(match size {
        11 => [
            ("7", "8"),
            ("8", "9.5"),
            ("9", "11"),
            ("10", "12"),
            ("10.95", "13.6"),
            ("12", "14.5"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
        ],
        12 => [
            ("8", "9.5"),
            ("9", "10"),
            ("10", "12"),
            ("10.95", "13.6"),
            ("12", "14.5"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
            ("29.86", "37"),
        ],
        _ => [
            ("6", "7"),
            ("7", "8"),
            ("8", "9.5"),
            ("9", "11"),
            ("10", "12"),
            ("10.95", "13.6"),
            ("12", "14.5"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
        ],
    })
}

/// The heading styles of the family (levels 1..5), applied as `\@startsection` styles.
/// `base` is the standard class the family member is laid out as (`amsart` has its own
/// headings).
pub fn section_styles(family: &ClassFamily, base: &str) -> Vec<(i32, SectionStyle)> {
    let st = |f: &dyn Fn(&mut SectionStyle)| {
        let mut s = SectionStyle::default();
        f(&mut s);
        s
    };
    match family {
        // scrbook/scrreprt/scrartcl: the standard skips, \sffamily\bfseries headings
        // (\Large, \large, \normalsize, run-in \normalsize paragraphs), the number
        // followed by \enskip
        ClassFamily::Koma(k) => {
            let suffix = if k.enddot { "." } else { "" };
            let mk = |level: i32, size: Size| {
                let mut s = crate::class::section_style(level);
                s.size = size;
                s.sans = true;
                s.bold = true;
                s.num_sep = 500;
                s.num_suffix = suffix.to_string();
                s
            };
            vec![
                (1, mk(1, Size::Large2)),
                (2, mk(2, Size::Large1)),
                (3, mk(3, Size::Normal)),
                (4, mk(4, Size::Normal)),
                (5, mk(5, Size::Normal)),
            ]
        }
        // amsart: centred small-caps sections, run-in bold subsections and italic
        // subsubsections, no indentation, `-.5em` after (\linespacing 12pt)
        ClassFamily::Ams if base == "amsart" => vec![
            (
                1,
                st(&|s| {
                    s.abs = true;
                    s.before = (8400, 12000, 0);
                    s.after = (6000, 0, 0);
                    s.size = Size::Normal;
                    s.small_caps = true;
                    s.indent_after = true;
                    s.centered = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                2,
                st(&|s| {
                    s.abs = true;
                    s.before = (6000, 8400, 0);
                    s.after = (5000, 0, 0);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.run_in = true;
                    s.run_in_space = Some(500);
                    s.run_in_punct = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                3,
                st(&|s| {
                    s.abs = true;
                    s.before = (6000, 8400, 0);
                    s.after = (5000, 0, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    s.run_in_space = Some(500);
                    s.run_in_punct = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
        ],
        // amsbook: centred bold sections, run-in bold subsections and italic
        // subsubsections (skips in \linespacing, i.e. the normal \baselineskip 12pt)
        ClassFamily::Ams => vec![
            (
                1,
                st(&|s| {
                    s.abs = true;
                    s.before = (8400, 12000, 0);
                    s.after = (6000, 0, 0);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.centered = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                2,
                st(&|s| {
                    s.abs = true;
                    s.indent = Scaled::pt(18);
                    s.before = (6000, 8400, 0);
                    s.after = (5000, 0, 0);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.run_in = true;
                    s.run_in_space = Some(500);
                    s.run_in_punct = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                3,
                st(&|s| {
                    s.abs = true;
                    s.indent = Scaled::pt(18);
                    s.before = (0, 0, 0);
                    s.after = (5000, 0, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    s.run_in_space = Some(500);
                    s.run_in_punct = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
        ],
        ClassFamily::Tufte => super::tufte::section_styles(),
        ClassFamily::Standard | ClassFamily::Memoir => Vec::new(),
    }
}

/// The module: the classes' document commands (`build.rs`); the layout data above is
/// read by the class setup (`build.rs::document_class`) and the page styles and
/// chapter heads of the typesetter (keyed by `ClassInfo::family`).
pub(crate) const MODULE: Module = Module {
    packages: &["memoir", "scrbook", "scrreprt", "scrartcl", "amsbook"],
    commands: &[
        (MEMOIR_LAYOUT, command),
        (build::MEMOIR_STYLE, command),
        (build::KOMA_STYLE, command),
        (glossary::COMMANDS, glossary::command),
        (
            &[
                "tableofcontents",
                "listoffigures",
                "listoftables",
                "addchap",
                "addsec",
                "addpart",
                "minisec",
                "dictum",
                "epigraph",
                "cmd",
                "cmdprint",
                "cs",
                "meta",
                "marg",
                "oarg",
                "parg",
                "book",
                "appendixpage",
                "clearforchapter",
                "cleartorecto",
                "cleartoverso",
                "plainbreak",
                "pfbreak",
                "fancybreak",
                "plainfancybreak",
                "legend",
            ],
            command,
        ),
    ],
    environments: &[(
        &[
            "titlingpage",
            "adjustwidth",
            "adjustwidth*",
            "vplace",
            "KeepFromToc",
            "addmargin",
            "addmargin*",
            "epigraphs",
        ],
        environment,
    )],
    ..Module::EMPTY
};

fn command(b: &mut Builder<'_>, c: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.bookclass_command(c.name, c.cmd, out)
}

fn environment(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    b.bookclass_environment(e.name, e.env, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, opts: &[&str]) -> ClassInfo {
        let o: Vec<String> = opts.iter().map(|s| (*s).to_string()).collect();
        let b = lookup(name, &o).expect("book class");
        let size = opts
            .iter()
            .find_map(|x| x.strip_suffix("pt").and_then(|n| n.parse().ok()))
            .unwrap_or(b.size);
        ClassInfo {
            name: b.base.into(),
            size,
            options: o,
            twoside: b.twoside,
            twocolumn: false,
            paper: b.paper.into(),
            titlepage: true,
            openright: b.openright,
            family: b.family,
        }
    }

    fn close(a: Scaled, b: &str) {
        let want = Scaled::parse(b).expect("dimen");
        assert!((a.0 - want.0).abs() <= 2, "{a} vs {b}");
    }

    /// SPEC §5.7: KOMA-Script's typearea matches pdflatex's values (`\typeout`).
    #[test]
    fn s5_7_koma_typearea_matches_pdflatex() {
        let g = geometry(&info("scrbook", &[])).expect("koma");
        close(g.text_width, "418.25555pt");
        close(g.text_height, "595.80026pt");
        close(g.odd_left - inch(), "-12.5192pt");
        close(g.even_left - inch(), "47.2316pt");
        close(g.top - inch(), "-25.16531pt");
        close(g.head_height, "17pt");
        close(g.foot_skip, "47.6pt");
        let g = geometry(&info("scrbook", &["fontsize=10pt"])).expect("koma");
        close(g.text_width, "373.44246pt");
        close(g.text_height, "538pt");
        let g = geometry(&info("scrreprt", &[])).expect("koma");
        close(g.odd_left - inch(), "17.3562pt");
    }

    /// SPEC §5.7: memoir's default block matches pdflatex's values.
    #[test]
    fn s5_7_memoir_block() {
        let g = crate::class::class_geometry(&info("memoir", &[]));
        assert_eq!(g.text_width, Scaled::pt(341));
        assert_eq!(g.odd_left - inch(), Scaled::pt(37));
        assert_eq!(g.even_left - inch(), Scaled::pt(91));
        assert_eq!(g.top - inch(), Scaled::pt(22));
        close(g.head_sep, "18.06749pt");
        close(g.foot_skip, "25.29494pt");
        let g = crate::class::class_geometry(&info("memoir", &["12pt"]));
        assert_eq!(g.text_width, Scaled::pt(383));
        close(g.text_height, "548.5pt");
        assert_eq!(g.top - inch(), Scaled::pt(18));
    }
}
