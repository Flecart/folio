//! Native class modules (SPEC §5.7): size tables, page geometry, and the
//! `\@startsection` parameters of `article`, `report`, `book` and `amsart`
//! (as article-like). Values are those of `size10.clo`/`size11.clo`/`size12.clo` and
//! the class files, so documents break like pdflatex's.

use crate::tree::{ClassInfo, Size};
use folio_layout::{Glue, Scaled};

/// Parses a decimal pt value (`10.95`) with TeX rounding.
pub fn pt(s: &str) -> Scaled {
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    Scaled::from_decimal(i.parse().unwrap_or(0), f)
}

/// The size table: (font size, `\baselineskip`) for `\tiny`..`\Huge`.
///
/// Parsed once per base size: the typesetter asks for it on every font selection.
pub fn size_table(base: u8) -> [(Scaled, Scaled); 10] {
    static TABLES: std::sync::OnceLock<[[(Scaled, Scaled); 10]; 3]> = std::sync::OnceLock::new();
    let t = TABLES.get_or_init(|| {
        [
            parse_size_table(10),
            parse_size_table(11),
            parse_size_table(12),
        ]
    });
    match base {
        11 => t[1],
        12 => t[2],
        _ => t[0],
    }
}

fn parse_size_table(base: u8) -> [(Scaled, Scaled); 10] {
    let t: [(&str, &str); 10] = match base {
        11 => [
            ("6", "7"),
            ("8", "9.5"),
            ("9", "11"),
            ("10", "12"),
            ("10.95", "13.6"),
            ("12", "14"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
        ],
        12 => [
            ("6", "7"),
            ("8", "9.5"),
            ("10", "12"),
            ("10.95", "13.6"),
            ("12", "14.5"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
            ("24.88", "30"),
        ],
        _ => [
            ("5", "6"),
            ("7", "8"),
            ("8", "9.5"),
            ("9", "11"),
            ("10", "12"),
            ("12", "14"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
        ],
    };
    t.map(|(a, b)| (pt(a), pt(b)))
}

/// The font size of a size command in the class.
pub fn font_size(base: u8, s: Size) -> Scaled {
    size_table(base)[s.index()].0
}

/// Page geometry (LaTeX's lengths).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Geometry {
    /// `\paperwidth`
    pub paper_width: Scaled,
    /// `\paperheight`
    pub paper_height: Scaled,
    /// `\textwidth`
    pub text_width: Scaled,
    /// `\textheight`
    pub text_height: Scaled,
    /// 1in + `\oddsidemargin`
    pub odd_left: Scaled,
    /// 1in + `\evensidemargin`
    pub even_left: Scaled,
    /// 1in + `\topmargin` (top of the head box)
    pub top: Scaled,
    /// `\headheight`
    pub head_height: Scaled,
    /// `\headsep`
    pub head_sep: Scaled,
    /// `\footskip`
    pub foot_skip: Scaled,
}

/// Paper sizes (width, height).
pub fn paper(name: &str) -> (Scaled, Scaled) {
    let (w, h) = match name {
        "a4paper" | "a4" => ("210mm", "297mm"),
        "a5paper" | "a5" => ("148mm", "210mm"),
        "a3paper" | "a3" => ("297mm", "420mm"),
        "b5paper" | "b5" => ("176mm", "250mm"),
        "legalpaper" | "legal" => ("8.5in", "14in"),
        "executivepaper" | "executive" => ("7.25in", "10.5in"),
        // keep: acmart's `acmsmall` trim size
        "acmsmallpaper" => ("6.75in", "10in"),
        _ => ("8.5in", "11in"),
    };
    (
        Scaled::parse(w).unwrap_or_default(),
        Scaled::parse(h).unwrap_or_default(),
    )
}

fn settopoint(s: Scaled) -> Scaled {
    // keep: \@settopoint: truncate to a whole number of points
    Scaled(s.0 / 65536 * 65536)
}

fn inch() -> Scaled {
    Scaled::parse("1in").unwrap_or_default()
}

/// The class's default geometry (size1x.clo computations; bk1x.clo for `book`, which
/// differs in `\headsep` and `\footskip`).
pub fn class_geometry(c: &ClassInfo) -> Geometry {
    if let Some(g) = crate::packages::bookclass::geometry(c) {
        return g;
    }
    let (pw, ph) = paper(&c.paper);
    let (_, bskip) = size_table(c.size)[Size::Normal.index()];
    let top_skip = font_size(c.size, Size::Normal);
    let top_skip = Scaled(top_skip.0 / 65536 * 65536).max(Scaled::pt(i32::from(c.size)));
    let max_tw = if c.twocolumn {
        // keep: size1x.clo: twice the one-column maximum
        Scaled::pt(match c.size {
            11 => 720,
            12 => 780,
            _ => 690,
        })
    } else {
        Scaled::pt(match c.size {
            11 => 360,
            12 => 390,
            _ => 345,
        })
    };
    let mut tw = pw - inch().mul_int(2);
    if tw > max_tw {
        tw = max_tw;
    }
    let tw = settopoint(tw);
    // keep: \textheight: whole baselines in paperheight - 3.5in, plus \topskip
    let avail = ph - inch().mul_int(2) - Scaled::parse("1.5in").unwrap_or_default();
    let lines = avail.0 / bskip.0.max(1);
    let th = Scaled(bskip.0 * lines) + top_skip;
    let mut head_height = Scaled::pt(12);
    let (head_sep, foot_skip) = if c.name == "book" {
        // keep: bk1x.clo: \headsep .25in/.275in/.275in, \footskip .35in/.38in/30pt
        let i = |x: &str| Scaled::parse(x).unwrap_or_default();
        match c.size {
            11 => (i(".275in"), i(".38in")),
            12 => (i(".275in"), Scaled::pt(30)),
            _ => (i(".25in"), i(".35in")),
        }
    } else {
        (Scaled::pt(25), Scaled::pt(30))
    };
    let tw = if c.family == crate::tree::ClassFamily::Memoir {
        let (w, hh) = crate::packages::bookclass::memoir_block(pw, c.size);
        head_height = hh;
        w
    } else {
        tw
    };
    let rest = pw - tw;
    let (odd, even) = if c.twoside {
        let odd = settopoint(rest.xn_over_d(4, 10) - inch());
        let even = settopoint(pw - inch().mul_int(2) - tw - odd);
        (odd, even)
    } else {
        let odd = settopoint(rest.div_int(2) - inch());
        (odd, odd)
    };
    let mut tm = ph - inch().mul_int(2) - head_height - head_sep - th - foot_skip;
    tm = tm - tm.div_int(2);
    let tm = settopoint(tm);
    Geometry {
        paper_width: pw,
        paper_height: ph,
        text_width: tw,
        text_height: th,
        odd_left: inch() + odd,
        even_left: inch() + even,
        top: inch() + tm,
        head_height,
        head_sep,
        foot_skip,
    }
}

/// Applies `geometry` package options to the class geometry.
pub fn apply_geometry(
    g: &Geometry,
    opts: &[(String, String)],
    twoside: bool,
    eval: &dyn Fn(&str) -> Option<Scaled>,
) -> Geometry {
    if opts.is_empty() {
        return g.clone();
    }
    let mut paper_name: Option<String> = None;
    let (mut left, mut right, mut top, mut bottom) = (None, None, None, None);
    let (mut tw, mut th) = (None, None);
    let mut binding = Scaled::ZERO;
    let mut out = g.clone();
    let mut has_layout = false;
    let (mut paper_w, mut paper_h) = (None, None);
    let (mut include_head, mut include_foot) = (false, false);
    let (mut hscale, mut vscale) = (None, None);
    let (mut hratio, mut vratio) = (None, None);
    let ratio = |v: &str| -> Option<(i32, i32)> {
        let (a, b) = v.trim().split_once(':')?;
        let (a, b) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        (a >= 0 && b >= 0 && a + b > 0).then_some((a, b))
    };
    for (k, v) in opts {
        let val = || eval(v);
        match k.as_str() {
            p if p.ends_with("paper") && v.is_empty() => paper_name = Some(p.to_string()),
            "paper" | "papername" => paper_name = Some(v.clone()),
            "margin" => {
                let m = val();
                left = m;
                right = m;
                top = m;
                bottom = m;
                has_layout = true;
            }
            "hmargin" => {
                left = val();
                right = left;
                has_layout = true;
            }
            "vmargin" => {
                top = val();
                bottom = top;
                has_layout = true;
            }
            "left" | "lmargin" | "inner" => {
                left = val();
                has_layout = true;
            }
            "right" | "rmargin" | "outer" => {
                right = val();
                has_layout = true;
            }
            "top" | "tmargin" => {
                top = val();
                has_layout = true;
            }
            "bottom" | "bmargin" => {
                bottom = val();
                has_layout = true;
            }
            "textwidth" | "width" => {
                tw = val();
                has_layout = true;
            }
            "textheight" | "height" => {
                th = val();
                has_layout = true;
            }
            "headheight" => {
                if let Some(x) = val() {
                    out.head_height = x;
                }
            }
            "headsep" => {
                if let Some(x) = val() {
                    out.head_sep = x;
                }
            }
            "footskip" => {
                if let Some(x) = val() {
                    out.foot_skip = x;
                }
            }
            "bindingoffset" => binding = val().unwrap_or_default(),
            "paperwidth" => paper_w = val(),
            "paperheight" => paper_h = val(),
            "papersize" => {
                let v = v.trim().trim_start_matches('{').trim_end_matches('}');
                if let Some((w, h)) = v.split_once(',') {
                    paper_w = eval(w.trim());
                    paper_h = eval(h.trim());
                }
            }
            "includehead" => include_head = true,
            "includefoot" => include_foot = true,
            "includeheadfoot" | "includeall" => {
                include_head = true;
                include_foot = true;
            }
            "scale" => {
                hscale = crate::keyval::parse_factor(v);
                vscale = hscale;
                has_layout = true;
            }
            "hscale" => {
                hscale = crate::keyval::parse_factor(v);
                has_layout = true;
            }
            "vscale" => {
                vscale = crate::keyval::parse_factor(v);
                has_layout = true;
            }
            "hmarginratio" => hratio = ratio(v),
            "vmarginratio" => vratio = ratio(v),
            "marginratio" => {
                hratio = ratio(v);
                vratio = hratio;
            }
            "landscape" => {}
            _ => {}
        }
    }
    if let Some(p) = &paper_name {
        let (w, h) = paper(p);
        out.paper_width = w;
        out.paper_height = h;
    }
    if let Some(w) = paper_w {
        out.paper_width = w;
    }
    if let Some(h) = paper_h {
        out.paper_height = h;
    }
    let pw = out.paper_width - binding;
    let ph = out.paper_height;
    // keep: geometry's `hscale`/`vscale`: the total body is that fraction of the paper
    // (`\Gm@width = \Gm@hscale\Gm@layoutwidth`), like `width`/`totalheight`
    let times = |d: Scaled, f: i32| d.mul_int(f >> 16) + d.xn_over_d(f & 0xFFFF, 65_536);
    if let (Some(f), None) = (hscale, tw) {
        tw = Some(times(pw, f));
    }
    let head_foot = |ih: bool, ifo: bool| {
        (if ih {
            out.head_height + out.head_sep
        } else {
            Scaled::ZERO
        }) + if ifo { out.foot_skip } else { Scaled::ZERO }
    };
    if let (Some(f), None) = (vscale, th) {
        th = Some(times(ph, f) - head_foot(include_head, include_foot));
    }
    // keep: geometry's `hmarginratio` (left:right; default 1:1, two-sided 2:3) and
    // `vmarginratio` (top:bottom, default 2:3) share out what the body leaves
    let hpart = |room: Scaled| match hratio {
        Some((a, b)) => room.xn_over_d(a, a + b),
        None if twoside => room.xn_over_d(2, 5),
        None => room.div_int(2),
    };
    let vpart = |room: Scaled| {
        let (a, b) = vratio.unwrap_or((2, 3));
        room.xn_over_d(a, a + b)
    };
    if !has_layout {
        // keep: geometry's default layout: scale 0.7, centred (marginratio 1:1 / 2:3 twoside)
        let w = pw.xn_over_d(7, 10);
        let h = ph.xn_over_d(7, 10);
        let lm = hpart(pw - w);
        let tm = vpart(ph - h);
        left = Some(lm);
        right = Some(pw - w - lm);
        top = Some(tm);
        bottom = Some(ph - h - tm);
    }
    let (l, w) = match (left, tw, right) {
        (Some(l), Some(w), _) => (l, w),
        (Some(l), None, Some(r)) => (l, pw - l - r),
        (None, Some(w), Some(r)) => (pw - w - r, w),
        (None, Some(w), None) => (hpart(pw - w), w),
        (Some(l), None, None) => (l, pw - l.mul_int(2)),
        (None, None, Some(r)) => (r, pw - r.mul_int(2)),
        // keep: only vertical dimensions given: geometry's default hscale 0.7
        (None, None, None) if has_layout => {
            let w = pw.xn_over_d(7, 10);
            (hpart(pw - w), w)
        }
        (None, None, None) => (out.odd_left, out.text_width),
    };
    // keep: `includehead`/`includefoot`: the margins are measured to the head's top and the
    // foot's baseline, so the text body is shorter by them (`top`..: the total body)
    let head = if include_head {
        out.head_height + out.head_sep
    } else {
        Scaled::ZERO
    };
    let foot = if include_foot {
        out.foot_skip
    } else {
        Scaled::ZERO
    };
    let extra = head + foot;
    let (t, h) = match (top, th, bottom) {
        (Some(t), Some(h), _) => (t + head, h),
        (Some(t), None, Some(b)) => (t + head, ph - t - b - extra),
        (None, Some(h), Some(b)) => (ph - h - b - foot, h),
        (None, Some(h), None) => (vpart(ph - h - extra) + head, h),
        (Some(t), None, None) => (t + head, ph - t.mul_int(2) - extra),
        (None, None, Some(b)) => (b + head, ph - b.mul_int(2) - extra),
        // keep: only horizontal dimensions given: geometry's default vscale 0.7
        (None, None, None) if has_layout => {
            let total = ph.xn_over_d(7, 10);
            (vpart(ph - total) + head, total - extra)
        }
        (None, None, None) => (out.top + out.head_height + out.head_sep, out.text_height),
    };
    out.text_width = w;
    out.text_height = h;
    out.odd_left = l + binding;
    out.even_left = if twoside {
        // keep: mirrored: the outer margin is on the left of even pages
        out.paper_width - binding - w - l
    } else {
        l + binding
    };
    out.top = t - out.head_height - out.head_sep;
    out
}

/// The (font size, `\baselineskip`) of a size command, with the overrides of §5.8.
pub fn sized(
    base: u8,
    s: Size,
    overrides: &std::collections::BTreeMap<usize, (i32, i32)>,
) -> (Scaled, Scaled) {
    match overrides.get(&s.index()) {
        Some(&(a, b)) => (Scaled(a), Scaled(b)),
        None => size_table(base)[s.index()],
    }
}

/// `\@startsection` parameters of a heading level.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SectionStyle {
    /// Indent of the heading.
    pub indent: Scaled,
    /// beforeskip (negative: no indent after; value is its absolute), in ex of the
    /// heading's own normal font, as (natural, stretch, shrink) in thousandths of ex.
    pub before: (i32, i32, i32),
    /// afterskip; negative = run-in heading, in ex×1000 (or em×1000 when `run_in`).
    pub after: (i32, i32, i32),
    /// The size of the heading font.
    pub size: Size,
    /// Bold.
    pub bold: bool,
    /// Run-in (afterskip < 0): `-1em` horizontal space.
    pub run_in: bool,
    /// `\raggedright` in the style (§5.8).
    pub raggedright: bool,
    /// Small capitals (`\sc`, `\scshape`) in the style (§5.8).
    pub small_caps: bool,
    /// `\centering` in the style (class modules, §5.7).
    pub centered: bool,
    /// `\itshape` in the style.
    pub italic: bool,
    /// `\sffamily` in the style.
    pub sans: bool,
    /// The title is uppercased (`\MakeTextUppercase`, acmart).
    pub upper: bool,
    /// `before`/`after` are in thousandths of a pt, not of an ex.
    pub abs: bool,
    /// The natural widths of `before`/`after` exactly, overriding their first
    /// components: a class's `0.8cm` is 22.76228pt (TeX's §458 arithmetic), which
    /// thousandths of a pt cannot hold, and 19sp per heading move a balanced page. With
    /// it, the stretch and shrink of `before`/`after` are in thousandths of an ex even
    /// when `abs` is set (`0.8cm \@plus1ex \@minus.2ex`).
    pub natural_sp: Option<(Scaled, Scaled)>,
    /// Text after the number (`\@seccntformat`: `IEEEtran`'s `.`); empty by default.
    pub num_suffix: String,
    /// The space after the number in thousandths of an em (`\quad` = 1000; 0 is
    /// read as 1000).
    pub num_sep: i32,
    /// No number is printed (revtex's `prl`).
    pub no_number: bool,
    /// The next paragraph is indented (`\@afterindenttrue`: a positive beforeskip).
    pub indent_after: bool,
    /// A run-in title's space before the text, in thousandths of an em (`None`: 1em).
    pub run_in_space: Option<i32>,
    /// A run-in title ends with a period unless it ends with punctuation (the AMS
    /// classes' `\@addpunct.`).
    pub run_in_punct: bool,
    /// `\color{name}` in the style (a class's coloured headings), resolved when the
    /// heading is set.
    pub color: Option<String>,
}

/// Parses a `\@startsection` skip (`-2.0ex \@plus -0.5ex \@minus -0.2ex`, after the kernel
/// constants are replaced) into (natural, stretch, shrink) in thousandths of ex or em, and
/// whether the natural part is negative.
pub fn startsection_skip(s: &str) -> Option<((i32, i32, i32), bool)> {
    let s = s
        .replace("\\@plus", " plus ")
        .replace("\\@minus", " minus ")
        .replace("\\p@", "pt")
        .replace("\\z@", "0pt");
    let mut parts = [0i32; 3];
    let mut neg = false;
    let mut idx = 0;
    for w in s.split_whitespace().flat_map(|w| {
        let (a, b) = w
            .find(|c: char| c.is_ascii_digit() || c == '-' || c == '.')
            .filter(|&i| i > 0 && w[..i].chars().all(|c| c.is_ascii_alphabetic()))
            .map_or((w, ""), |i| w.split_at(i));
        [a.to_string(), b.to_string()]
    }) {
        match w.as_str() {
            "" => {}
            "plus" => idx = 1,
            "minus" => idx = 2,
            v => {
                let num: String = v
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
                    .collect();
                let f: f64 = num.parse().ok()?;
                if idx == 0 {
                    neg = f < 0.0;
                }
                parts[idx] = (f.abs() * 1000.0).round() as i32;
            }
        }
    }
    Some(((parts[0], parts[1], parts[2]), neg))
}

/// The heading styles of the standard classes (levels 1..5).
pub fn section_style(level: i32) -> SectionStyle {
    match level {
        1 => SectionStyle {
            indent: Scaled::ZERO,
            before: (3500, 1000, 200),
            after: (2300, 200, 0),
            size: Size::Large2,
            bold: true,
            run_in: false,
            raggedright: false,
            small_caps: false,
            ..SectionStyle::default()
        },
        2 => SectionStyle {
            indent: Scaled::ZERO,
            before: (3250, 1000, 200),
            after: (1500, 200, 0),
            size: Size::Large1,
            bold: true,
            run_in: false,
            raggedright: false,
            small_caps: false,
            ..SectionStyle::default()
        },
        3 => SectionStyle {
            indent: Scaled::ZERO,
            before: (3250, 1000, 200),
            after: (1500, 200, 0),
            size: Size::Normal,
            bold: true,
            run_in: false,
            raggedright: false,
            small_caps: false,
            ..SectionStyle::default()
        },
        _ => SectionStyle {
            indent: Scaled::ZERO,
            before: (3250, 1000, 200),
            after: (1000, 0, 0),
            size: Size::Normal,
            bold: true,
            run_in: true,
            raggedright: false,
            small_caps: false,
            ..SectionStyle::default()
        },
    }
}

/// List parameters per nesting level (`\@listi`.. of size1x.clo).
#[derive(Clone, Copy, Debug)]
pub struct ListParams {
    /// `\leftmargin` in em×1000 of the normal font (`\leftmargini` = 2.5em, ...).
    pub left_margin_em: i32,
    /// `\topsep`
    pub top_sep: Glue,
    /// `\parsep`
    pub par_sep: Glue,
    /// `\itemsep`
    pub item_sep: Glue,
    /// `\partopsep`
    pub par_top_sep: Glue,
}

fn g(a: &str, b: &str, c: &str) -> Glue {
    Glue::new(pt(a), pt(b), pt(c))
}

/// The normal `\baselineskip` of amsart/amsbook (their `\@typesizes`).
pub fn ams_baselineskip(size: u8) -> Scaled {
    crate::packages::bookclass::size_table(&crate::tree::ClassFamily::Ams, size)
        .map_or(size_table(size)[crate::tree::Size::Normal.index()].1, |t| {
            pt(t[crate::tree::Size::Normal.index()].1)
        })
}

/// amsart/amsbook's `\@adjustvertspacing` at the normal size: (`\smallskipamount`,
/// `\medskipamount`, `\bigskipamount`), from `\bigskipamount .7\baselineskip plus
/// .7\baselineskip` halved twice (SPEC §5.7).
pub fn ams_skips(size: u8) -> (Glue, Glue, Glue) {
    let b = ams_baselineskip(size);
    let seven = folio_layout::scaled::round_decimals("7");
    let w = b.xn_over_d(seven, 65536);
    let big = Glue::new(w, w, Scaled::ZERO);
    let half = |g: Glue| {
        Glue::new(
            g.width.div_int(2),
            g.stretch.div_int(2),
            g.shrink.div_int(2),
        )
    };
    let med = half(big);
    (half(med), med, big)
}

/// The list parameters for `depth` (1-based) in a class of `size` pt.
pub fn list_params(size: u8, depth: u8) -> ListParams {
    let left = match depth {
        1 => 2500,
        2 => 2200,
        3 => 1870,
        4 => 1700,
        5 => 1000,
        _ => 1000,
    };
    let (top, par, item, ptop) = match (size, depth) {
        (10, 1) => (
            g("8", "2", "4"),
            g("4", "2", "1"),
            g("4", "2", "1"),
            g("2", "1", "1"),
        ),
        (11, 1) => (
            g("9", "3", "5"),
            g("4.5", "2", "1"),
            g("4.5", "2", "1"),
            g("3", "1", "1"),
        ),
        (12, 1) => (
            g("10", "4", "6"),
            g("5", "2.5", "1"),
            g("5", "2.5", "1"),
            g("3", "2", "2"),
        ),
        (10, 2) => (
            g("4", "2", "1"),
            g("2", "1", "1"),
            g("2", "1", "1"),
            g("2", "1", "1"),
        ),
        (11, 2) => (
            g("4.5", "2", "1"),
            g("2", "1", "1"),
            g("2", "1", "1"),
            g("3", "1", "1"),
        ),
        (12, 2) => (
            g("5", "2.5", "1"),
            g("2.5", "1", "1"),
            g("2.5", "1", "1"),
            g("3", "2", "2"),
        ),
        (10, _) => (
            g("2", "1", "1"),
            Glue::ZERO,
            g("2", "1", "1"),
            g("2", "1", "1"),
        ),
        (11, _) => (
            g("2", "1", "1"),
            Glue::ZERO,
            g("2", "1", "1"),
            g("3", "1", "1"),
        ),
        _ => (
            g("2.5", "1", "1"),
            Glue::ZERO,
            g("2.5", "1", "1"),
            g("3", "2", "2"),
        ),
    };
    let (top, par, item) = if depth >= 4 {
        (top, Glue::ZERO, top)
    } else {
        (top, par, item)
    };
    // keep: `\@listiii`: `\partopsep \p@ \@plus\z@ \@minus\p@` (deeper levels keep it)
    let ptop = if depth >= 3 { g("1", "0", "1") } else { ptop };
    ListParams {
        left_margin_em: left,
        top_sep: top,
        par_sep: par,
        item_sep: item,
        par_top_sep: ptop,
    }
}

/// `\footnotesep` of the class size.
pub fn footnote_sep(size: u8) -> Scaled {
    match size {
        11 => pt("7.7"),
        12 => pt("8.4"),
        _ => pt("6.65"),
    }
}

/// `\skip\footins`.
pub fn footins_skip(size: u8) -> Glue {
    match size {
        11 => g("10", "4", "2"),
        12 => g("10.8", "4", "2"),
        _ => g("9", "4", "2"),
    }
}

/// `\parindent`: two-column classes set `1em`, the quad of the normal-size font
/// (`cmr10` at 10/10.95pt, `cmr12` at 12pt), as pdflatex's `\the\parindent` shows.
pub fn par_indent(size: u8, twocolumn: bool) -> Scaled {
    if twocolumn {
        return match size {
            11 => pt("10.95003"),
            12 => pt("11.74988"),
            _ => pt("10.00002"),
        };
    }
    match size {
        11 => pt("17"),
        // keep: size12.clo: 1.5em of cmr12
        12 => pt("17.62482"),
        _ => Scaled::pt(15),
    }
}

/// `\sf@size`: the script size for a text size (`\DeclareMathSizes` of `fontmath.ltx`).
pub fn script_size(text: Scaled) -> Scaled {
    let t = text.0;
    let p = |s: &str| pt(s);
    if t <= p("7").0 {
        p("5")
    } else if t <= p("9").0 {
        p("6")
    } else if t <= p("10").0 {
        p("7")
    } else if t <= p("12").0 {
        p("8")
    } else if t <= p("14.4").0 {
        p("10")
    } else if t <= p("17.28").0 {
        p("12")
    } else if t <= p("20.74").0 {
        p("14.4")
    } else {
        p("20.74")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_7_article_letter_geometry() {
        let c = ClassInfo {
            name: "article".into(),
            size: 10,
            options: Vec::new(),
            twoside: false,
            twocolumn: false,
            paper: "letterpaper".into(),
            titlepage: false,
            openright: false,
            family: crate::tree::ClassFamily::Standard,
        };
        let g = class_geometry(&c);
        assert_eq!(g.text_width, Scaled::pt(345));
        assert_eq!(g.text_height, Scaled::pt(550));
        assert_eq!(g.odd_left, inch() + Scaled::pt(62));
        assert_eq!(g.top, inch() + Scaled::pt(16));
        let c12 = ClassInfo {
            size: 12,
            paper: "a4paper".into(),
            ..c
        };
        let g = class_geometry(&c12);
        assert_eq!(g.text_width, Scaled::pt(390));
        assert_eq!(g.text_height, Scaled::pt(592));
    }

    // SPEC §5.8 geometry: pdflatex probes of article (letter paper) with geometry.
    #[test]
    fn s5_8_geometry_defaults_and_includehead() {
        let c = ClassInfo {
            name: "article".into(),
            size: 10,
            options: Vec::new(),
            twoside: false,
            twocolumn: false,
            paper: "letterpaper".into(),
            titlepage: false,
            openright: false,
            family: crate::tree::ClassFamily::Standard,
        };
        let base = class_geometry(&c);
        let ev = |s: &str| Scaled::parse(s);
        let opts = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect()
        };
        let near = |a: Scaled, pt: &str| (a - Scaled::parse(pt).unwrap_or_default()).0.abs() < 700;
        let g = apply_geometry(&base, &opts(&[("textheight", "600pt")]), false, &ev);
        assert!(near(g.text_width, "430.00462pt"), "{:?}", g.text_width);
        assert!(near(g.top, "40.98799pt"), "{:?}", g.top);
        let g = apply_geometry(
            &base,
            &opts(&[("includehead", ""), ("top", "1in"), ("bottom", "1in")]),
            false,
            &ev,
        );
        assert!(near(g.text_height, "613.43001pt"), "{:?}", g.text_height);
        assert!(near(g.top, "72.27pt"), "{:?}", g.top);
        let g = apply_geometry(
            &base,
            &opts(&[("includeheadfoot", ""), ("top", "1in"), ("bottom", "1in")]),
            false,
            &ev,
        );
        assert!(near(g.text_height, "583.43001pt"), "{:?}", g.text_height);
        let g = apply_geometry(&base, &opts(&[("papersize", "{400pt,500pt}")]), false, &ev);
        assert_eq!(g.paper_height, Scaled::pt(500));
    }
}
