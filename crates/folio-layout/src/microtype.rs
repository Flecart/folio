//! pdfTeX's character protrusion and font expansion (SPEC §6.2), the two features
//! microtype switches on for pdfTeX (`\pdfprotrudechars=2`, `\pdfadjustspacing=2`).
//!
//! Port citations are to pdftex.web 1.40.25 (TeX Live 2023): `char_stretch`,
//! `char_shrink`, `kern_stretch`, `kern_shrink`, `do_subst_font`, `char_pw`,
//! `find_protchar_left`/`right`, `total_pw`, `fix_expand_value`, `divide_scaled`.
//!
//! Licence: GPL-2.0-or-later, not folio's MIT OR Apache-2.0: this file follows
//! pdftex.web (NOTICE.md, ADR-0003).

use crate::font::{FontId, FontStore};
use crate::node::{GlueKind, KernKind, Node};

/// The protrusion and expansion settings of one font (what `\lpcode`, `\rpcode`,
/// `\efcode` and `\pdffontexpand` set).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontMt {
    /// `\pdffontexpand` stretch limit in thousandths (0: no expansion).
    pub stretch: i32,
    /// Shrink limit in thousandths.
    pub shrink: i32,
    /// Expansion step.
    pub step: i32,
    /// `\lpcode` per character (thousandths of an em), 256 entries.
    pub lp: Vec<i16>,
    /// `\rpcode` per character.
    pub rp: Vec<i16>,
}

impl FontMt {
    /// The left (`side == 0`) or right protrusion code of `c`.
    pub fn code(&self, c: u16, side: u8) -> i32 {
        let t = if side == 0 { &self.lp } else { &self.rp };
        t.get(usize::from(c)).map_or(0, |&v| i32::from(v))
    }
}

#[allow(clippy::many_single_char_names)] // keep: x, n, d as in tex.web
/// TeX's `round_xn_over_d` (pdftex.web §: `x * n / d` rounded, with half up).
pub fn round_xn_over_d(x: i32, n: i32, d: i32) -> i32 {
    if d == 0 {
        return 0;
    }
    let v = i64::from(x.unsigned_abs()) * i64::from(n);
    let d = i64::from(d);
    let mut q = v / d;
    if 2 * (v % d) >= d {
        q += 1;
    }
    let q = q.clamp(0, i64::from(i32::MAX)) as i32;
    if x >= 0 {
        q
    } else {
        -q
    }
}

/// pdfTeX's `divide_scaled(s, m, dd)`: `s / m` with `dd` decimal digits, rounded.
pub fn divide_scaled(s: i32, m: i32, dd: u32) -> i32 {
    if m == 0 {
        return 0;
    }
    let sign = if (s < 0) == (m < 0) { 1 } else { -1 };
    let (s, m) = (i64::from(s.unsigned_abs()), i64::from(m.unsigned_abs()));
    let mut q = s / m;
    let mut r = s % m;
    for _ in 0..dd {
        q = 10 * q + (10 * r) / m;
        r = (10 * r) % m;
    }
    if 2 * r >= m {
        q += 1;
    }
    (sign * q).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// pdfTeX's `ext_xn_over_d` (utils.c): `x * n / d` in double precision, rounded.
fn ext_xn_over_d(x: i32, n: i32, d: i32) -> i32 {
    let mut r = f64::from(x) * f64::from(n) / f64::from(d);
    if r > f64::EPSILON {
        r += 0.5;
    } else {
        r -= 0.5;
    }
    r as i32
}

/// The expansion settings of `f`, if it is expandable.
fn ex(fonts: &FontStore, f: FontId) -> Option<&FontMt> {
    let font = fonts.get(f);
    let base = font.expand_of.map_or(font, |b| fonts.get(b));
    base.mt
        .as_deref()
        .filter(|m| m.step > 0 && (m.stretch > 0 || m.shrink > 0))
}

/// `char_stretch`/`char_shrink` (`stretch`: the former): the width the character
/// gains (loses) in the font expanded to its limit (`\efcode` is 1000).
pub fn char_ex(fonts: &FontStore, f: FontId, w: i32, stretch: bool) -> i32 {
    let Some(m) = ex(fonts, f) else { return 0 };
    let lim = if stretch { m.stretch } else { -m.shrink };
    if lim == 0 {
        return 0;
    }
    let dw = (round_xn_over_d(w, 1000 + lim, 1000) - w).abs();
    dw.max(0)
}

/// The glyph of a char-like node (a glyph or a ligature).
fn glyph_of(n: &Node) -> Option<(FontId, u16, i32)> {
    match n {
        Node::Glyph(g) => Some((g.font, g.ch, g.width.0)),
        Node::Ligature(l) => Some((l.glyph.font, l.glyph.ch, l.glyph.width.0)),
        _ => None,
    }
}

#[allow(clippy::many_single_char_names)]
/// Font stretch and shrink of node `i` of `list` (characters, and font kerns between
/// two characters of one expandable font: `kern_stretch`/`kern_shrink`).
pub fn node_ex(fonts: &FontStore, list: &[Node], i: usize) -> (i64, i64) {
    match &list[i] {
        Node::Glyph(_) | Node::Ligature(_) => {
            let Some((f, _, w)) = glyph_of(&list[i]) else {
                return (0, 0);
            };
            (
                i64::from(char_ex(fonts, f, w, true)),
                i64::from(char_ex(fonts, f, w, false)),
            )
        }
        Node::Kern(k) if k.kind == KernKind::Font => {
            let (Some(l), Some(r)) = (
                i.checked_sub(1).and_then(|j| glyph_of(&list[j])),
                list.get(i + 1).and_then(glyph_of),
            ) else {
                return (0, 0);
            };
            kern_ex(fonts, l.0, r.0, k.width.0)
        }
        // keep: the replacement text of a discretionary is part of the line unless it breaks
        // there (pdfTeX's `line_break` adds the stretch of the `replace_count` nodes)
        Node::Disc(d) => list_ex(fonts, &d.replace),
        _ => (0, 0),
    }
}

/// The font stretch and shrink of every node of a paragraph or line, in pdfTeX's
/// order: a discretionary's replacement text follows it in the list (TeX keeps it
/// there, `replace_count`), so it counts with the discretionary, and a font kern counts
/// only between two characters that are its immediate neighbours in that order (a kern
/// at the end of a replacement text sees the character after the discretionary).
pub fn flat_ex(fonts: &FontStore, list: &[Node]) -> Vec<(i64, i64)> {
    let mut flat: Vec<(&Node, usize)> = Vec::with_capacity(list.len());
    for (i, n) in list.iter().enumerate() {
        flat.push((n, i));
        if let Node::Disc(d) = n {
            flat.extend(d.replace.iter().map(|r| (r, i)));
        }
    }
    let mut out = vec![(0i64, 0i64); list.len()];
    for k in 0..flat.len() {
        let (n, owner) = flat[k];
        let (s, h) = match n {
            Node::Glyph(_) | Node::Ligature(_) => {
                let Some((f, _, w)) = glyph_of(n) else {
                    continue;
                };
                (
                    i64::from(char_ex(fonts, f, w, true)),
                    i64::from(char_ex(fonts, f, w, false)),
                )
            }
            Node::Kern(kn) if kn.kind == KernKind::Font => {
                let (Some(l), Some(r)) = (
                    k.checked_sub(1).and_then(|j| glyph_of(flat[j].0)),
                    flat.get(k + 1).and_then(|x| glyph_of(x.0)),
                ) else {
                    continue;
                };
                kern_ex(fonts, l.0, r.0, kn.width.0)
            }
            _ => continue,
        };
        out[owner].0 += s;
        out[owner].1 += h;
    }
    out
}

/// `kern_stretch`/`kern_shrink` of a font kern of width `w` between characters of
/// fonts `lf` and `rf`.
fn kern_ex(fonts: &FontStore, lf: FontId, rf: FontId, w: i32) -> (i64, i64) {
    if lf != rf {
        return (0, 0);
    }
    let Some(m) = ex(fonts, lf) else {
        return (0, 0);
    };
    // keep: signed: a negative kern gets more negative in the stretched font
    // (`kern_stretch` = kern in the stretched font − width, `kern_shrink`
    // = width − kern in the shrunk font)
    let s = if m.stretch > 0 {
        round_xn_over_d(w, 1000 + m.stretch, 1000) - w
    } else {
        0
    };
    let h = if m.shrink > 0 {
        w - round_xn_over_d(w, 1000 - m.shrink, 1000)
    } else {
        0
    };
    (i64::from(s), i64::from(h))
}

/// The font stretch and shrink of a whole list (a discretionary's pre-, post- or
/// replacement text).
pub fn list_ex(fonts: &FontStore, list: &[Node]) -> (i64, i64) {
    (0..list.len()).fold((0, 0), |(s, h), k| {
        let (a, b) = node_ex(fonts, list, k);
        (s + a, h + b)
    })
}

/// `char_pw`: the protrusion of a char-like node on `side` (0 left, 1 right), in sp.
pub fn char_pw(fonts: &FontStore, n: Option<&Node>, side: u8) -> i32 {
    let Some((f, c, _)) = n.and_then(glyph_of) else {
        return 0;
    };
    let font = fonts.get(f);
    let base = font.expand_of.map_or(font, |b| fonts.get(b));
    let Some(m) = base.mt.as_deref() else {
        return 0;
    };
    let code = m.code(c, side);
    if code == 0 {
        return 0;
    }
    round_xn_over_d(font.quad().0, code, 1000)
}

/// Nodes `find_protchar_left`/`right` skip: inserts, marks, adjusts, penalties,
/// whatsits, empty discretionaries, zero math, zero or font kerns, zero glue and
/// empty boxes.
fn skippable(n: &Node) -> bool {
    match n {
        Node::Insert(_) | Node::Mark(_) | Node::Penalty(_) | Node::Whatsit(_) => true,
        Node::Disc(d) => d.pre.is_empty() && d.post.is_empty() && d.replace.is_empty(),
        Node::Math(m) => m.width.0 == 0,
        Node::Kern(k) => k.width.0 == 0 || k.kind == KernKind::Font,
        // keep: TeX's `zero_glue` itself (a parameter never set, like `\leftskip`); an
        // `\hskip0pt` is a glue of its own and stops the search
        Node::Glue(g) => {
            g.spec.is_zero()
                && matches!(
                    g.kind,
                    GlueKind::LeftSkip | GlueKind::RightSkip | GlueKind::ParFillSkip
                )
        }
        Node::HList(b) => b.width.0 == 0 && b.height.0 == 0 && b.depth.0 == 0 && b.list.is_empty(),
        _ => false,
    }
}

/// The first protrusion candidate of `nodes` from the left (`right`: from the right),
/// descending into non-empty boxes as pdfTeX's `find_protchar_left`/`right` do (a box
/// whose list is all skippable is passed over): `Ok(node)`, or `Err(())` when every
/// node is skippable.
fn scan<'a>(nodes: &'a [Node], right: bool) -> Result<&'a Node, ()> {
    let mut it: Box<dyn Iterator<Item = &'a Node>> = if right {
        Box::new(nodes.iter().rev())
    } else {
        Box::new(nodes.iter())
    };
    it.find_map(|n| match n {
        Node::HList(b) if !b.list.is_empty() => scan(&b.list, right).ok(),
        n if skippable(n) => None,
        n => Some(n),
    })
    .ok_or(())
}

/// `find_protchar_left` from position `l` (a line's first node), at most to `end`:
/// the index of the top-level node that holds the candidate, and the candidate.
pub fn prot_left(list: &[Node], mut l: usize, end: usize) -> Option<(usize, &Node)> {
    // keep: an empty box (the paragraph indentation) is skipped once
    if l < end && matches!(&list[l], Node::HList(b) if b.list.is_empty() && b.width.0 == 0) {
        l += 1;
    }
    (l..end).find_map(|k| scan(&list[k..=k], false).ok().map(|n| (k, n)))
}

/// `find_protchar_right`: the last protrusion candidate before `end`, from `start`.
pub fn prot_right(list: &[Node], start: usize, end: usize) -> Option<(usize, &Node)> {
    (start..end)
        .rev()
        .find_map(|k| scan(&list[k..=k], true).ok().map(|n| (k, n)))
}

/// [`prot_left`]'s candidate.
pub fn protchar_left(list: &[Node], l: usize, end: usize) -> Option<&Node> {
    prot_left(list, l, end).map(|x| x.1)
}

/// [`prot_right`]'s candidate.
pub fn protchar_right(list: &[Node], start: usize, end: usize) -> Option<&Node> {
    prot_right(list, start, end).map(|x| x.1)
}

/// `do_subst_font` for one glyph: the font of `f` expanded by `ratio` thousandths of
/// its limit (rounded to the step, `fix_expand_value`).
pub fn subst_font(fonts: &mut FontStore, f: FontId, ratio: i32) -> FontId {
    // keep: the three numbers, not the settings (whose protrusion tables are 512 codes):
    // this is asked for every character of an expanded line
    let Some((stretch, shrink, step)) = ex(fonts, f).map(|m| (m.stretch, m.shrink, m.step)) else {
        return f;
    };
    let lim = if ratio > 0 { stretch } else { shrink };
    if lim == 0 || ratio == 0 {
        return f;
    }
    // keep: ext_xn_over_d(ratio * ef_code, limit, 1000000), ef_code = 1000
    let mut e = ext_xn_over_d(ratio * 1000, lim, 1_000_000);
    let neg = e < 0;
    e = e.abs();
    if e > lim {
        e = lim;
    } else if e % step > 0 {
        e = step * round_xn_over_d(e, 1, step);
    }
    if neg {
        e = -e;
    }
    fonts.expanded(f, e)
}

/// The expansion step and stretch/shrink limits shared by the paragraph's fonts
/// (pdfTeX's `cur_font_step`, `max_stretch_ratio`, `max_shrink_ratio`).
pub fn limits(fonts: &FontStore, list: &[Node]) -> Option<(i32, i32, i32)> {
    list.iter()
        .filter_map(glyph_of)
        .find_map(|(f, _, _)| ex(fonts, f).map(|m| (m.step, m.stretch, m.shrink)))
}
