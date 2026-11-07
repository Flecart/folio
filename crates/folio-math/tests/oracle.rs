//! Oracle comparison (SPEC §6.5): folio's math boxes against pdflatex's.
//!
//! `tests/oracle/formulas.txt` lists the formulas; `tests/oracle/expected.txt`
//! holds pdflatex's `\showbox` dumps of `\setbox0\hbox{$..$}` for each one,
//! so the test runs without TeX. Regenerate the dumps with
//!
//! ```text
//! FOLIO_ORACLE_REGEN=1 cargo test -p folio-math --test oracle -- --nocapture
//! ```
//!
//! Both sides are flattened to positioned glyphs and rules (TeX's
//! `hlist_out`/`vlist_out`, with glue set recomputed from the box sizes) and
//! compared in scaled points. A formula *matches exactly* if every glyph and
//! rule is at the same place and the outer box has the same size; it
//! *matches within tolerance* if all differences are at most ±2sp (D-008).

// Test harness code: TeX-style names and long table-driven functions.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::bool_to_int_with_if,
    clippy::match_on_vec_items,
    clippy::comparison_chain,
    clippy::single_match_else,
    clippy::cast_precision_loss
)]

mod common;

use folio_layout::{BoxNode, FontStore, Node, Order, Scaled};
use folio_math::{font_for, Fam};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const TOL: i64 = 2;

#[derive(Clone, Debug)]
struct Formula {
    id: String,
    size: u8,
    display: bool,
    src: String,
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle")
}

fn formulas() -> Vec<Formula> {
    let text = std::fs::read_to_string(dir().join("formulas.txt")).expect("formulas.txt");
    let mut size = 10;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(s) = line.strip_prefix("@size ") {
            size = s.trim().parse().expect("size");
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let id = parts.next().unwrap_or_default().to_owned();
        let style = parts.next().unwrap_or("t");
        let src = parts.next().unwrap_or_default().to_owned();
        out.push(Formula {
            id,
            size,
            display: style == "d",
            src,
        });
    }
    out
}

// ---- a box tree common to both sides ---------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum T {
    Box {
        vertical: bool,
        w: i64,
        h: i64,
        d: i64,
        shift: i64,
        list: Vec<T>,
    },
    Char {
        font: String,
        size: i64,
        ch: u16,
        w: i64,
    },
    Rule {
        w: Option<i64>,
        h: Option<i64>,
        d: Option<i64>,
    },
    Glue {
        w: i64,
        st: i64,
        st_o: u8,
        sh: i64,
        sh_o: u8,
    },
    Kern(i64),
    /// Rule leaders: glue whose space is filled by a rule.
    Leaders(Box<T>, Option<i64>, Option<i64>),
    /// Box leaders: glue, the box, and the kind (`a`, `c`, `x`).
    BoxLeaders(Box<T>, Box<T>, u8),
    Skip,
}

fn order_of(o: Order) -> u8 {
    match o {
        Order::Normal => 0,
        Order::Fil => 1,
        Order::Fill => 2,
        Order::Filll => 3,
    }
}

fn from_node(n: &Node, store: &FontStore) -> T {
    match n {
        Node::Glyph(g) => {
            let f = store.get(g.font);
            T::Char {
                font: f.name.clone(),
                size: i64::from(f.size.0),
                ch: g.ch,
                w: i64::from(g.width.0),
            }
        }
        Node::HList(b) => from_box(b, false, store),
        Node::VList(b) => from_box(b, true, store),
        Node::Rule(r) => T::Rule {
            w: r.width.map(|x| i64::from(x.0)),
            h: r.height.map(|x| i64::from(x.0)),
            d: r.depth.map(|x| i64::from(x.0)),
        },
        Node::Glue(g) => T::Glue {
            w: i64::from(g.spec.width.0),
            st: i64::from(g.spec.stretch.0),
            st_o: order_of(g.spec.stretch_order),
            sh: i64::from(g.spec.shrink.0),
            sh_o: order_of(g.spec.shrink_order),
        },
        Node::Kern(k) => T::Kern(i64::from(k.width.0)),
        Node::Math(m) => T::Kern(i64::from(m.width.0)),
        _ => T::Skip,
    }
}

fn from_box(b: &BoxNode, vertical: bool, store: &FontStore) -> T {
    T::Box {
        vertical,
        w: i64::from(b.width.0),
        h: i64::from(b.height.0),
        d: i64::from(b.depth.0),
        shift: i64::from(b.shift.0),
        list: b.list.iter().map(|n| from_node(n, store)).collect(),
    }
}

// ---- parsing TeX's \showbox output -------------------------------------------

fn sp(s: &str) -> i64 {
    let s = s.trim().trim_end_matches(',');
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    let v = Scaled::from_decimal(i.parse().unwrap_or(0), f).0;
    i64::from(if neg { -v } else { v })
}

/// `(h+d)xw` → (h, d, w); `*` → None.
fn dims(s: &str) -> (Option<i64>, Option<i64>, Option<i64>) {
    let s = s.trim_start_matches('(');
    let (hd, w) = s.split_once(")x").unwrap_or((s, "0"));
    let (h, d) = hd.split_once('+').unwrap_or((hd, "0"));
    let p = |x: &str| {
        let x = x.split([',', ' ']).next().unwrap_or("");
        if x == "*" {
            None
        } else {
            Some(sp(x))
        }
    };
    (p(h), p(d), p(w))
}

fn tex_char(s: &str) -> u16 {
    if let Some(r) = s.strip_prefix("^^") {
        let r = r.trim_end_matches(['\r', '\n']);
        if r.len() == 2 && r.bytes().all(|b| b.is_ascii_hexdigit()) && r == r.to_lowercase() {
            return u16::from_str_radix(r, 16).unwrap_or(0);
        }
        let c = r.bytes().next().unwrap_or(b'?');
        return if c >= 64 {
            u16::from(c - 64)
        } else {
            u16::from(c + 64)
        };
    }
    s.chars()
        .next()
        .map_or(0, |c| u16::try_from(u32::from(c)).unwrap_or(0))
}

thread_local! {
    /// The math font package setup whose fonts `\showbox` names refer to.
    static SETUP: std::cell::Cell<Option<&'static folio_math::setup::Setup>> =
        const { std::cell::Cell::new(None) };
}

/// `\OML/cmm/m/it/7` → (tfm, size).
fn tex_font(name: &str) -> (String, i64) {
    let parts: Vec<&str> = name.trim_start_matches('\\').split('/').collect();
    if parts.len() < 5 {
        return (name.to_owned(), 0);
    }
    let size = sp(parts[4]);
    if let Some(setup) = SETUP.with(std::cell::Cell::get) {
        let shape = parts[..4].join("/");
        let found = (0..setup.fams.len()).find_map(|f| {
            let fam = Fam(u8::try_from(f).ok()?);
            (setup.shape(fam) == Some(shape.as_str()))
                .then(|| setup.font(fam, Scaled(size as i32)))
                .flatten()
        });
        if let Some(spec) = found {
            return (spec.tfm, spec.at.map_or(size, |a| i64::from(a.0)));
        }
        if let Some(spec) = setup.font_of_ident(name.trim_start_matches('\\')) {
            return (spec.tfm.clone(), spec.at.map_or(size, |a| i64::from(a.0)));
        }
    }
    let fam = match (parts[0], parts[1], parts[2], parts[3]) {
        ("OT1", "cmr", "m", "n") => Fam::RM,
        ("OT1", "cmr", "bx", "n") => Fam::BF,
        ("OT1", "cmr", "m", "it") => Fam::IT,
        ("OT1", "cmss", _, _) => Fam::SF,
        ("OT1", "cmtt", _, _) => Fam::TT,
        ("OML", "cmm", "m", _) => Fam::MI,
        ("OML", "cmm", _, _) => Fam::BMI,
        ("OMS", "cmsy", "m", _) => Fam::SY,
        ("OMS", "cmsy", _, _) => Fam::BSY,
        ("OMX", _, _, _) => Fam::EX,
        ("U", "msa", _, _) => Fam::MSA,
        ("U", "msb", _, _) => Fam::MSB,
        ("U", "euf", _, _) => Fam::FRAK,
        _ => return (name.to_owned(), size),
    };
    let (tfm, at) = font_for(fam, Scaled(size as i32), true);
    (tfm.to_owned(), i64::from(at.0))
}

struct Line<'a> {
    depth: usize,
    text: &'a str,
}

fn parse_dump(text: &str, store: &FontStore, kpse: &folio_layout::KpseResolver) -> Option<T> {
    let lines: Vec<Line<'_>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let depth = l.bytes().take_while(|&b| b == b'.').count();
            Line {
                depth,
                text: &l[depth..],
            }
        })
        .collect();
    let mut cache: Vec<(String, i64, folio_layout::Font)> = Vec::new();
    let mut width_of = |font: &str, size: i64, ch: u16| -> i64 {
        if let Some((_, _, f)) = cache.iter().find(|(n, s, _)| n == font && *s == size) {
            return f.char(ch).map_or(0, |m| i64::from(m.width.0));
        }
        if let Some((_, f)) = store
            .iter()
            .find(|(_, f)| f.name == font && i64::from(f.size.0) == size)
        {
            let w = f.char(ch).map_or(0, |m| i64::from(m.width.0));
            cache.push((font.to_owned(), size, f.clone()));
            return w;
        }
        let mut st = FontStore::new();
        if let Ok(id) = st.load(kpse, font, folio_layout::FontSize::At(Scaled(size as i32))) {
            let f = st.get(id).clone();
            let w = f.char(ch).map_or(0, |m| i64::from(m.width.0));
            cache.push((font.to_owned(), size, f));
            return w;
        }
        0
    };
    let mut pos = 0;
    fn build(
        lines: &[Line<'_>],
        pos: &mut usize,
        depth: usize,
        width_of: &mut dyn FnMut(&str, i64, u16) -> i64,
    ) -> Vec<T> {
        let mut out = Vec::new();
        while *pos < lines.len() && lines[*pos].depth == depth {
            let t = lines[*pos].text;
            *pos += 1;
            let node = if let Some(rest) = t
                .strip_prefix("\\hbox")
                .or_else(|| t.strip_prefix("\\vbox"))
            {
                let vertical = t.starts_with("\\vbox");
                let (h, d, w) = dims(rest);
                let shift = rest
                    .find("shifted ")
                    .map_or(0, |i| sp(rest[i + 8..].split(',').next().unwrap_or("0")));
                let list = build(lines, pos, depth + 1, width_of);
                T::Box {
                    vertical,
                    w: w.unwrap_or(0),
                    h: h.unwrap_or(0),
                    d: d.unwrap_or(0),
                    shift,
                    list,
                }
            } else if let Some(rest) = t.strip_prefix("\\rule") {
                let (h, d, w) = dims(rest);
                T::Rule { w, h, d }
            } else if let Some(rest) = t.strip_prefix("\\kern") {
                let v = rest.trim().split(' ').next().unwrap_or("0");
                T::Kern(sp(v))
            } else if let Some(rest) = t.strip_prefix("\\glue") {
                let rest = if rest.starts_with('(') {
                    rest.split_once(')').map_or("", |x| x.1)
                } else {
                    rest
                };
                glue_of(rest)
            } else if t.starts_with("\\leaders")
                || t.starts_with("\\cleaders")
                || t.starts_with("\\xleaders")
            {
                let rest = t.split_once(' ').map_or("", |x| x.1);
                let inner = build(lines, pos, depth + 1, width_of);
                let kind = if t.starts_with("\\cleaders") {
                    b'c'
                } else if t.starts_with("\\xleaders") {
                    b'x'
                } else {
                    b'a'
                };
                match inner.first() {
                    Some(T::Rule { h, d, .. }) => T::Leaders(Box::new(glue_of(rest)), *h, *d),
                    Some(b @ T::Box { .. }) => {
                        T::BoxLeaders(Box::new(glue_of(rest)), Box::new(b.clone()), kind)
                    }
                    _ => glue_of(rest),
                }
            } else if t.starts_with("\\math")
                || t.starts_with("\\penalty")
                || t.starts_with("\\mark")
                || t.starts_with("\\write")
            {
                T::Skip
            } else if t.starts_with('\\') && t.contains(' ') {
                let (font, ch) = t.split_once(' ').unwrap_or((t, ""));
                let (tfm, size) = tex_font(font);
                let c = tex_char(ch);
                let w = width_of(&tfm, size, c);
                T::Char {
                    font: tfm,
                    size,
                    ch: c,
                    w,
                }
            } else {
                T::Skip
            };
            // skip unexpected deeper lines (discretionaries etc.)
            while *pos < lines.len() && lines[*pos].depth > depth {
                *pos += 1;
            }
            out.push(node);
        }
        out
    }
    let first = lines.first()?;
    let mut top = build(&lines, &mut pos, first.depth, &mut width_of);
    if top.is_empty() {
        None
    } else {
        Some(top.remove(0))
    }
}

fn glue_of(s: &str) -> T {
    let mut w = 0;
    let (mut st, mut st_o, mut sh, mut sh_o) = (0, 0, 0, 0);
    let toks: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;
    let val = |x: &str| -> (i64, u8) {
        let o = if x.ends_with("filll") {
            3
        } else if x.ends_with("fill") {
            2
        } else if x.ends_with("fil") {
            1
        } else {
            0
        };
        let num = x.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        (sp(num), o)
    };
    if let Some(t) = toks.first() {
        w = sp(t);
        i = 1;
    }
    while i < toks.len() {
        match toks[i] {
            "plus" if i + 1 < toks.len() => {
                (st, st_o) = val(toks[i + 1]);
                i += 2;
            }
            "minus" if i + 1 < toks.len() => {
                (sh, sh_o) = val(toks[i + 1]);
                i += 2;
            }
            _ => i += 1,
        }
    }
    T::Glue {
        w,
        st,
        st_o,
        sh,
        sh_o,
    }
}

// ---- flattening (hlist_out / vlist_out) ----------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Mark {
    Glyph {
        font: String,
        size: i64,
        ch: u16,
        x: i64,
        y: i64,
    },
    Rule {
        x: i64,
        y: i64,
        w: i64,
        h: i64,
    },
}

fn natural(list: &[T], vertical: bool) -> (i64, [i64; 4], [i64; 4]) {
    let mut x = 0;
    let mut st = [0; 4];
    let mut sh = [0; 4];
    let mut prev_d = 0;
    for t in list {
        let t = match t {
            T::Leaders(g, _, _) | T::BoxLeaders(g, _, _) => g.as_ref(),
            t => t,
        };
        match t {
            T::Char { w, .. } => {
                if !vertical {
                    x += w;
                }
            }
            T::Box { w, h, d, .. } => {
                if vertical {
                    x += prev_d + h;
                    prev_d = *d;
                } else {
                    x += w;
                }
            }
            T::Rule { w, h, d } => {
                if vertical {
                    x += prev_d + h.unwrap_or(0);
                    prev_d = d.unwrap_or(0);
                } else {
                    x += w.unwrap_or(0);
                }
            }
            T::Glue {
                w,
                st: s,
                st_o,
                sh: k,
                sh_o,
            } => {
                if vertical {
                    x += prev_d;
                    prev_d = 0;
                }
                x += w;
                st[usize::from(*st_o)] += s;
                sh[usize::from(*sh_o)] += k;
            }
            T::Kern(k) => {
                if vertical {
                    x += prev_d;
                    prev_d = 0;
                }
                x += k;
            }
            T::Skip | T::Leaders(..) | T::BoxLeaders(..) => {}
        }
    }
    if vertical {
        x += prev_d;
    }
    (x, st, sh)
}

/// The glue setting of a box: (sign, order, num, den).
fn glue_set(list: &[T], vertical: bool, target: i64, depth: i64) -> (i64, usize, i64, i64) {
    let (nat, st, sh) = natural(list, vertical);
    // vpack's natural height excludes the last depth
    let nat = if vertical {
        let (_, _, _) = (0, 0, 0);
        nat - last_depth(list)
    } else {
        nat
    };
    let _ = depth;
    let x = target - nat;
    if x > 0 {
        let o = (0..4).rev().find(|&o| st[o] != 0).unwrap_or(0);
        if st[o] == 0 {
            return (0, 0, 0, 1);
        }
        (1, o, x, st[o])
    } else if x < 0 {
        let o = (0..4).rev().find(|&o| sh[o] != 0).unwrap_or(0);
        if sh[o] == 0 {
            return (0, 0, 0, 1);
        }
        let (num, den) = if o == 0 && -x > sh[0] {
            (1, 1)
        } else {
            (-x, sh[o])
        };
        (-1, o, num, den)
    } else {
        (0, 0, 0, 1)
    }
}

fn last_depth(list: &[T]) -> i64 {
    let mut d = 0;
    for t in list {
        match t {
            T::Box { d: bd, .. } => d = *bd,
            T::Rule { d: rd, .. } => d = rd.unwrap_or(0),
            T::Glue { .. } | T::Kern(_) => d = 0,
            _ => {}
        }
    }
    d
}

fn round_ratio(a: i64, num: i64, den: i64) -> i64 {
    if den == 0 {
        return 0;
    }
    let p = i128::from(a) * i128::from(num);
    let d = i128::from(den);
    let q = (p.abs() + d.abs() / 2) / d.abs();
    (if (p >= 0) == (d > 0) { q } else { -q }) as i64
}

fn flatten(t: &T, x: i64, y: i64, out: &mut Vec<Mark>) {
    let T::Box {
        vertical,
        w,
        h,
        d,
        list,
        ..
    } = t
    else {
        return;
    };
    if *vertical {
        let (sign, o, num, den) = glue_set(list, true, *h, *d);
        let mut cur_v = y - h;
        let mut cum = 0i64;
        let mut cur_g = 0i64;
        for n in list {
            match n {
                T::Box {
                    h: bh,
                    d: bd,
                    shift,
                    ..
                } => {
                    cur_v += bh;
                    flatten(n, x + shift, cur_v, out);
                    cur_v += bd;
                }
                T::Rule {
                    w: rw,
                    h: rh,
                    d: rd,
                } => {
                    let rh = rh.unwrap_or(0) + rd.unwrap_or(0);
                    let rw = rw.unwrap_or(*w);
                    cur_v += rh;
                    if rh > 0 && rw > 0 {
                        out.push(Mark::Rule {
                            x,
                            y: cur_v,
                            w: rw,
                            h: rh,
                        });
                    }
                }
                T::Glue {
                    w: gw,
                    st,
                    st_o,
                    sh,
                    sh_o,
                } => {
                    let mut adv = *gw;
                    if sign == 1 && usize::from(*st_o) == o {
                        cum += st;
                        let g = round_ratio(cum, num, den);
                        adv += g - cur_g;
                        cur_g = g;
                    } else if sign == -1 && usize::from(*sh_o) == o {
                        cum += sh;
                        let g = round_ratio(cum, num, den);
                        adv -= g - cur_g;
                        cur_g = g;
                    }
                    cur_v += adv;
                }
                T::Kern(k) => cur_v += k,
                _ => {}
            }
        }
    } else {
        let (sign, o, num, den) = glue_set(list, false, *w, 0);
        let mut cur_h = x;
        let mut cum = 0i64;
        let mut cur_g = 0i64;
        for n in list {
            match n {
                T::Char { font, size, ch, w } => {
                    out.push(Mark::Glyph {
                        font: font.clone(),
                        size: *size,
                        ch: *ch,
                        x: cur_h,
                        y,
                    });
                    cur_h += w;
                }
                T::Box { w: bw, shift, .. } => {
                    flatten(n, cur_h, y + shift, out);
                    cur_h += bw;
                }
                T::Rule {
                    w: rw,
                    h: rh,
                    d: rd,
                } => {
                    let rh2 = rh.unwrap_or(*h);
                    let rd2 = rd.unwrap_or(*d);
                    let rw = rw.unwrap_or(0);
                    if rh2 + rd2 > 0 && rw > 0 {
                        out.push(Mark::Rule {
                            x: cur_h,
                            y: y + rd2,
                            w: rw,
                            h: rh2 + rd2,
                        });
                    }
                    cur_h += rw;
                }
                T::Glue {
                    w: gw,
                    st,
                    st_o,
                    sh,
                    sh_o,
                } => {
                    let mut adv = *gw;
                    if sign == 1 && usize::from(*st_o) == o {
                        cum += st;
                        let g = round_ratio(cum, num, den);
                        adv += g - cur_g;
                        cur_g = g;
                    } else if sign == -1 && usize::from(*sh_o) == o {
                        cum += sh;
                        let g = round_ratio(cum, num, den);
                        adv -= g - cur_g;
                        cur_g = g;
                    }
                    cur_h += adv;
                }
                T::Kern(k) => cur_h += k,
                T::BoxLeaders(g, b, kind) => {
                    if let (
                        T::Glue {
                            w: gw,
                            st,
                            st_o,
                            sh,
                            sh_o,
                        },
                        T::Box { w: lw, shift, .. },
                    ) = (g.as_ref(), b.as_ref())
                    {
                        let mut adv = *gw;
                        if sign == 1 && usize::from(*st_o) == o {
                            cum += st;
                            let g = round_ratio(cum, num, den);
                            adv += g - cur_g;
                            cur_g = g;
                        } else if sign == -1 && usize::from(*sh_o) == o {
                            cum += sh;
                            let g = round_ratio(cum, num, den);
                            adv -= g - cur_g;
                            cur_g = g;
                        }
                        // TeX §626–§628
                        if *lw > 0 && adv > 0 {
                            let rule_wd = adv + 10;
                            let edge = cur_h + rule_wd;
                            let mut lx = 0;
                            let mut h0 = cur_h;
                            if *kind == b'a' {
                                let save = h0;
                                h0 = x + lw * ((h0 - x) / lw);
                                if h0 < save {
                                    h0 += lw;
                                }
                            } else {
                                let lq = rule_wd / lw;
                                let lr = rule_wd % lw;
                                if *kind == b'c' {
                                    h0 += lr / 2;
                                } else {
                                    lx = lr / (lq + 1);
                                    h0 += (lr - (lq - 1) * lx) / 2;
                                }
                            }
                            while h0 + lw <= edge {
                                flatten(b, h0, y + shift, out);
                                h0 += lw + lx;
                            }
                        }
                        cur_h += adv;
                    }
                }
                T::Leaders(g, lh, ld) => {
                    if let T::Glue {
                        w: gw,
                        st,
                        st_o,
                        sh,
                        sh_o,
                    } = g.as_ref()
                    {
                        let mut adv = *gw;
                        if sign == 1 && usize::from(*st_o) == o {
                            cum += st;
                            let g = round_ratio(cum, num, den);
                            adv += g - cur_g;
                            cur_g = g;
                        } else if sign == -1 && usize::from(*sh_o) == o {
                            cum += sh;
                            let g = round_ratio(cum, num, den);
                            adv -= g - cur_g;
                            cur_g = g;
                        }
                        let rh = lh.unwrap_or(*h);
                        let rd = ld.unwrap_or(*d);
                        if adv > 0 && rh + rd > 0 {
                            out.push(Mark::Rule {
                                x: cur_h,
                                y: y + rd,
                                w: adv,
                                h: rh + rd,
                            });
                        }
                        cur_h += adv;
                    }
                }
                T::Skip => {}
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
enum Verdict {
    Exact,
    Tolerance,
    Mismatch,
}

fn compare(ours: &T, tex: &T) -> (Verdict, String) {
    let (
        T::Box { w, h, d, .. },
        T::Box {
            w: w2,
            h: h2,
            d: d2,
            ..
        },
    ) = (ours, tex)
    else {
        return (Verdict::Mismatch, "not a box".into());
    };
    let mut worst: i64 = 0;
    let mut why = String::new();
    for (a, b, n) in [(w, w2, "width"), (h, h2, "height"), (d, d2, "depth")] {
        let diff = (a - b).abs();
        if diff > worst {
            worst = diff;
            why = format!("{n}: ours {a}sp, tex {b}sp");
        }
    }
    let mut ma = Vec::new();
    let mut mb = Vec::new();
    flatten(ours, 0, 0, &mut ma);
    flatten(tex, 0, 0, &mut mb);
    let glyphs = |m: &[Mark]| {
        m.iter()
            .filter(|x| matches!(x, Mark::Glyph { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    let rules = |m: &[Mark]| {
        m.iter()
            .filter(|x| matches!(x, Mark::Rule { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (ga, gb) = (glyphs(&ma), glyphs(&mb));
    if ga.len() != gb.len() {
        return (
            Verdict::Mismatch,
            format!("{} glyphs vs tex {}", ga.len(), gb.len()),
        );
    }
    for (a, b) in ga.iter().zip(&gb) {
        if let (
            Mark::Glyph {
                font,
                size,
                ch,
                x,
                y,
            },
            Mark::Glyph {
                font: f2,
                size: s2,
                ch: c2,
                x: x2,
                y: y2,
            },
        ) = (a, b)
        {
            if font != f2 || size != s2 || ch != c2 {
                return (
                    Verdict::Mismatch,
                    format!("glyph {font}/{size}/{ch} vs tex {f2}/{s2}/{c2}"),
                );
            }
            let diff = (x - x2).abs().max((y - y2).abs());
            if diff > worst {
                worst = diff;
                why = format!("glyph {ch} at ({x},{y}) vs tex ({x2},{y2})");
            }
        }
    }
    let (ra, rb) = (rules(&ma), rules(&mb));
    if ra.len() != rb.len() {
        return (
            Verdict::Mismatch,
            format!("{} rules vs tex {}", ra.len(), rb.len()),
        );
    }
    for (a, b) in ra.iter().zip(&rb) {
        if let (
            Mark::Rule { x, y, w, h },
            Mark::Rule {
                x: x2,
                y: y2,
                w: w2,
                h: h2,
            },
        ) = (a, b)
        {
            let diff = (x - x2)
                .abs()
                .max((y - y2).abs())
                .max((w - w2).abs())
                .max((h - h2).abs());
            if diff > worst {
                worst = diff;
                why = format!("rule ({x},{y},{w},{h}) vs tex ({x2},{y2},{w2},{h2})");
            }
        }
    }
    let v = if worst == 0 {
        Verdict::Exact
    } else if worst <= TOL {
        Verdict::Tolerance
    } else {
        Verdict::Mismatch
    };
    (v, why)
}

// ---- regeneration with pdflatex ------------------------------------------------

fn regen(fs: &[Formula]) {
    let tmp = std::env::temp_dir().join(format!("folio-math-oracle-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmpdir");
    let mut expected = String::from(
        "# pdflatex \\showbox dumps for tests/oracle/formulas.txt (generated; see tests/oracle.rs)\n",
    );
    for size in [10u8, 11, 12] {
        let group: Vec<&Formula> = fs.iter().filter(|f| f.size == size).collect();
        if group.is_empty() {
            continue;
        }
        let mut doc = format!(
            "\\documentclass[{size}pt]{{article}}\n\\usepackage{{amsmath,amssymb}}\n\
             \\showboxdepth=1000000 \\showboxbreadth=1000000 \\errorcontextlines=-1\n\
             \\begin{{document}}\n"
        );
        for f in &group {
            let ds = if f.display { "\\displaystyle " } else { "" };
            let _ = writeln!(
                doc,
                "\\typeout{{@@FOLIO {}}}\\setbox0=\\hbox{{${ds}{}$}}\\showbox0",
                f.id, f.src
            );
        }
        doc.push_str("\\end{document}\n");
        let tex = tmp.join(format!("oracle{size}.tex"));
        std::fs::write(&tex, doc).expect("write tex");
        let status = std::process::Command::new("pdflatex")
            .arg("-interaction=batchmode")
            .arg(&tex)
            .current_dir(&tmp)
            .env("max_print_line", "100000")
            .status()
            .expect("pdflatex");
        let _ = status;
        // the log is 8-bit: read it as Latin-1 so raw characters survive
        let raw = std::fs::read(tmp.join(format!("oracle{size}.log"))).expect("log");
        let log: String = raw.iter().map(|&b| char::from(b)).collect();
        let mut cur: Option<String> = None;
        let mut in_box = false;
        let lines = log_lines(&log);
        for line in &lines {
            let line = line.as_str();
            if let Some(id) = line.strip_prefix("@@FOLIO ") {
                cur = Some(id.trim().to_owned());
                continue;
            }
            if line.starts_with("> \\box0=") {
                in_box = true;
                if let Some(id) = &cur {
                    let _ = writeln!(expected, "=== {id}");
                }
                continue;
            }
            if in_box {
                if line.starts_with("! OK") {
                    in_box = false;
                    continue;
                }
                if !line.is_empty() {
                    expected.push_str(line);
                    expected.push('\n');
                }
            }
        }
    }
    std::fs::write(dir().join("expected.txt"), expected).expect("write expected");
}

/// The lines of a pdflatex log, with characters 10 and 13 (printed raw)
/// written as `^^J`/`^^M`: a character line that ends right after the font
/// name is `^^J` when an empty line follows, `^^M` when it ends in CR.
fn log_lines(log: &str) -> Vec<String> {
    let raw_lines: Vec<&str> = log.split('\n').collect();
    let mut lines: Vec<String> = Vec::new();
    let mut k = 0;
    while k < raw_lines.len() {
        let l = raw_lines[k];
        let body = l.trim_start_matches('.');
        let is_char_line = body.starts_with('\\')
            && body.ends_with(' ')
            && !body.trim_end().contains(' ')
            && body.contains('/');
        if is_char_line && raw_lines.get(k + 1).is_some_and(|n| n.is_empty()) {
            lines.push(format!("{l}^^J"));
            k += 2;
            continue;
        }
        if let Some(stripped) = l.strip_suffix('\r') {
            if stripped.trim_start_matches('.').ends_with(' ') {
                lines.push(format!("{stripped}^^M"));
                k += 1;
                continue;
            }
        }
        lines.push(l.to_owned());
        k += 1;
    }
    lines
}

fn expected() -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(dir().join("expected.txt")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(id) = line.strip_prefix("=== ") {
            out.push((id.to_owned(), String::new()));
        } else if line.starts_with('#') {
        } else if let Some(last) = out.last_mut() {
            last.1.push_str(line);
            last.1.push('\n');
        }
    }
    out
}

/// SPEC §6.5 (Appendix G rules 1–22): agreement with pdflatex on the corpus.
#[test]
fn s6_5_oracle_agreement() {
    let fs = formulas();
    if std::env::var_os("FOLIO_ORACLE_REGEN").is_some() {
        regen(&fs);
    }
    let exp = expected();
    let mut envs: Vec<(u8, common::Env)> = Vec::new();
    for size in [10u8, 11, 12] {
        match common::env(size) {
            Some(e) => envs.push((size, e)),
            None => {
                folio_testkit::skip("CM/AMS math TFM files");
                return;
            }
        }
    }
    let mut report = String::new();
    let mut counts = [0usize; 3];
    let mut total = 0;
    for f in &fs {
        let Some((_, dump)) = exp.iter().find(|(id, _)| *id == f.id) else {
            let _ = writeln!(report, "{:<22} no expected dump", f.id);
            continue;
        };
        let env = &envs.iter().find(|(s, _)| *s == f.size).expect("env").1;
        let ours = common::typeset(env, &f.src, f.display);
        let ours_t = from_box(&ours, false, &env.store);
        let Some(tex_t) = parse_dump(dump, &env.store, &env.kpse) else {
            let _ = writeln!(report, "{:<22} unparsable dump", f.id);
            continue;
        };
        let (v, why) = compare(&ours_t, &tex_t);
        total += 1;
        counts[v as usize] += 1;
        let tag = match v {
            Verdict::Exact => "exact",
            Verdict::Tolerance => "±2sp",
            Verdict::Mismatch => "MISMATCH",
        };
        let _ = writeln!(report, "{:<22} {tag:<9} {why}", f.id);
    }
    let pct = |n: usize| 100.0 * n as f64 / total.max(1) as f64;
    let _ = writeln!(
        report,
        "\n{} formulas: {} exact ({:.1}%), {} within ±{TOL}sp ({:.1}% cumulative), {} mismatches",
        total,
        counts[0],
        pct(counts[0]),
        counts[1],
        pct(counts[0] + counts[1]),
        counts[2]
    );
    println!("{report}");
    // ratchet: the agreement recorded in SPEC §6.5 must not regress
    let within = counts[0] + counts[1];
    assert!(
        total == 0 || within * 100 >= total * MIN_PERCENT,
        "oracle agreement {:.1}% below {MIN_PERCENT}%:\n{report}",
        pct(within)
    );
}

/// The minimum percentage of formulas within tolerance (SPEC §6.5).
const MIN_PERCENT: usize = 100;

// ---- math font packages ----------------------------------------------------------

/// `tests/oracle/setups.txt`: the runs `(setup, size)` and the formulas.
fn setup_corpus() -> (Vec<(String, u8)>, Vec<Formula>) {
    let text = std::fs::read_to_string(dir().join("setups.txt")).expect("setups.txt");
    let (mut runs, mut fs) = (Vec::new(), Vec::new());
    let mut in_runs = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line {
            "@runs" => in_runs = true,
            "@formulas" => in_runs = false,
            _ if in_runs => {
                let (n, s) = line.split_once(' ').unwrap_or((line, "10"));
                runs.push((n.to_owned(), s.trim().parse().unwrap_or(10)));
            }
            _ => {
                let mut parts = line.splitn(3, ' ');
                let id = parts.next().unwrap_or_default().to_owned();
                let style = parts.next().unwrap_or("t");
                fs.push(Formula {
                    id,
                    size: 10,
                    display: style == "d",
                    src: parts.next().unwrap_or_default().to_owned(),
                });
            }
        }
    }
    (runs, fs)
}

/// The probe preamble of a setup at class size `size`.
fn setup_doc(setup: &folio_math::setup::Setup, size: u8) -> String {
    let probe = setup.probe.replacen(
        "\\documentclass{article}",
        &format!("\\documentclass[{size}pt]{{article}}"),
        1,
    );
    probe.replacen("\\usepackage", "\n\\usepackage", 1)
}

fn regen_setups(runs: &[(String, u8)], fs: &[Formula]) {
    let tmp = std::env::temp_dir().join(format!("folio-math-setups-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmpdir");
    let mut expected = String::from(
        "# pdflatex \\showbox dumps for tests/oracle/setups.txt (generated; see tests/oracle.rs)\n",
    );
    for (k, (name, size)) in runs.iter().enumerate() {
        let setup = folio_math::setup::by_name(name).expect("setup");
        let mut doc = format!(
            "{}\n\\showboxdepth=1000000 \\showboxbreadth=1000000 \\errorcontextlines=-1\n\
             \\begin{{document}}\n",
            setup_doc(setup, *size)
        );
        for f in fs {
            let ds = if f.display { "\\displaystyle " } else { "" };
            let _ = writeln!(
                doc,
                "\\typeout{{@@FOLIO {name}/{size}/{}}}\\setbox0=\\hbox{{${ds}{}$}}\\showbox0",
                f.id, f.src
            );
        }
        doc.push_str("\\end{document}\n");
        let tex = tmp.join(format!("s{k}.tex"));
        std::fs::write(&tex, doc).expect("write tex");
        let _ = std::process::Command::new("timeout")
            .args(["300", "pdflatex", "-interaction=batchmode"])
            .arg(&tex)
            .current_dir(&tmp)
            .env("max_print_line", "100000")
            .stdin(std::process::Stdio::null())
            .status();
        let raw = std::fs::read(tmp.join(format!("s{k}.log"))).expect("log");
        let log: String = raw.iter().map(|&b| char::from(b)).collect();
        let mut in_box = false;
        let mut cur: Option<String> = None;
        for line in &log_lines(&log) {
            let line = line.as_str();
            if let Some(id) = line.strip_prefix("@@FOLIO ") {
                cur = Some(id.trim().to_owned());
                continue;
            }
            if line.starts_with("> \\box0=") {
                in_box = true;
                if let Some(id) = &cur {
                    let _ = writeln!(expected, "=== {id}");
                }
                continue;
            }
            if in_box {
                if line.starts_with("! OK") {
                    in_box = false;
                } else if !line.is_empty() {
                    expected.push_str(line);
                    expected.push('\n');
                }
            }
        }
    }
    std::fs::write(dir().join("setups_expected.txt"), expected).expect("write expected");
}

/// SPEC §6.5: the math font packages' setups (newtxmath, acmart, mathptmx,
/// mathpazo, newpxmath, txfonts, pxfonts, libertinust1math, kpfonts) against
/// pdflatex with the package loaded.
#[test]
fn s6_5_setup_oracle_agreement() {
    let (runs, fs) = setup_corpus();
    if std::env::var_os("FOLIO_ORACLE_REGEN").is_some() {
        regen_setups(&runs, &fs);
    }
    let Ok(text) = std::fs::read_to_string(dir().join("setups_expected.txt")) else {
        return;
    };
    let mut exp: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut cur = String::new();
    for line in text.lines() {
        if let Some(id) = line.strip_prefix("=== ") {
            cur = id.to_owned();
            exp.insert(cur.clone(), String::new());
        } else if !line.starts_with('#') {
            if let Some(l) = exp.get_mut(&cur) {
                l.push_str(line);
                l.push('\n');
            }
        }
    }
    let mut report = String::new();
    let (mut ok, mut total) = (0usize, 0usize);
    for (name, size) in &runs {
        let Some(env) = common::env_setup(name, *size) else {
            folio_testkit::skip("math font package TFM files");
            return;
        };
        SETUP.with(|c| c.set(env.fonts.config.setup));
        let mut run_ok = 0;
        let mut run_total = 0;
        for f in &fs {
            let id = format!("{name}/{size}/{}", f.id);
            let Some(dump) = exp.get(&id) else {
                continue;
            };
            let ours = common::typeset(&env, &f.src, f.display);
            let ours_t = from_box(&ours, false, &env.store);
            let Some(tex_t) = parse_dump(dump, &env.store, &env.kpse) else {
                let _ = writeln!(report, "{id:<34} unparsable dump");
                continue;
            };
            let (v, why) = compare(&ours_t, &tex_t);
            if std::env::var("FOLIO_ORACLE_SHOW").is_ok_and(|s| s == id) {
                let (mut a, mut b) = (Vec::new(), Vec::new());
                flatten(&ours_t, 0, 0, &mut a);
                flatten(&tex_t, 0, 0, &mut b);
                println!("--- ours\n{a:#?}\n--- tex\n{b:#?}\n--- dump\n{dump}");
            }
            run_total += 1;
            if v == Verdict::Mismatch {
                let _ = writeln!(report, "{id:<34} MISMATCH {why}");
            } else {
                run_ok += 1;
            }
        }
        let _ = writeln!(report, "{name}/{size}: {run_ok}/{run_total}");
        ok += run_ok;
        total += run_total;
        SETUP.with(|c| c.set(None));
    }
    let _ = writeln!(report, "\n{total} formulas: {ok} within tolerance");
    println!("{report}");
    assert!(
        total == 0 || ok * 100 >= total * MIN_SETUP_PERCENT,
        "{report}"
    );
}

/// The minimum percentage of package-setup formulas within tolerance (SPEC §6.5).
const MIN_SETUP_PERCENT: usize = 100;

// ---- displays -------------------------------------------------------------------

#[derive(Clone, Debug)]
struct DisplayCase {
    id: String,
    env: String,
    body: String,
}

fn displays() -> Vec<DisplayCase> {
    let text = std::fs::read_to_string(dir().join("displays.txt")).expect("displays.txt");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut p = l.splitn(3, ' ');
            DisplayCase {
                id: p.next().unwrap_or_default().to_owned(),
                env: p.next().unwrap_or_default().to_owned(),
                body: p.next().unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

const HSIZE_PT: i32 = 345;

fn regen_displays(ds: &[DisplayCase]) {
    let tmp = std::env::temp_dir().join(format!("folio-math-oracle-d-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmpdir");
    let mut doc = String::from(
        "\\documentclass[10pt]{article}\n\\usepackage{amsmath,amssymb}\n\
         \\showboxdepth=1000000 \\showboxbreadth=1000000 \\errorcontextlines=-1\n\
         \\begin{document}\n",
    );
    for d in ds {
        let _ = writeln!(
            doc,
            "\\typeout{{@@FOLIO {}}}\\setcounter{{equation}}{{0}}\\makeatletter\\global\\lineht@=0pt\\makeatother\\setbox0=\\vbox{{\\hsize={HSIZE_PT}pt \\linewidth=\\hsize \\noindent\\begin{{{}}}{}\\end{{{}}}}}\\showbox0",
            d.id, d.env, d.body, d.env
        );
    }
    doc.push_str("\\end{document}\n");
    std::fs::write(tmp.join("displays.tex"), doc).expect("write");
    let _ = std::process::Command::new("pdflatex")
        .arg("-interaction=batchmode")
        .arg("displays.tex")
        .current_dir(&tmp)
        .env("max_print_line", "100000")
        .status();
    let raw = std::fs::read(tmp.join("displays.log")).expect("log");
    let log: String = raw.iter().map(|&b| char::from(b)).collect();
    let mut out =
        String::from("# pdflatex \\showbox dumps for tests/oracle/displays.txt (generated)\n");
    let mut in_box = false;
    for line in &log_lines(&log) {
        let line = line.as_str();
        if let Some(id) = line.strip_prefix("@@FOLIO ") {
            let _ = writeln!(out, "=== {}", id.trim());
            continue;
        }
        if line.starts_with("> \\box0=") {
            in_box = true;
            continue;
        }
        if in_box {
            if line.starts_with("! OK") {
                in_box = false;
                continue;
            }
            if !line.is_empty() {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    std::fs::write(dir().join("displays_expected.txt"), out).expect("write");
}

fn number_box(env: &common::Env, text: &str) -> BoxNode {
    let (name, at) = font_for(Fam::RM, env.fonts.sizes[0], true);
    let font = env
        .store
        .iter()
        .find(|(_, f)| f.name == name && f.size == at)
        .map(|(id, _)| id)
        .unwrap_or_default();
    let mut b = folio_layout::HListBuilder::new(
        &env.store,
        font,
        folio_layout::TextParams {
            hyphen_discs: false,
            ..folio_layout::TextParams::default()
        },
    );
    b.text(text);
    folio_layout::hpack(
        b.finish(),
        folio_layout::PackSpec::Natural,
        &folio_layout::PackParams::default(),
    )
    .node
}

fn typeset_display(env: &common::Env, d: &DisplayCase) -> BoxNode {
    use folio_math::{AlignKind, DisplayParams, MathLayout};
    let src = format!(
        "\\usepackage{{amsmath,amssymb}}\\begin{{{}}}{}\\end{{{}}}",
        d.env, d.body, d.env
    );
    let (_sm, ast, _diag) = folio_syntax::parse_str(&src);
    let body = ast
        .root_children()
        .iter()
        .find_map(|&n| match ast.kind(n) {
            folio_syntax::NodeKind::Environment(e) => Some(e.body.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let mut cb = |req: &folio_math::TextRequest<'_>, _store: &FontStore| {
        common::text_box_env(env, &ast, req)
    };
    let mut ml = MathLayout::new(&ast, &env.fonts, &env.store, &env.params).with_text(&mut cb);
    let mut dp = DisplayParams::full(Scaled::pt(HSIZE_PT));
    dp.pre_display_size = -Scaled::MAX_DIMEN;
    let mut v = folio_layout::VListBuilder::new();
    let star = d.env.ends_with('*');
    let mut counter = 0;
    if let Some(kind) = AlignKind::from_env(&d.env) {
        let rows = ml.align_rows(&body);
        let mut numbers = Vec::new();
        let multline = kind == AlignKind::Multline;
        let n = rows.len();
        for (k, r) in rows.iter().enumerate() {
            // multline numbers only its last row
            let numbered = !star && !r.tag.notag && (!multline || k + 1 == n);
            let num = if let Some(t) = &r.tag.tag {
                Some(number_box(
                    env,
                    &format!("({})", ast.plain_text(t).unwrap_or_default()),
                ))
            } else if numbered {
                counter += 1;
                Some(number_box(env, &format!("({counter})")))
            } else {
                None
            };
            numbers.push(num);
        }
        let mut inter = |_: &[folio_syntax::NodeId], _: &mut folio_layout::VListBuilder| {};
        let _ = ml.align(kind, &rows, &numbers, &dp, &mut v, &mut inter);
    } else {
        let tag = ml.tags(&body);
        let num = if let Some(t) = &tag.tag {
            Some(number_box(
                env,
                &format!("({})", ast.plain_text(t).unwrap_or_default()),
            ))
        } else if star || tag.notag {
            None
        } else {
            Some(number_box(env, "(1)"))
        };
        let _ = ml.display(&body, num, &dp, &mut v);
    }
    folio_layout::vpack(
        v.finish(),
        folio_layout::PackSpec::Natural,
        Scaled::MAX_DIMEN,
        &folio_layout::PackParams::default(),
    )
    .node
}

/// SPEC §6.5, §5.6: displayed equations and amsmath environments against
/// pdflatex.
#[test]
fn s6_5_display_oracle_agreement() {
    let ds = displays();
    if std::env::var_os("FOLIO_ORACLE_REGEN").is_some() {
        regen_displays(&ds);
    }
    let Ok(text) = std::fs::read_to_string(dir().join("displays_expected.txt")) else {
        return;
    };
    let mut exp: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(id) = line.strip_prefix("=== ") {
            exp.push((id.to_owned(), String::new()));
        } else if !line.starts_with('#') {
            if let Some(l) = exp.last_mut() {
                l.1.push_str(line);
                l.1.push('\n');
            }
        }
    }
    let Some(env) = folio_testkit::require(common::env(10), "CM/AMS math TFM files") else {
        return;
    };
    let mut report = String::new();
    let mut ok = 0;
    let mut total = 0;
    for d in &ds {
        let Some((_, dump)) = exp.iter().find(|(id, _)| *id == d.id) else {
            continue;
        };
        let ours = typeset_display(&env, d);
        let ours_t = from_box(&ours, true, &env.store);
        let Some(tex_t) = parse_dump(dump, &env.store, &env.kpse) else {
            continue;
        };
        let (v, why) = compare(&ours_t, &tex_t);
        total += 1;
        if v != Verdict::Mismatch {
            ok += 1;
        }
        let tag = match v {
            Verdict::Exact => "exact",
            Verdict::Tolerance => "±2sp",
            Verdict::Mismatch => "MISMATCH",
        };
        let _ = writeln!(report, "{:<22} {tag:<9} {why}", d.id);
    }
    let _ = writeln!(report, "\n{total} displays: {ok} within tolerance");
    println!("{report}");
    assert!(
        total == 0 || ok * 100 >= total * MIN_DISPLAY_PERCENT,
        "{report}"
    );
}

/// The minimum percentage of displays within tolerance (SPEC §6.5).
const MIN_DISPLAY_PERCENT: usize = 100;
