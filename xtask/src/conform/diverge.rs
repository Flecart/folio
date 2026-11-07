//! First divergence (SPEC §9.2 measurement aid): *where* folio's output first departs
//! from the reference, so a fidelity round starts at the cause instead of re-deriving it
//! by hand. Pure functions over `pdftotext -bbox-layout` output and source texts;
//! `corpus run`/`report` and `corpus compare` (`corpus/mod.rs`, `corpus/report.rs`) call
//! [`first_divergence`] and [`locate_source`].
//!
//! * **Drift** ([`drift_series`]): for every reference page, a probe of [`PROBE`] words
//!   that occurs exactly once in both documents is taken at the page's start and at its
//!   end and looked up in folio's word stream. The drift is folio's page minus the
//!   reference page of the probe, plus the difference of the probe's height on the page
//!   as a fraction of the page (so spacing creep shows before it crosses a page break).
//!   Running heads and other repeated text never serve as probes.
//! * **Pattern** ([`classify`]): a step of at least [`JUMP_PAGES`] between consecutive
//!   probe pages is a *jump* (a cause on that page: a lost or added block, a float, a
//!   forced break); a step that is undone within [`TRANSIENT_PAGES`] probe pages is
//!   *transient* (a probe matched inside a deferred float) and ignored; drift that grows
//!   in small steps is *creep* (spacing: leading, skips, list or heading spacing).
//! * **First divergence** ([`first_divergence`]): the first reference page whose start or
//!   end probe has a non-zero page drift (that persists to the next probe page), and on
//!   it the first text line whose words are not on the matching folio page, or whose
//!   baseline is off by more than one line pitch; with both line texts. A document
//!   without page drift reports its first such line anywhere, if any.
//! * **Source** ([`locate_source`]): the source `file:line` with the longest run of the
//!   reference line's words (TeX commands and comments stripped). folio has no source
//!   map in its PDF output yet, so this is a word search.
//!
//! Does not own: text similarity and line counts (`metrics.rs`), the visual flags
//! (`vdiff.rs`).

use std::collections::HashMap;
use std::fmt::Write as _;

use serde_json::{json, Value};

/// Bumped when the measurement changes: `report` recomputes older results.
pub const VERSION: u64 = 2;
/// Words per probe.
pub const PROBE: usize = 5;
/// A drift step of at least this many pages between consecutive probe pages is a jump.
pub const JUMP_PAGES: f64 = 0.25;
/// A jump undone within this many probe pages is a probe artifact, not a cause.
pub const TRANSIENT_PAGES: usize = 3;
/// Total small-step drift of at least this many pages is creep.
pub const CREEP_PAGES: f64 = 0.3;
/// A line counts for the divergence when it has at least this many words of three or
/// more letters (display math and page numbers extract differently and say little).
const MIN_LINE_WORDS: usize = 3;

/// One text line of a page, in reading order (two-column documents: spanning lines,
/// then the left column, then the right one).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Top and bottom (baseline side) of the line, pt from the page top.
    pub top: f64,
    pub bottom: f64,
    pub x: f64,
    /// 0 spanning / single column, 1 left, 2 right.
    pub col: u8,
    /// The words as extracted (entities decoded).
    pub text: String,
}

/// One page: its height and lines.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub height: f64,
    pub lines: Vec<Line>,
}

fn attr(tag: &str, name: &str) -> Option<f64> {
    let k = format!(" {name}=\"");
    let s = tag.find(&k)? + k.len();
    let e = tag[s..].find('"')? + s;
    tag[s..e].parse().ok()
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The pages of `pdftotext -bbox-layout` output, lines in reading order. The document
/// is read as two-column when at least a quarter of its lines start right of the middle
/// (the rule of `corpus::column_text`).
pub fn parse_pages(xml: &str) -> Vec<Page> {
    let (mut right, mut all) = (0usize, 0usize);
    let mut pages = Vec::new();
    for page in xml
        .split("<page")
        .skip(1)
        .filter(|p| p.starts_with([' ', '>', '\n']))
    {
        let (ptag, body) = page.split_once('>').unwrap_or((page, ""));
        let ptag = format!(" {ptag}");
        let body = body.split("</page>").next().unwrap_or("");
        let width = attr(&ptag, "width").unwrap_or(612.0);
        let height = attr(&ptag, "height").unwrap_or(792.0);
        let mid = width / 2.0;
        let slack = mid * 0.05;
        let mut lines = Vec::new();
        for line in body.split("<line ").skip(1) {
            let (tag, rest) = line.split_once('>').unwrap_or((line, ""));
            let tag = format!(" {tag}");
            let words: Vec<String> = rest
                .split("</line>")
                .next()
                .unwrap_or("")
                .split("<word ")
                .skip(1)
                .filter_map(|w| Some(decode(w.split_once('>')?.1.split("</word>").next()?.trim())))
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                continue;
            }
            let (x0, x1) = (
                attr(&tag, "xMin").unwrap_or(0.0),
                attr(&tag, "xMax").unwrap_or(0.0),
            );
            let col = if x0 < mid - slack && x1 > mid + slack {
                0
            } else if x0 >= mid - slack {
                right += 1;
                2
            } else {
                1
            };
            all += 1;
            lines.push(Line {
                top: attr(&tag, "yMin").unwrap_or(0.0),
                bottom: attr(&tag, "yMax").unwrap_or(0.0),
                x: x0,
                col,
                text: words.join(" "),
            });
        }
        pages.push(Page { height, lines });
    }
    let two_col = all > 0 && right * 4 >= all;
    for p in &mut pages {
        if !two_col {
            for l in &mut p.lines {
                l.col = 0;
            }
        }
        p.lines.sort_by(|a, b| {
            (a.col, a.top, a.x)
                .partial_cmp(&(b.col, b.top, b.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    pages
}

/// The words of a text, normalised for matching: ligatures expanded, lower case, only
/// alphanumeric characters kept; empty words dropped.
pub fn norm_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            let mut s = String::new();
            for c in w.chars() {
                match c {
                    '\u{fb00}' => s.push_str("ff"),
                    '\u{fb01}' => s.push_str("fi"),
                    '\u{fb02}' => s.push_str("fl"),
                    '\u{fb03}' => s.push_str("ffi"),
                    '\u{fb04}' => s.push_str("ffl"),
                    c if c.is_alphanumeric() => s.extend(c.to_lowercase()),
                    _ => {}
                }
            }
            s
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// One word of a document's stream and where it is.
#[derive(Debug, Clone, PartialEq)]
struct Word {
    page: usize,
    line: usize,
    w: String,
}

/// The document as one word stream; a word hyphenated at a line end is joined with the
/// first word of the next line (and placed at its first part).
fn stream(pages: &[Page]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut hyphen = false;
    for (pi, p) in pages.iter().enumerate() {
        for (li, l) in p.lines.iter().enumerate() {
            let raw: Vec<&str> = l.text.split_whitespace().collect();
            for (k, r) in raw.iter().enumerate() {
                let n = norm_words(r);
                let Some(w) = n.into_iter().next() else {
                    continue;
                };
                if k == 0 && hyphen && r.chars().next().is_some_and(char::is_lowercase) {
                    if let Some(last) = out.last_mut() {
                        last.w.push_str(&w);
                        continue;
                    }
                }
                out.push(Word {
                    page: pi,
                    line: li,
                    w,
                });
            }
            hyphen = raw.last().is_some_and(|w| w.len() > 1 && w.ends_with('-'));
        }
    }
    out
}

/// Where one probe sits: page (0-based), line on it, and its height as a page fraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct At {
    pub page: usize,
    pub line: usize,
    pub frac: f64,
}

/// The drift of one reference page: where its first and last probes are in folio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageDrift {
    /// 0-based reference page.
    pub page: usize,
    /// (reference position, folio position) of the start and end probes.
    pub first: Option<(At, At)>,
    pub last: Option<(At, At)>,
}

impl PageDrift {
    /// Integer page drift of the start / end probe.
    pub fn first_pages(&self) -> Option<i64> {
        self.first.map(|(r, c)| c.page as i64 - r.page as i64)
    }
    pub fn last_pages(&self) -> Option<i64> {
        self.last.map(|(r, c)| c.page as i64 - r.page as i64)
    }
    /// Fractional drift of the start probe (pages).
    pub fn first_frac(&self) -> Option<f64> {
        self.first
            .map(|(r, c)| (c.page as f64 + c.frac) - (r.page as f64 + r.frac))
    }
}

fn at(pages: &[Page], w: &Word) -> At {
    let p = &pages[w.page];
    let top = p.lines.get(w.line).map_or(0.0, |l| l.top);
    At {
        page: w.page,
        line: w.line,
        frac: if p.height > 0.0 { top / p.height } else { 0.0 },
    }
}

/// The drift of every reference page (see the module docs).
pub fn drift_series(r: &[Page], c: &[Page]) -> Vec<PageDrift> {
    let (rw, cw) = (stream(r), stream(c));
    let gram = |ws: &[Word], i: usize| -> Option<String> {
        (i + PROBE <= ws.len()).then(|| {
            ws[i..i + PROBE]
                .iter()
                .map(|w| w.w.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
    };
    let mut rc: HashMap<String, usize> = HashMap::new();
    for i in 0..rw.len() {
        if let Some(g) = gram(&rw, i) {
            *rc.entry(g).or_default() += 1;
        }
    }
    // folio grams: count and the (single) position
    let mut cc: HashMap<String, (usize, usize)> = HashMap::new();
    for i in 0..cw.len() {
        if let Some(g) = gram(&cw, i) {
            let e = cc.entry(g).or_insert((0, i));
            e.0 += 1;
        }
    }
    let unique = |i: usize| -> Option<usize> {
        let g = gram(&rw, i)?;
        (rc.get(&g) == Some(&1))
            .then(|| cc.get(&g).filter(|e| e.0 == 1).map(|e| e.1))
            .flatten()
    };
    let mut out: Vec<PageDrift> = (0..r.len())
        .map(|page| PageDrift {
            page,
            first: None,
            last: None,
        })
        .collect();
    // word index range of every reference page
    let mut ranges: Vec<(usize, usize)> = vec![(usize::MAX, 0); r.len()];
    for (i, w) in rw.iter().enumerate() {
        let e = &mut ranges[w.page];
        e.0 = e.0.min(i);
        e.1 = e.1.max(i + 1);
    }
    for (p, &(a, b)) in ranges.iter().enumerate() {
        if a >= b {
            continue;
        }
        if let Some((i, j)) = (a..b).find_map(|i| unique(i).map(|j| (i, j))) {
            out[p].first = Some((at(r, &rw[i]), at(c, &cw[j])));
        }
        // the last probe ends on this page
        if let Some((i, j)) = (a..b)
            .rev()
            .filter(|&e| e + 1 >= PROBE)
            .map(|e| e + 1 - PROBE)
            .filter(|&s| s >= a)
            .find_map(|s| unique(s).map(|j| (s + PROBE - 1, j + PROBE - 1)))
        {
            if j < cw.len() {
                out[p].last = Some((at(r, &rw[i]), at(c, &cw[j])));
            }
        }
    }
    out
}

/// The drift pattern of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// No drift worth naming.
    Aligned,
    /// A step at a reference page (1-based) of this many pages; `more` jumps follow;
    /// `creep` pages of small-step drift come on top.
    Jump {
        page: usize,
        by: f64,
        more: usize,
        creep: f64,
    },
    /// Small steps adding up to `by` pages from page `from` to page `to` (1-based).
    Creep { from: usize, to: usize, by: f64 },
}

impl Pattern {
    /// One line for humans.
    pub fn describe(&self) -> String {
        match self {
            Pattern::Aligned => "aligned (no drift)".into(),
            Pattern::Jump {
                page,
                by,
                more,
                creep,
            } => {
                let mut s = format!("jump at p{page} ({by:+.2} pages): a cause on that page");
                if *more > 0 {
                    let _ = write!(s, ", {more} more jump(s) later");
                }
                if creep.abs() >= CREEP_PAGES {
                    let _ = write!(s, ", plus creep {creep:+.2} pages (spacing)");
                }
                s
            }
            Pattern::Creep { from, to, by } => format!(
                "creep {by:+.2} pages over p{from}–p{to} ({:+.1}% of a page per page): spacing",
                100.0 * by / (to.saturating_sub(*from).max(1) as f64)
            ),
        }
    }
    pub fn to_json(&self) -> Value {
        match self {
            Pattern::Aligned => json!({"kind": "aligned"}),
            Pattern::Jump {
                page,
                by,
                more,
                creep,
            } => json!({"kind": "jump", "page": page, "by": by, "more": more, "creep": creep}),
            Pattern::Creep { from, to, by } => {
                json!({"kind": "creep", "from": from, "to": to, "by": by})
            }
        }
    }
}

/// Classify the start-probe drift of a document (see the module docs).
pub fn classify(series: &[PageDrift]) -> Pattern {
    let pts: Vec<(usize, f64)> = series
        .iter()
        .filter_map(|d| d.first_frac().map(|f| (d.page, f)))
        .collect();
    if pts.len() < 2 {
        return Pattern::Aligned;
    }
    let steps: Vec<(usize, f64)> = pts.windows(2).map(|w| (w[1].0, w[1].1 - w[0].1)).collect();
    let mut ignore = vec![false; steps.len()];
    for i in 0..steps.len() {
        if ignore[i] || steps[i].1.abs() < JUMP_PAGES {
            continue;
        }
        // undone within a few probe pages: transient
        let mut acc = steps[i].1;
        for k in i + 1..(i + 1 + TRANSIENT_PAGES).min(steps.len()) {
            acc += steps[k].1;
            if acc.abs() < JUMP_PAGES / 2.0 && steps[k].1.abs() >= JUMP_PAGES {
                for x in &mut ignore[i..=k] {
                    *x = true;
                }
                break;
            }
        }
    }
    let jumps: Vec<(usize, f64)> = steps
        .iter()
        .zip(&ignore)
        .filter(|(s, ig)| !**ig && s.1.abs() >= JUMP_PAGES)
        .map(|(s, _)| *s)
        .collect();
    let creep: f64 = steps
        .iter()
        .zip(&ignore)
        .filter(|(s, ig)| !**ig && s.1.abs() < JUMP_PAGES)
        .map(|(s, _)| s.1)
        .sum();
    if let Some(&(page, by)) = jumps.first() {
        return Pattern::Jump {
            page: page + 1,
            by,
            more: jumps.len() - 1,
            creep,
        };
    }
    if creep.abs() >= CREEP_PAGES {
        // from the last page with |drift| below a tenth of a page
        let from = pts
            .iter()
            .rev()
            .find(|p| p.1.abs() < 0.1)
            .map_or(pts[0].0, |p| p.0);
        return Pattern::Creep {
            from: from + 1,
            to: pts[pts.len() - 1].0 + 1,
            by: creep,
        };
    }
    Pattern::Aligned
}

/// Where folio first departs from the reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Divergence {
    /// 1-based reference page and the folio page compared with it.
    pub ref_page: usize,
    pub folio_page: usize,
    /// The first reference page (1-based) whose start or end probe has a page drift,
    /// and that drift.
    pub drift_page: Option<usize>,
    pub drift: i64,
    /// `moved` (the line's words are not on the folio page: a break moved, text lost or
    /// added), `baseline` (more than one line pitch off) or `page` (only the page
    /// drift is known).
    pub kind: &'static str,
    /// Baseline difference folio − reference, pt (for `baseline`).
    pub dy: Option<f64>,
    pub ref_line: Option<String>,
    pub folio_line: Option<String>,
    pub pattern: Pattern,
}

impl Divergence {
    pub fn to_json(&self) -> Value {
        json!({
            "ref_page": self.ref_page, "folio_page": self.folio_page,
            "drift_page": self.drift_page, "drift": self.drift,
            "kind": self.kind, "dy": self.dy,
            "ref_line": self.ref_line, "folio_line": self.folio_line,
            "pattern": self.pattern.to_json(), "pattern_text": self.pattern.describe(),
        })
    }
}

fn content_words(text: &str) -> Vec<String> {
    norm_words(text)
        .into_iter()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 3)
        .collect()
}

fn overlap(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() {
        return 0.0;
    }
    let mut pool: Vec<&String> = b.iter().collect();
    let mut hit = 0;
    for w in a {
        if let Some(k) = pool.iter().position(|x| *x == w) {
            pool.swap_remove(k);
            hit += 1;
        }
    }
    f64::from(hit) / a.len() as f64
}

/// Median distance between consecutive line bottoms in one column of a page (pt).
fn pitch(p: &Page) -> f64 {
    let mut d: Vec<f64> = p
        .lines
        .windows(2)
        .filter(|w| w[0].col == w[1].col)
        .map(|w| w[1].bottom - w[0].bottom)
        .filter(|d| *d > 4.0 && *d < 40.0)
        .collect();
    if d.is_empty() {
        return 12.0;
    }
    d.sort_by(f64::total_cmp);
    d[d.len() / 2]
}

/// The first line of reference page `rp` that is not where it should be on folio page
/// `cp`: (line index, kind, dy, folio line text).
fn page_line_divergence(
    r: &Page,
    c: &Page,
) -> Option<(usize, &'static str, Option<f64>, Option<String>)> {
    let tol = pitch(r).max(8.0) * 1.05;
    let cwords: Vec<Vec<String>> = c.lines.iter().map(|l| content_words(&l.text)).collect();
    let page_words: Vec<String> = cwords.iter().flatten().cloned().collect();
    let mut last = 0usize;
    for (i, l) in r.lines.iter().enumerate() {
        let w = content_words(&l.text);
        if w.len() < MIN_LINE_WORDS {
            continue;
        }
        let best = cwords
            .iter()
            .enumerate()
            .skip(last.saturating_sub(3))
            .map(|(j, cw)| (j, overlap(&w, cw)))
            .fold(None::<(usize, f64)>, |a, b| match a {
                Some(a) if a.1 >= b.1 => Some(a),
                _ => Some(b),
            });
        if let Some((j, _)) = best.filter(|b| b.1 >= 0.5) {
            last = j;
            let dy = c.lines[j].bottom - l.bottom;
            if dy.abs() > tol {
                return Some((i, "baseline", Some(dy), Some(c.lines[j].text.clone())));
            }
            continue;
        }
        if overlap(&w, &page_words) >= 0.8 {
            continue; // reflowed: same words, other line breaks
        }
        // on a neighbouring folio page, or nowhere: either way not here
        let next = c.lines.get(last + 1).or(c.lines.last());
        return Some((i, "moved", None, next.map(|l| l.text.clone())));
    }
    None
}

/// The first divergence of folio's pages `c` from the reference pages `r` (see the
/// module docs); `None` when the pages agree (no page drift and no line off by more
/// than a line).
pub fn first_divergence(r: &[Page], c: &[Page]) -> Option<Divergence> {
    let series = drift_series(r, c);
    let pattern = classify(&series);
    // first page with a page drift at its start or end that persists to the next probe
    let drifting = |d: &PageDrift| {
        d.first_pages().is_some_and(|x| x != 0) || d.last_pages().is_some_and(|x| x != 0)
    };
    let probed: Vec<&PageDrift> = series
        .iter()
        .filter(|d| d.first.is_some() || d.last.is_some())
        .collect();
    let drift_at = probed
        .iter()
        .enumerate()
        .find(|(k, d)| drifting(d) && probed.get(k + 1).is_none_or(|n| drifting(n)))
        .or_else(|| probed.iter().enumerate().find(|(_, d)| drifting(d)))
        .map(|(_, d)| **d);
    // the line on the drift page; without a page drift, the first line off anywhere
    let (from, to) = drift_at.map_or((0, r.len()), |d| (d.page, d.page + 1));
    for d in &series[from..to] {
        let p = d.page;
        let cp = d
            .first
            .map(|(_, c)| c.page)
            .or(d.last.map(|(_, c)| c.page))
            .unwrap_or(p);
        let Some(cpage) = c.get(cp) else { continue };
        if let Some((li, kind, dy, fl)) = page_line_divergence(&r[p], cpage) {
            return Some(Divergence {
                ref_page: p + 1,
                folio_page: cp + 1,
                drift_page: drift_at.map(|d| d.page + 1),
                drift: drift_at.map_or(0, |d| {
                    d.first_pages()
                        .filter(|x| *x != 0)
                        .or(d.last_pages())
                        .unwrap_or(0)
                }),
                kind,
                dy,
                ref_line: Some(r[p].lines[li].text.clone()),
                folio_line: fl,
                pattern,
            });
        }
    }
    let d = drift_at?;
    let cp = d
        .first
        .map(|(_, c)| c.page)
        .or(d.last.map(|(_, c)| c.page))
        .unwrap_or(d.page);
    Some(Divergence {
        ref_page: d.page + 1,
        folio_page: cp + 1,
        drift_page: Some(d.page + 1),
        drift: d
            .first_pages()
            .filter(|x| *x != 0)
            .or(d.last_pages())
            .unwrap_or(0),
        kind: "page",
        dy: None,
        ref_line: None,
        folio_line: None,
        pattern,
    })
}

/// Words of a source line with comments and control sequences removed.
fn source_words(line: &str) -> Vec<String> {
    let mut s = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '%' => break,
            '\\' => {
                if chars
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == '@')
                {
                    while chars
                        .peek()
                        .is_some_and(|c| c.is_ascii_alphabetic() || *c == '@')
                    {
                        chars.next();
                    }
                } else {
                    chars.next();
                }
                s.push(' ');
            }
            c if c.is_alphanumeric() => s.push(c),
            _ => s.push(' '),
        }
    }
    norm_words(&s)
}

/// A source location found for a reference line.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceHit {
    pub file: String,
    pub line: usize,
    /// Consecutive words of the reference line matched there.
    pub words: usize,
}

/// The source `file:line` (1-based) where the longest run (at least three words, or the
/// whole line when shorter) of the words of `text` starts, over `sources` = (name,
/// contents). Runs may cross source lines (a paragraph's text spans several).
pub fn locate_source(text: &str, sources: &[(String, String)]) -> Option<SourceHit> {
    let want = norm_words(text);
    if want.is_empty() {
        return None;
    }
    let min = want.len().min(3);
    let mut best: Option<SourceHit> = None;
    for (name, body) in sources {
        let mut ws: Vec<(usize, String)> = Vec::new();
        for (ln, l) in body.lines().enumerate() {
            ws.extend(source_words(l).into_iter().map(|w| (ln + 1, w)));
        }
        let mut idx: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, (_, w)) in ws.iter().enumerate() {
            idx.entry(w.as_str()).or_default().push(i);
        }
        for s in 0..want.len() {
            if best.as_ref().is_some_and(|b| b.words >= want.len() - s) {
                break;
            }
            let Some(starts) = idx.get(want[s].as_str()) else {
                continue;
            };
            for &p in starts {
                let mut n = 0;
                while s + n < want.len() && p + n < ws.len() && ws[p + n].1 == want[s + n] {
                    n += 1;
                }
                if n >= min && best.as_ref().is_none_or(|b| n > b.words) {
                    best = Some(SourceHit {
                        file: name.clone(),
                        line: ws[p].0,
                        words: n,
                    });
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(lines: &[(f64, &str)]) -> Page {
        Page {
            height: 800.0,
            lines: lines
                .iter()
                .map(|(y, t)| Line {
                    top: *y - 8.0,
                    bottom: *y,
                    x: 72.0,
                    col: 0,
                    text: (*t).to_string(),
                })
                .collect(),
        }
    }

    /// `n` distinct lines of filler starting at `first`, 12 pt apart from `y0`.
    fn body(first: usize, n: usize, y0: f64) -> Vec<(f64, String)> {
        (first..first + n)
            .map(|i| {
                (
                    y0 + 12.0 * (i - first) as f64,
                    format!("alpha{i} bravo{i} charlie{i} delta{i} echo{i} foxtrot{i}"),
                )
            })
            .collect()
    }

    fn pages_of(spec: &[Vec<(f64, String)>]) -> Vec<Page> {
        spec.iter()
            .map(|p| {
                let v: Vec<(f64, &str)> = p.iter().map(|(y, t)| (*y, t.as_str())).collect();
                page(&v)
            })
            .collect()
    }

    // SPEC §9.2: the measurement aid parses pdftotext -bbox-layout pages in reading order.
    #[test]
    fn s9_2_parse_pages_reads_columns_in_order() {
        let line = |x0: f64, x1: f64, y: f64, w: &str| {
            format!(
                "<line xMin=\"{x0}\" yMin=\"{y}\" xMax=\"{x1}\" yMax=\"{}\"><word xMin=\"{x0}\">{w}</word></line>",
                y + 10.0
            )
        };
        let xml = format!(
            "<page width=\"600\" height=\"800\">{}{}{}</page>",
            line(320.0, 560.0, 100.0, "right&amp;"),
            line(40.0, 280.0, 120.0, "left2"),
            line(40.0, 280.0, 100.0, "left1"),
        );
        let p = parse_pages(&xml);
        let t: Vec<&str> = p[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(t, ["left1", "left2", "right&"]);
        assert!((p[0].height - 800.0).abs() < 1e-9);
        assert!((p[0].lines[0].bottom - 110.0).abs() < 1e-9);
    }

    #[test]
    fn s9_2_norm_words_and_hyphen_join() {
        assert_eq!(
            norm_words("Ef\u{fb01}cient, (x) TeX."),
            ["efficient", "x", "tex"]
        );
        let p = page(&[(100.0, "a hyphen-"), (112.0, "ated word")]);
        let s = stream(&[p]);
        let w: Vec<&str> = s.iter().map(|w| w.w.as_str()).collect();
        assert_eq!(w, ["a", "hyphenated", "word"]);
    }

    #[test]
    fn s9_2_identical_documents_do_not_diverge() {
        let r = pages_of(&[body(0, 40, 100.0), body(40, 40, 100.0)]);
        assert_eq!(first_divergence(&r, &r), None);
        assert_eq!(classify(&drift_series(&r, &r)), Pattern::Aligned);
    }

    #[test]
    fn s9_2_lost_block_is_a_jump_and_the_first_moved_line() {
        // reference: 3 pages of 40 lines; folio: page 2 holds 20 lines of an extra block
        // after line 50, so everything after it moves by half a page.
        let r = pages_of(&[body(0, 40, 100.0), body(40, 40, 100.0), body(80, 40, 100.0)]);
        let mut p2 = body(40, 10, 100.0);
        p2.extend((0..20).map(|i| {
            (
                220.0 + 12.0 * f64::from(i),
                format!("extra{i} block{i} words{i}"),
            )
        }));
        p2.extend(body(50, 10, 460.0));
        let c = pages_of(&[
            body(0, 40, 100.0),
            p2,
            body(60, 40, 100.0),
            body(100, 20, 100.0),
        ]);
        let d = first_divergence(&r, &c).expect("diverges");
        assert_eq!(d.ref_page, 2);
        assert_eq!(d.kind, "baseline");
        assert!(d
            .ref_line
            .as_deref()
            .is_some_and(|l| l.starts_with("alpha50 ")));
        assert!(d.dy.is_some_and(|y| y > 200.0));
        assert!(
            matches!(d.pattern, Pattern::Jump { page: 3, .. }),
            "{:?}",
            d.pattern
        );
    }

    #[test]
    fn s9_2_spacing_creep_is_classified_as_creep() {
        // folio's lines are 13 pt apart instead of 12: the drift grows on every page
        let r = pages_of(&(0..8).map(|k| body(40 * k, 40, 100.0)).collect::<Vec<_>>());
        let mut c = Vec::new();
        let mut i = 0;
        while i < 320 {
            let n = 37.min(320 - i);
            c.push(
                (0..n)
                    .map(|k| {
                        let j = i + k;
                        (
                            100.0 + 13.0 * f64::from(k),
                            format!("alpha{j} bravo{j} charlie{j} delta{j} echo{j} foxtrot{j}"),
                        )
                    })
                    .collect::<Vec<_>>(),
            );
            i += n;
        }
        let c = pages_of(&c);
        let pat = classify(&drift_series(&r, &c));
        assert!(
            matches!(pat, Pattern::Creep { by, .. } if by > 0.3),
            "{pat:?}"
        );
        let d = first_divergence(&r, &c).expect("diverges");
        assert_eq!(d.ref_page, 1);
        assert_eq!(d.kind, "baseline");
    }

    #[test]
    fn s9_2_transient_jumps_are_ignored() {
        let mk = |page: usize, f: f64| PageDrift {
            page,
            first: Some((
                At {
                    page,
                    line: 0,
                    frac: 0.1,
                },
                At {
                    page: page + f.floor() as usize,
                    line: 0,
                    frac: 0.1 + f.fract(),
                },
            )),
            last: None,
        };
        let s = vec![mk(0, 0.0), mk(1, 0.0), mk(2, 1.0), mk(3, 0.0), mk(4, 0.0)];
        assert_eq!(classify(&s), Pattern::Aligned);
        let s = vec![
            mk(0, 0.0),
            mk(1, 0.0),
            mk(2, 1.0),
            mk(3, 1.0),
            mk(4, 1.0),
            mk(5, 1.0),
            mk(6, 1.0),
        ];
        assert!(matches!(classify(&s), Pattern::Jump { page: 3, .. }));
    }

    #[test]
    fn s9_2_locate_source_finds_the_longest_run() {
        let src = vec![
            (
                "a.tex".to_string(),
                "\\section{Intro}\nWe show that % comment\nthe \\emph{main} result holds.\n"
                    .to_string(),
            ),
            ("b.tex".to_string(), "the main thing\n".to_string()),
        ];
        let hit = locate_source("We show that the main result holds.", &src).expect("hit");
        assert_eq!((hit.file.as_str(), hit.line, hit.words), ("a.tex", 2, 7));
        assert_eq!(locate_source("nothing here at all", &src), None);
    }
}
