//! Visual-difference flags (informational, not graded): where on a page folio's output
//! departs from the oracle's, in five categories.
//!
//! | flag    | what it catches |
//! |---------|-----------------|
//! | `GAP`   | a vertical blank run that differs from the reference by more than a text line (missing figure, extra skip) |
//! | `SHIFT` | matched text lines more than one line higher/lower, or the page's text reflowed |
//! | `COLOR` | coloured-pixel area or average hue differs (missing colour boxes, wrong link colour) |
//! | `SHAPE` | 16×16-pixel blocks differ strongly (a figure, box or rule drawn differently) |
//! | `LINKS` | link count or link targets on the page differ |
//!
//! Everything here is a pure function over decoded RGB pages ([`Rgb`]), text lines from
//! `pdftotext -bbox-layout` ([`parse_bbox_layout`]) and per-page link targets
//! ([`page_links`]), so it is unit-tested on synthetic images. The thresholds are the
//! constants below; they were calibrated on the maintainer's `NeurIPS` paper and the
//! corpus with the Python prototype this replaces (`vdiff.py`), and are expressed in
//! points so that they don't depend on [`VDIFF_DPI`] (except the pixel-count ones,
//! which are given at that resolution).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{json, Value};

/// Resolution of the RGB renders the flags are computed on. Coarse on purpose: the
/// flags look for gross differences, and 50 dpi keeps a 50-page paper cheap.
pub const VDIFF_DPI: u32 = 50;
/// One body text line in pt (10 pt type on 11–12 pt leading): the unit of `GAP`/`SHIFT`.
pub const LINE_PT: f64 = 11.0;
/// A pixel is ink when any channel is below this (so coloured text counts as ink).
pub const INK_LEVEL: u8 = 200;
/// Blank runs shorter than this (× [`LINE_PT`]) are ordinary leading, not gaps.
pub const GAP_MIN_RUN: f64 = 0.8;
/// A reference gap and a candidate gap are "the same gap" when their tops are within
/// this many lines of each other.
pub const GAP_NEAR: f64 = 3.0;
/// Two matched gaps differ when their heights differ by more than this many lines.
pub const GAP_TOLERANCE: f64 = 1.2;
/// Only gaps taller than this many lines are reported (smaller ones are noise from
/// display skips and heading spacing).
pub const GAP_MIN_FLAG: f64 = 1.8;
/// A matched text line has shifted when its top moved by more than this many lines.
pub const SHIFT_LINES: f64 = 1.0;
/// The page counts as reflowed when fewer than this fraction of the reference's text
/// lines have an identical line on the candidate page.
pub const REFLOW_MATCH_FRACTION: f64 = 0.5;
/// A pixel is coloured when `max(r,g,b) − min(r,g,b)` exceeds this.
pub const COLOR_SATURATION: u8 = 40;
/// Pages with fewer coloured pixels than this (on both sides, at [`VDIFF_DPI`]) are
/// not checked for colour: anti-aliasing fringes and a few coloured link glyphs.
pub const COLOR_MIN_PX: usize = 150;
/// Coloured area differs when `|a − b| > COLOR_AREA_FRACTION · max(a, b)`.
pub const COLOR_AREA_FRACTION: f64 = 0.35;
/// With similar area, the hue differs when a channel of the mean colour of the
/// coloured pixels differs by more than this (0–255).
pub const COLOR_HUE_DELTA: f64 = 45.0;
/// Side of the square blocks compared by `SHAPE`, in pixels at [`VDIFF_DPI`] (≈ 23 pt):
/// big enough to ignore sub-word shifts, small enough to see a missing rule or box.
pub const SHAPE_CELL_PX: usize = 16;
/// A block differs when its mean gray level differs by more than this (0–255).
pub const SHAPE_CELL_DELTA: f64 = 60.0;
/// `SHAPE` is flagged when at least this many blocks on the page differ.
pub const SHAPE_MIN_CELLS: usize = 6;
/// `LINKS` count check: flagged when `|a − b| > max(1, LINKS_COUNT_FRACTION · a)`.
pub const LINKS_COUNT_FRACTION: f64 = 0.2;
/// `LINKS` target check (counts similar): flagged when more than
/// `max(1, LINKS_TARGET_FRACTION · a)` of the sorted targets differ.
pub const LINKS_TARGET_FRACTION: f64 = 0.25;

// ------------------------------------------------------------------------- inputs

/// An 8-bit RGB image, row-major, 3 bytes per pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Rgb {
    /// A `w`×`h` image filled with one colour.
    pub fn filled(w: usize, h: usize, c: [u8; 3]) -> Rgb {
        Rgb {
            w,
            h,
            px: c.iter().copied().cycle().take(w * h * 3).collect(),
        }
    }

    pub fn get(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.w + x) * 3;
        [self.px[i], self.px[i + 1], self.px[i + 2]]
    }

    pub fn set(&mut self, x: usize, y: usize, c: [u8; 3]) {
        let i = (y * self.w + x) * 3;
        self.px[i..i + 3].copy_from_slice(&c);
    }

    /// Fill the rectangle `[x0, x1) × [y0, y1)` (clipped to the image).
    pub fn fill_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]) {
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                self.set(x, y, c);
            }
        }
    }
}

/// Parse a binary PPM (`P6`, maxval 255), as written by `mutool draw -c rgb`.
pub fn parse_ppm(data: &[u8]) -> Option<Rgb> {
    let mut pos = 0;
    let mut fields = Vec::new();
    while fields.len() < 4 {
        while pos < data.len() && data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if data.get(pos) == Some(&b'#') {
            while pos < data.len() && data[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        let start = pos;
        while pos < data.len() && !data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if start == pos {
            return None;
        }
        fields.push(std::str::from_utf8(&data[start..pos]).ok()?);
    }
    pos += 1;
    if fields[0] != "P6" || fields[3] != "255" {
        return None;
    }
    let w: usize = fields[1].parse().ok()?;
    let h: usize = fields[2].parse().ok()?;
    let px = data.get(pos..pos + w * h * 3)?.to_vec();
    Some(Rgb { w, h, px })
}

/// One text line of a page: its top edge and left edge (pt from the page's top-left)
/// and its words joined by single spaces.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub y: f64,
    pub x: f64,
    pub text: String,
}

fn attr(tag: &str, name: &str) -> Option<f64> {
    let k = format!("{name}=\"");
    let s = tag.find(&k)? + k.len();
    let e = tag[s..].find('"')? + s;
    tag[s..e].parse().ok()
}

/// The text lines of every page from `pdftotext -bbox-layout` output (XHTML with
/// `<page>`, `<line xMin yMin …>` and `<word>` elements). Entities are left escaped:
/// both sides are escaped the same way, and only equality matters.
pub fn parse_bbox_layout(xml: &str) -> Vec<Vec<TextLine>> {
    let mut pages = Vec::new();
    for page in xml
        .split("<page")
        .skip(1)
        .filter(|p| p.starts_with([' ', '>', '\n']))
    {
        let page = page.split("</page>").next().unwrap_or("");
        let mut lines = Vec::new();
        for line in page.split("<line ").skip(1) {
            let (tag, body) = line.split_once('>').unwrap_or((line, ""));
            let body = body.split("</line>").next().unwrap_or("");
            let words: Vec<&str> = body
                .split("<word ")
                .skip(1)
                .filter_map(|w| {
                    let (_, rest) = w.split_once('>')?;
                    Some(rest.split("</word>").next()?.trim())
                })
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                continue;
            }
            lines.push(TextLine {
                y: attr(tag, "yMin").unwrap_or(0.0),
                x: attr(tag, "xMin").unwrap_or(0.0),
                text: words.join(" "),
            });
        }
        pages.push(lines);
    }
    pages
}

/// Per-page link targets from the harness's `links.tsv` (`page<TAB>uri<TAB>target
/// page`, one line per link annotation): an internal link becomes `p<target page>`,
/// an external one its URI. `npages` sizes the result (pages without links are empty).
pub fn page_links(tsv: &str, npages: usize) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new(); npages];
    for l in tsv.lines() {
        let mut f = l.split('\t');
        let (Some(p), Some(uri), Some(tp)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let Ok(p) = p.parse::<usize>() else { continue };
        if p == 0 || p > npages {
            continue;
        }
        let t = if uri.starts_with('#') {
            format!("p{tp}")
        } else {
            uri.to_string()
        };
        out[p - 1].push(t);
    }
    out
}

// -------------------------------------------------------------------------- flags

/// A flag category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Gap,
    Shift,
    Color,
    Shape,
    Links,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Gap,
        Kind::Shift,
        Kind::Color,
        Kind::Shape,
        Kind::Links,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Gap => "GAP",
            Kind::Shift => "SHIFT",
            Kind::Color => "COLOR",
            Kind::Shape => "SHAPE",
            Kind::Links => "LINKS",
        }
    }
}

/// One flag on one page, with a human-readable detail (`folio blank 40pt at y=300…`).
#[derive(Debug, Clone, PartialEq)]
pub struct Flag {
    pub kind: Kind,
    pub detail: String,
}

impl std::fmt::Display for Flag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}({})", self.kind.name(), self.detail)
    }
}

/// One side of a page comparison.
#[derive(Debug, Clone, Copy)]
pub struct Page<'a> {
    pub img: &'a Rgb,
    pub lines: &'a [TextLine],
    /// `None` when links could not be extracted (no `mutool`): `LINKS` is not checked.
    pub links: Option<&'a [String]>,
}

fn pt_per_px() -> f64 {
    72.0 / f64::from(VDIFF_DPI)
}

/// Vertical blank runs between content, top to bottom: `(top_pt, height_pt)`. The top
/// margin (before the first ink) and the bottom margin (after the last) are not runs.
pub fn blank_runs(img: &Rgb) -> Vec<(f64, f64)> {
    let pt = pt_per_px();
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    let mut seen = false;
    for y in 0..img.h {
        let row = &img.px[y * img.w * 3..(y + 1) * img.w * 3];
        let ink = row
            .chunks_exact(3)
            .any(|c| c.iter().any(|&v| v < INK_LEVEL));
        if ink {
            if let Some(s) = start.take() {
                runs.push((s as f64 * pt, (y - s) as f64 * pt));
            }
            seen = true;
        } else if seen && start.is_none() {
            start = Some(y);
        }
    }
    runs.retain(|r| r.1 >= LINE_PT * GAP_MIN_RUN);
    runs
}

/// The first gap of `a` with no counterpart in `b`: no gap of `b` starts within
/// [`GAP_NEAR`] lines of it with a height within [`GAP_TOLERANCE`] lines. Returns
/// `(top, height, closest height in b nearby or 0)`. (Every nearby gap is a candidate,
/// so a small gap followed closely by a big one still finds its partner.)
fn unmatched_gap(a: &[(f64, f64)], b: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    for &(y, g) in a {
        let closest = b
            .iter()
            .filter(|(y2, _)| (y2 - y).abs() < GAP_NEAR * LINE_PT)
            .map(|r| r.1)
            .min_by(|x, z| (x - g).abs().total_cmp(&(z - g).abs()));
        let differs = closest.is_none_or(|n| (g - n).abs() > LINE_PT * GAP_TOLERANCE);
        if differs && g > LINE_PT * GAP_MIN_FLAG {
            return Some((y, g, closest.unwrap_or(0.0)));
        }
    }
    None
}

/// Longest common subsequence of two line lists by text: the matched index pairs.
fn match_lines(a: &[TextLine], b: &[TextLine]) -> Vec<(usize, usize)> {
    // Pages have at most a few hundred lines; cap the table for pathological pages.
    let (n, m) = (a.len().min(1500), b.len().min(1500));
    let mut t = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[at(i, j)] = if a[i].text == b[j].text {
                t[at(i + 1, j + 1)] + 1
            } else {
                t[at(i + 1, j)].max(t[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i].text == b[j].text {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if t[at(i + 1, j)] >= t[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn shift_flag(a: &[TextLine], b: &[TextLine]) -> Option<Flag> {
    let pairs = match_lines(a, b);
    let dys: Vec<f64> = pairs.iter().map(|&(i, j)| b[j].y - a[i].y).collect();
    let matched = dys.len();
    if !a.is_empty() && (matched as f64) < REFLOW_MATCH_FRACTION * a.len() as f64 {
        return Some(Flag {
            kind: Kind::Shift,
            detail: format!("text reflowed: only {matched}/{} lines match", a.len()),
        });
    }
    let big: Vec<f64> = dys
        .into_iter()
        .filter(|d| d.abs() > SHIFT_LINES * LINE_PT)
        .collect();
    let max = big
        .iter()
        .copied()
        .fold(0.0f64, |m, d| if d.abs() > m.abs() { d } else { m });
    (!big.is_empty()).then(|| Flag {
        kind: Kind::Shift,
        detail: format!("{}/{matched} lines off >1 line, max {max:+.0}pt", big.len()),
    })
}

fn colour_stats(img: &Rgb, w: usize, h: usize) -> (usize, [f64; 3]) {
    let mut n = 0usize;
    let mut sum = [0f64; 3];
    for y in 0..h {
        for x in 0..w {
            let c = img.get(x, y);
            let (mx, mn) = (c.iter().max().copied(), c.iter().min().copied());
            if mx.unwrap_or(0) - mn.unwrap_or(0) > COLOR_SATURATION {
                n += 1;
                for k in 0..3 {
                    sum[k] += f64::from(c[k]);
                }
            }
        }
    }
    let mean = if n == 0 {
        [0.0; 3]
    } else {
        sum.map(|s| s / n as f64)
    };
    (n, mean)
}

fn colour_flag(a: &Rgb, b: &Rgb, w: usize, h: usize) -> Option<Flag> {
    let (na, ha) = colour_stats(a, w, h);
    let (nb, hb) = colour_stats(b, w, h);
    let big = na.max(nb);
    if big > COLOR_MIN_PX && na.abs_diff(nb) as f64 > COLOR_AREA_FRACTION * big as f64 {
        return Some(Flag {
            kind: Kind::Color,
            detail: format!("coloured px ref {na} folio {nb}"),
        });
    }
    if na > COLOR_MIN_PX {
        let hb = if nb == 0 { ha } else { hb };
        let d = (0..3).map(|k| (ha[k] - hb[k]).abs()).fold(0.0, f64::max);
        if d > COLOR_HUE_DELTA {
            let r = |v: [f64; 3]| v.map(|x| x.round() as i64);
            return Some(Flag {
                kind: Kind::Color,
                detail: format!("hue ref {:?} folio {:?}", r(ha), r(hb)),
            });
        }
    }
    None
}

/// Mean gray level of each `SHAPE_CELL_PX` block of the `w`×`h` top-left region.
fn cells(img: &Rgb, w: usize, h: usize) -> (usize, usize, Vec<f64>) {
    let (cw, ch) = (w / SHAPE_CELL_PX, h / SHAPE_CELL_PX);
    let mut v = vec![0f64; cw * ch];
    for y in 0..ch * SHAPE_CELL_PX {
        for x in 0..cw * SHAPE_CELL_PX {
            let c = img.get(x, y);
            let g = (f64::from(c[0]) + f64::from(c[1]) + f64::from(c[2])) / 3.0;
            v[(y / SHAPE_CELL_PX) * cw + x / SHAPE_CELL_PX] += g;
        }
    }
    let n = (SHAPE_CELL_PX * SHAPE_CELL_PX) as f64;
    for x in &mut v {
        *x /= n;
    }
    (cw, ch, v)
}

fn shape_flag(a: &Rgb, b: &Rgb, w: usize, h: usize) -> Option<Flag> {
    let (cw, _, ca) = cells(a, w, h);
    let (_, _, cb) = cells(b, w, h);
    let bad: Vec<usize> = (0..ca.len())
        .filter(|&i| (ca[i] - cb[i]).abs() > SHAPE_CELL_DELTA)
        .collect();
    if bad.len() < SHAPE_MIN_CELLS || cw == 0 {
        return None;
    }
    let mean_row = bad.iter().map(|i| (i / cw) as f64).sum::<f64>() / bad.len() as f64;
    let y = (mean_row + 0.5) * SHAPE_CELL_PX as f64 * pt_per_px();
    Some(Flag {
        kind: Kind::Shape,
        detail: format!("{} cells differ, around y={y:.0}pt", bad.len()),
    })
}

fn links_flag(a: &[String], b: &[String]) -> Option<Flag> {
    let slack = |f: f64| (f * a.len() as f64).max(1.0);
    if a.len().abs_diff(b.len()) as f64 > slack(LINKS_COUNT_FRACTION) {
        return Some(Flag {
            kind: Kind::Links,
            detail: format!("count ref {} folio {}", a.len(), b.len()),
        });
    }
    let mut sa = a.to_vec();
    let mut sb = b.to_vec();
    sa.sort();
    sb.sort();
    let wrong = sa.iter().zip(&sb).filter(|(x, y)| x != y).count();
    (wrong as f64 > slack(LINKS_TARGET_FRACTION)).then(|| Flag {
        kind: Kind::Links,
        detail: format!("{wrong}/{} targets differ", a.len()),
    })
}

/// The flags for one page pair (reference `r`, candidate `c`), in [`Kind`] order. The
/// images are compared over their common top-left region.
pub fn page_flags(r: &Page, c: &Page) -> Vec<Flag> {
    let mut flags = Vec::new();
    let (w, h) = (r.img.w.min(c.img.w), r.img.h.min(c.img.h));
    // GAP: on the common region only, so a taller page doesn't add a bottom gap.
    let crop = |img: &Rgb| -> Rgb {
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            px.extend_from_slice(&img.px[y * img.w * 3..(y * img.w + w) * 3]);
        }
        Rgb { w, h, px }
    };
    let (ia, ib) = (crop(r.img), crop(c.img));
    let (ga, gb) = (blank_runs(&ia), blank_runs(&ib));
    let mut gap = None;
    if let Some((y, g, o)) = unmatched_gap(&gb, &ga) {
        gap = Some(format!("folio blank {g:.0}pt at y={y:.0}, ref {o:.0}pt"));
    }
    if let Some((y, g, o)) = unmatched_gap(&ga, &gb) {
        let s = format!("ref blank {g:.0}pt at y={y:.0}, folio {o:.0}pt");
        gap = Some(gap.map_or(s.clone(), |a| format!("{a}; {s}")));
    }
    if let Some(d) = gap {
        flags.push(Flag {
            kind: Kind::Gap,
            detail: d,
        });
    }
    flags.extend(shift_flag(r.lines, c.lines));
    flags.extend(colour_flag(&ia, &ib, w, h));
    flags.extend(shape_flag(&ia, &ib, w, h));
    if let (Some(a), Some(b)) = (r.links, c.links) {
        flags.extend(links_flag(a, b));
    }
    flags
}

// ------------------------------------------------------------------------ results

/// The flags of a whole document.
#[derive(Debug, Clone, Default)]
pub struct DocVisual {
    pub ref_pages: usize,
    pub cand_pages: usize,
    /// Page pairs compared (`min(ref_pages, cand_pages)`).
    pub compared: usize,
    /// Whether links were available on both sides (`LINKS` checked).
    pub links_checked: bool,
    /// Flagged pages only: (1-based page, flags).
    pub pages: Vec<(usize, Vec<Flag>)>,
}

impl DocVisual {
    /// Pages flagged per category.
    pub fn totals(&self) -> BTreeMap<Kind, usize> {
        let mut m: BTreeMap<Kind, usize> = Kind::ALL.iter().map(|k| (*k, 0)).collect();
        for (_, fl) in &self.pages {
            for f in fl {
                *m.entry(f.kind).or_default() += 1;
            }
        }
        m
    }

    /// Compact cell for the console table: `G2 S0 C1 H3 L0` (H = sHape).
    pub fn cell(&self) -> String {
        let t = self.totals();
        let letter = |k: Kind| match k {
            Kind::Gap => 'G',
            Kind::Shift => 'S',
            Kind::Color => 'C',
            Kind::Shape => 'H',
            Kind::Links => 'L',
        };
        let mut s = String::new();
        for k in Kind::ALL {
            if k == Kind::Links && !self.links_checked {
                s.push_str("L-");
            } else {
                let _ = write!(s, "{}{}", letter(k), t[&k]);
            }
            if k != Kind::Links {
                s.push(' ');
            }
        }
        s
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ref_pages": self.ref_pages,
            "cand_pages": self.cand_pages,
            "compared": self.compared,
            "links_checked": self.links_checked,
            "totals": self.totals().iter().map(|(k, v)| (k.name().to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "pages": self.pages.iter().map(|(p, fl)| json!({
                "page": p,
                "flags": fl.iter().map(|f| json!({"kind": f.kind.name(), "detail": f.detail})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

// ------------------------------------------------------------------ side by side

/// Reference and candidate side by side, separated by a red bar, on a white canvas
/// as tall as the taller page.
pub fn side_by_side(a: &Rgb, b: &Rgb) -> Rgb {
    const BAR: usize = 10;
    let w = a.w + BAR + b.w;
    let h = a.h.max(b.h);
    let mut out = Rgb::filled(w, h, [255, 255, 255]);
    out.fill_rect(a.w, 0, a.w + BAR, h, [255, 0, 0]);
    for (img, x0) in [(a, 0), (b, a.w + BAR)] {
        for y in 0..img.h {
            let src = &img.px[y * img.w * 3..(y + 1) * img.w * 3];
            let d = (y * w + x0) * 3;
            out.px[d..d + img.w * 3].copy_from_slice(src);
        }
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, t) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

/// Encode as an 8-bit RGB PNG (filter 0 rows, zlib via `miniz_oxide`).
pub fn encode_png(img: &Rgb) -> Vec<u8> {
    let mut raw = Vec::with_capacity((img.w * 3 + 1) * img.h);
    for y in 0..img.h {
        raw.push(0);
        raw.extend_from_slice(&img.px[y * img.w * 3..(y + 1) * img.w * 3]);
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |ty: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&u32::try_from(img.w).unwrap_or(0).to_be_bytes());
    ihdr.extend_from_slice(&u32::try_from(img.h).unwrap_or(0).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];

    /// A US-letter page at `VDIFF_DPI` (425×550) with "text lines" as black bars every
    /// `lead` px from `top`, skipping rows in `blank` (px ranges).
    fn page(lines: usize, top: usize, lead: usize, blank: &[(usize, usize)]) -> Rgb {
        let mut img = Rgb::filled(425, 550, WHITE);
        let mut y = top;
        for _ in 0..lines {
            while let Some(&(_, e)) = blank.iter().find(|(s, e)| y >= *s && y < *e) {
                y = e;
            }
            img.fill_rect(60, y, 360, y + 5, BLACK);
            y += lead;
        }
        img
    }

    fn tl(y: f64, t: &str) -> TextLine {
        TextLine {
            y,
            x: 72.0,
            text: t.into(),
        }
    }

    fn flags(a: &Rgb, b: &Rgb) -> Vec<Kind> {
        let p = |img| Page {
            img,
            lines: &[],
            links: None,
        };
        page_flags(&p(a), &p(b)).iter().map(|f| f.kind).collect()
    }

    #[test]
    fn identical_pages_have_no_flags() {
        let a = page(40, 60, 11, &[]);
        assert!(flags(&a, &a).is_empty());
    }

    #[test]
    fn gap_flags_a_missing_figure() {
        let a = page(30, 60, 11, &[(150, 300)]); // a 150 px (216 pt) figure hole
        let b = page(30, 60, 11, &[]);
        let kinds = flags(&a, &b);
        assert!(kinds.contains(&Kind::Gap), "{kinds:?}");
        // a sub-line difference in one gap is not flagged
        let c = page(30, 60, 11, &[(150, 160)]);
        let d = page(30, 60, 11, &[(150, 163)]);
        assert!(!flags(&c, &d).contains(&Kind::Gap));
    }

    #[test]
    fn gap_matches_any_nearby_gap() {
        // a 27 pt gap right above a 500 pt one, on both sides: no flag
        let runs = [(173.0, 27.0), (205.0, 500.0)];
        assert!(unmatched_gap(&runs, &runs).is_none());
        assert_eq!(
            unmatched_gap(&[(173.0, 27.0)], &[(180.0, 500.0)]),
            Some((173.0, 27.0, 500.0))
        );
        assert!(unmatched_gap(&[(100.0, 15.0)], &[]).is_none()); // below GAP_MIN_FLAG
    }

    #[test]
    fn blank_runs_ignore_margins_and_leading() {
        let a = page(3, 100, 8, &[]);
        assert!(blank_runs(&a).is_empty());
        let b = page(3, 100, 40, &[]);
        let runs = blank_runs(&b);
        assert_eq!(runs.len(), 2);
        assert!((runs[0].1 - 35.0 * 72.0 / 50.0).abs() < 1e-9);
    }

    #[test]
    fn shift_flags_moved_and_reflowed_lines() {
        let a: Vec<TextLine> = (0..20)
            .map(|i| tl(100.0 + 12.0 * f64::from(i), &format!("line {i}")))
            .collect();
        let moved: Vec<TextLine> = a.iter().map(|l| tl(l.y + 30.0, &l.text)).collect();
        let f = shift_flag(&a, &moved).expect("shift");
        assert!(f.detail.starts_with("20/20 lines off"), "{}", f.detail);
        assert!(shift_flag(&a, &a).is_none());
        let small: Vec<TextLine> = a.iter().map(|l| tl(l.y + 5.0, &l.text)).collect();
        assert!(shift_flag(&a, &small).is_none());
        let other: Vec<TextLine> = (0..20).map(|i| tl(100.0, &format!("other {i}"))).collect();
        let f = shift_flag(&a, &other).expect("reflow");
        assert!(f.detail.contains("reflowed"), "{}", f.detail);
    }

    #[test]
    fn colour_flags_area_and_hue() {
        let mut a = page(10, 60, 11, &[]);
        a.fill_rect(100, 300, 200, 340, [230, 120, 120]); // 4000 reddish px
        let b = page(10, 60, 11, &[]);
        assert!(flags(&a, &b).contains(&Kind::Color));
        let mut c = page(10, 60, 11, &[]);
        c.fill_rect(100, 300, 200, 340, [120, 120, 230]); // same area, blue
        let f = colour_flag(&a, &c, 425, 550).expect("hue");
        assert!(f.detail.starts_with("hue"), "{}", f.detail);
        // a few coloured pixels are below the floor
        let mut d = b.clone();
        d.fill_rect(10, 10, 20, 20, [255, 0, 0]);
        assert!(colour_flag(&b, &d, 425, 550).is_none());
    }

    #[test]
    fn shape_flags_a_redrawn_box() {
        let mut a = page(10, 60, 11, &[]);
        a.fill_rect(100, 300, 260, 400, BLACK);
        let mut b = page(10, 60, 11, &[]);
        b.fill_rect(100, 300, 260, 400, WHITE);
        b.fill_rect(260, 300, 262, 400, BLACK); // just an outline remains
        let f = shape_flag(&a, &b, 425, 550).expect("shape");
        assert!(f.detail.contains("cells differ"), "{}", f.detail);
        // a one-pixel horizontal shift of text does not count
        let c = page(10, 60, 11, &[]);
        let mut d = Rgb::filled(425, 550, WHITE);
        for y in 0..550 {
            for x in 1..425 {
                d.set(x, y, c.get(x - 1, y));
            }
        }
        assert!(shape_flag(&c, &d, 425, 550).is_none());
    }

    #[test]
    fn links_flags_count_and_targets() {
        let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        let a = s(&["p3", "p4", "p5", "https://x", "p1"]);
        assert!(links_flag(&a, &a).is_none());
        assert!(links_flag(&a, &s(&["p3"])).is_some());
        let f = links_flag(&a, &s(&["p9", "p9", "p9", "https://x", "p1"])).expect("targets");
        assert!(f.detail.contains("targets differ"), "{}", f.detail);
        // one differing target out of five is within the slack
        assert!(links_flag(&a, &s(&["p3", "p4", "p6", "https://x", "p1"])).is_none());
        let tsv = "1\t#nameddest=a\t3\n2\thttps://x\t-\n9\t#x\t1\n";
        assert_eq!(page_links(tsv, 2), [s(&["p3"]), s(&["https://x"])]);
    }

    #[test]
    fn links_unchecked_without_extraction() {
        let a = page(10, 60, 11, &[]);
        let l = vec!["p1".to_string()];
        let r = Page {
            img: &a,
            lines: &[],
            links: Some(&l),
        };
        let c = Page {
            img: &a,
            lines: &[],
            links: None,
        };
        assert!(page_flags(&r, &c).is_empty());
    }

    #[test]
    fn bbox_layout_and_ppm_parse() {
        let xml = r#"<doc><page width="612" height="792"><flow><block><line xMin="72.5" yMin="100.25" xMax="1" yMax="2"><word xMin="1">Hello</word><word xMin="2">w&amp;rld</word></line></block></flow></page><page><line xMin="1" yMin="2"><word xMin="1">x</word></line></page></doc>"#;
        let p = parse_bbox_layout(xml);
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0],
            [tl(100.25, "Hello w&amp;rld")].map(|mut l| {
                l.x = 72.5;
                l
            })
        );
        assert_eq!(p[1][0].text, "x");
        let img = parse_ppm(b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06").expect("ppm");
        assert_eq!((img.w, img.h, img.get(1, 0)), (2, 1, [4, 5, 6]));
        assert!(parse_ppm(b"P5\n2 1\n255\n\x01\x02").is_none());
    }

    #[test]
    fn png_and_side_by_side() {
        let a = Rgb::filled(3, 2, BLACK);
        let b = Rgb::filled(2, 4, [10, 20, 30]);
        let s = side_by_side(&a, &b);
        assert_eq!((s.w, s.h), (15, 4));
        assert_eq!(s.get(4, 0), [255, 0, 0]);
        assert_eq!(s.get(0, 3), WHITE);
        assert_eq!(s.get(13, 3), [10, 20, 30]);
        let png = encode_png(&s);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert!(png.ends_with(&[0xAE, 0x42, 0x60, 0x82]));
    }

    #[test]
    fn doc_totals_and_cell() {
        let d = DocVisual {
            ref_pages: 2,
            cand_pages: 2,
            compared: 2,
            links_checked: false,
            pages: vec![(
                1,
                vec![
                    Flag {
                        kind: Kind::Gap,
                        detail: String::new(),
                    },
                    Flag {
                        kind: Kind::Shape,
                        detail: String::new(),
                    },
                ],
            )],
        };
        assert_eq!(d.cell(), "G1 S0 C0 H1 L-");
        assert_eq!(d.to_json()["totals"]["GAP"], 1);
    }
}
