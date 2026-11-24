//! xcolor's colour model (SPEC §5.9): named colours, `\definecolor` models, colour
//! expressions (`red!50!black`, `blue!100`, `-red`) and the `dvipsnames`/`svgnames`
//! sets.
//!
//! xcolor computes with TeX dimensions and stores components as `\strip@pt` strings.
//! Here a component is the scaled-point value of such a string (16.16 fixed point,
//! `0..=65536`), which `print_scaled` turns back into exactly the same string, and the
//! arithmetic follows xcolor's macros (`\XC@mix`, `\rdivide`, `\rrshift`) step by step,
//! so the values written to the PDF are the ones pdfTeX writes.

use crate::color_names::{DVIPSNAMES, SVGNAMES};
use folio_layout::Color;
use std::collections::BTreeMap;

const UNITY: i64 = 65_536;

/// TeX's `round_decimals` (§102): the digits `d` after a decimal point, as a fraction
/// of `2^16`.
fn round_decimals(d: &[u8]) -> i64 {
    let mut a: i64 = 0;
    for &k in d.iter().take(17).rev() {
        a = (a + i64::from(k) * 0o400_000) / 10;
    }
    (a + 1) / 2
}

/// Reads a TeX decimal (`12.5`, `.3`, `-1`) as scaled points.
fn read_decimal(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (i, f) = s.split_once(['.', ',']).unwrap_or((s, ""));
    if (i.is_empty() && f.is_empty())
        || !i.bytes().all(|b| b.is_ascii_digit())
        || !f.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let ip: i64 = if i.is_empty() { 0 } else { i.parse().ok()? };
    let digits: Vec<u8> = f.bytes().map(|b| b - b'0').collect();
    let v = ip.checked_mul(UNITY)? + round_decimals(&digits);
    Some(if neg { -v } else { v })
}

/// TeX's `print_scaled` (§103) without the trailing `.0` (`\strip@pt`).
pub(crate) fn print_scaled(v: i64) -> String {
    let mut out = String::new();
    let mut s = v;
    if s < 0 {
        out.push('-');
        s = -s;
    }
    out.push_str(&(s / UNITY).to_string());
    let mut f = 10 * (s % UNITY) + 5;
    if f != 5 {
        out.push('.');
        let mut delta = 10;
        loop {
            if delta > UNITY {
                f += 0o100_000 - 50_000;
            }
            out.push(char::from(b'0' + (f / UNITY) as u8));
            f = 10 * (f % UNITY);
            delta *= 10;
            if f <= delta {
                break;
            }
        }
    }
    out
}

/// TeX's `xn_over_d` for non-negative arguments.
fn xn_over_d(x: i64, n: i64, d: i64) -> i64 {
    x * n / d
}

/// `⟨decimal c⟩⟨dimen d⟩` as TeX scans it (§455): `nx_plus_y(i, d, xn_over_d(d, f))`.
fn times(c: i64, d: i64) -> i64 {
    let (i, f) = (c / UNITY, c % UNITY);
    i * d + xn_over_d(d, f, UNITY)
}

/// xcolor's `\rshift`: the printed value with its decimal point moved one place left.
fn rshift(v: i64) -> i64 {
    let s = print_scaled(v);
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r.to_string()),
        None => (false, s),
    };
    let (i, f) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let (hi, lo) = i.split_at(i.len() - 1);
    let t = format!("{}{hi}.{lo}{f}", if neg { "-" } else { "" });
    read_decimal(&t).unwrap_or(0)
}

/// xcolor's `\rdivide`: `a / b` (both in sp) to five decimals, rounded up by 1sp when
/// the sixth decimal is 5 or more.
fn rdivide(a: i64, b: i64) -> i64 {
    if b == 0 {
        return 0;
    }
    let neg = (a < 0) != (b < 0);
    let (mut a, b) = (a.abs(), b.abs());
    let mut q = a / b;
    let mut s = format!("{q}.");
    for k in 0..6 {
        a -= q * b;
        a *= 10;
        q = a / b;
        if k < 5 {
            s.push(char::from(b'0' + q as u8));
        }
    }
    let mut v = read_decimal(&s).unwrap_or(0);
    if q > 4 {
        v += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// xcolor's `\XC@calcN` on a decimal: truncated to five decimals, clamped to `[0, 1]`.
fn norm_component(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.starts_with('-') {
        read_decimal(s)?;
        return Some(0);
    }
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    let ip: u64 = if i.is_empty() { 0 } else { i.parse().ok()? };
    if !f.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if ip > 0 {
        return Some(65_536);
    }
    let f5: String = f.chars().take(5).collect();
    Some(read_decimal(&format!("0.{f5}"))? as u32)
}

/// The colour models of `\definecolor` and `\color[model]{spec}`.
fn from_model(model: &str, spec: &str) -> Option<Color> {
    let parts: Vec<&str> = spec.split([',', ' ']).filter(|s| !s.is_empty()).collect();
    let comp = |i: usize| parts.get(i).and_then(|s| norm_component(s));
    let range = |i: usize, r: i64| -> Option<u32> {
        let v = read_decimal(parts.get(i)?)?.clamp(0, r * UNITY);
        Some(rdivide(v, r * UNITY) as u32)
    };
    Some(match model.trim() {
        "rgb" => Color::Rgb(comp(0)?, comp(1)?, comp(2)?),
        "cmyk" => Color::Cmyk(comp(0)?, comp(1)?, comp(2)?, comp(3)?),
        "cmy" => Color::Cmyk(comp(0)?, comp(1)?, comp(2)?, 0),
        "gray" => Color::Gray(comp(0)?),
        "RGB" => Color::Rgb(range(0, 255)?, range(1, 255)?, range(2, 255)?),
        "Gray" => Color::Gray(range(0, 15)?),
        "HTML" => {
            let h = spec.trim();
            if h.len() != 6 {
                return None;
            }
            let ch = |k: usize| -> Option<u32> {
                let v = i64::from(u8::from_str_radix(h.get(k..k + 2)?, 16).ok()?);
                Some(rdivide(v * UNITY, 255 * UNITY) as u32)
            };
            Color::Rgb(ch(0)?, ch(2)?, ch(4)?)
        }
        "hsb" => hsb(comp(0)?, comp(1)?, comp(2)?),
        _ => return None,
    })
}

/// hsb → rgb (xcolor's formula; floating point, rounded to sp: hsb is rare).
fn hsb(h: u32, s: u32, b: u32) -> Color {
    let (h, s, b) = (
        f64::from(h) / 65_536.0,
        f64::from(s) / 65_536.0,
        f64::from(b) / 65_536.0,
    );
    let i = (6.0 * h).floor();
    let f = 6.0 * h - i;
    let (r, g, bl) = match i as i32 % 6 {
        0 => (1.0, f, 0.0),
        1 => (1.0 - f, 1.0, 0.0),
        2 => (0.0, 1.0, f),
        3 => (0.0, 1.0 - f, 1.0),
        4 => (f, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - f),
    };
    let c = |x: f64| (b * (1.0 - s * (1.0 - x)) * 65_536.0).round() as u32;
    Color::Rgb(c(r), c(g), c(bl))
}

/// The components of a colour.
fn comps(c: Color) -> Vec<i64> {
    match c {
        Color::Gray(g) => vec![i64::from(g)],
        Color::Rgb(r, g, b) => vec![i64::from(r), i64::from(g), i64::from(b)],
        Color::Cmyk(c, m, y, k) => vec![i64::from(c), i64::from(m), i64::from(y), i64::from(k)],
    }
}

fn same_model(like: Color, v: &[i64]) -> Color {
    let c = |i: usize| v.get(i).copied().unwrap_or(0).clamp(0, UNITY) as u32;
    match like {
        Color::Gray(_) => Color::Gray(c(0)),
        Color::Rgb(..) => Color::Rgb(c(0), c(1), c(2)),
        Color::Cmyk(..) => Color::Cmyk(c(0), c(1), c(2), c(3)),
    }
}

/// Converts `c` to the model of `like` (xcolor's `\convertcolorspec` with
/// `\adjustUCRBG` = 1,1,1,1).
fn convert(c: Color, like: Color) -> Color {
    let lin = |w: [i64; 3], v: [i64; 3]| -> i64 {
        // keep: .3r + .59g + .11b, each product as TeX scans it
        (0..3).map(|i| times(w[i], v[i])).sum()
    };
    let w = [
        read_decimal(".3").unwrap_or(0),
        read_decimal(".59").unwrap_or(0),
        read_decimal(".11").unwrap_or(0),
    ];
    let v = comps(c);
    match (c, like) {
        (Color::Gray(_), Color::Gray(_))
        | (Color::Rgb(..), Color::Rgb(..))
        | (Color::Cmyk(..), Color::Cmyk(..)) => c,
        (Color::Gray(g), Color::Rgb(..)) => Color::Rgb(g, g, g),
        (Color::Gray(g), Color::Cmyk(..)) => Color::Cmyk(0, 0, 0, 65_536 - g.min(65_536)),
        (Color::Rgb(..), Color::Gray(_)) => same_model(like, &[lin(w, [v[0], v[1], v[2]])]),
        (Color::Rgb(..), Color::Cmyk(..)) => {
            let (c, m, y) = (UNITY - v[0], UNITY - v[1], UNITY - v[2]);
            let k = c.min(m).min(y);
            same_model(like, &[c - k, m - k, y - k, k])
        }
        (Color::Cmyk(..), Color::Rgb(..)) => {
            let f = |x: i64| UNITY - (x + v[3]).min(UNITY);
            same_model(like, &[f(v[0]), f(v[1]), f(v[2])])
        }
        (Color::Cmyk(..), Color::Gray(_)) => {
            let s = lin(w, [v[0], v[1], v[2]]) + v[3];
            same_model(like, &[UNITY - s.min(UNITY)])
        }
    }
}

/// `p%` of `a` and `100-p%` of `b` (`b` converted to `a`'s model), as `\XC@mix`.
fn mix(a: Color, b: Color, pct: i64) -> Color {
    // keep: xcolor mixes in the first colour's model, but a gray first colour takes the
    // second's (`white!70!blue` is rgb 0.7,0.7,1; `black!15` stays gray)
    let a = match (a, b) {
        (Color::Gray(_), Color::Rgb(..) | Color::Cmyk(..)) => convert(a, b),
        _ => a,
    };
    let b = convert(b, a);
    let (x, y) = (comps(a), comps(b));
    // keep: above 100 xcolor extrapolates away from `b` (`orange!140` is redder than orange);
    // components out of range are clamped as the PDF viewer clamps pdfTeX's
    let pa = pct.max(0);
    let pb = 100 * UNITY - pa;
    let v: Vec<i64> = x
        .iter()
        .zip(&y)
        .map(|(&c1, &c2)| rshift(rshift(times(c1, pa) + times(c2, pb))))
        .collect();
    same_model(a, &v)
}

fn complement(c: Color) -> Color {
    match c {
        Color::Gray(g) => Color::Gray(65_536 - g.min(65_536)),
        Color::Rgb(r, g, b) => Color::Rgb(
            65_536 - r.min(65_536),
            65_536 - g.min(65_536),
            65_536 - b.min(65_536),
        ),
        Color::Cmyk(c, m, y, k) => Color::Cmyk(
            65_536 - c.min(65_536),
            65_536 - m.min(65_536),
            65_536 - y.min(65_536),
            65_536 - k.min(65_536),
        ),
    }
}

/// The named colours known to a document, with xcolor's options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorTable {
    names: BTreeMap<String, Color>,
    /// xcolor or color is loaded.
    pub loaded: bool,
    /// The `table` option (colortbl) is loaded.
    pub table: bool,
}

/// An error from evaluating a colour expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorError {
    /// A name in the expression is not defined.
    Undefined(String),
    /// The expression or specification is malformed.
    Syntax(String),
}

impl std::fmt::Display for ColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ColorError::Undefined(n) => write!(f, "undefined color `{n}`"),
            ColorError::Syntax(s) => write!(f, "invalid color expression `{s}`"),
        }
    }
}

impl ColorTable {
    /// xcolor's base colours (`red`, `cyan`, `black`, ... in their own models).
    pub fn new() -> ColorTable {
        ColorTable::base().clone()
    }

    /// The table of [`ColorTable::new`], built once per process (a link's colour is
    /// looked up in it at every link).
    pub fn base() -> &'static ColorTable {
        static BASE: std::sync::OnceLock<ColorTable> = std::sync::OnceLock::new();
        BASE.get_or_init(ColorTable::build_base)
    }

    fn build_base() -> ColorTable {
        let mut t = ColorTable::default();
        let rgb = [
            ("red", "1,0,0"),
            ("green", "0,1,0"),
            ("blue", "0,0,1"),
            ("brown", ".75,.5,.25"),
            ("lime", ".75,1,0"),
            ("orange", "1,.5,0"),
            ("pink", "1,.75,.75"),
            ("purple", ".75,0,.25"),
            ("teal", "0,.5,.5"),
            ("violet", ".5,0,.5"),
        ];
        for (n, s) in rgb {
            t.define_model(n, "rgb", s);
        }
        for (n, s) in [
            ("cyan", "1,0,0,0"),
            ("magenta", "0,1,0,0"),
            ("yellow", "0,0,1,0"),
            ("olive", "0,0,1,.5"),
        ] {
            t.define_model(n, "cmyk", s);
        }
        for (n, s) in [
            ("black", "0"),
            ("darkgray", ".25"),
            ("gray", ".5"),
            ("lightgray", ".75"),
            ("white", "1"),
        ] {
            t.define_model(n, "gray", s);
        }
        t
    }

    /// Applies the options of `\usepackage[..]{xcolor}` (accumulating over several
    /// loads, as xcolor's options do).
    pub fn load_options(&mut self, opts: &[String]) {
        if !self.loaded {
            *self = ColorTable {
                table: self.table,
                ..ColorTable::new()
            };
            self.loaded = true;
        }
        let has = |o: &str| opts.iter().any(|x| x.trim() == o);
        // keep: xcolor declares (and so processes) dvipsnames before svgnames
        if has("dvipsnames") || has("dvipsnames*") || has("usenames") {
            for (n, [c, m, y, k]) in DVIPSNAMES {
                self.define_model(n, "cmyk", &format!("{c},{m},{y},{k}"));
            }
        }
        if has("svgnames") || has("svgnames*") {
            for (n, [r, g, b]) in SVGNAMES {
                self.define_model(n, "rgb", &format!("{r},{g},{b}"));
            }
        }
        if has("table") {
            self.table = true;
        }
    }

    /// `\definecolor{name}{model}{spec}`; `false` if the model or spec is invalid.
    pub fn define_model(&mut self, name: &str, model: &str, spec: &str) -> bool {
        // keep: xcolor accepts `model1/model2` lists; the first model is used
        let m = model.split('/').next().unwrap_or(model);
        let s = spec.split('/').next().unwrap_or(spec);
        match from_model(m, s) {
            Some(c) => {
                self.names.insert(name.trim().to_string(), c);
                true
            }
            None => false,
        }
    }

    /// `\colorlet{name}{expr}`.
    pub fn define(&mut self, name: &str, c: Color) {
        self.names.insert(name.trim().to_string(), c);
    }

    /// Is `name` defined?
    pub fn contains(&self, name: &str) -> bool {
        self.names.contains_key(name.trim())
    }

    /// `\color[model]{spec}`, or `\color{expr}` when `model` is `None`.
    pub fn eval_with(&self, model: Option<&str>, spec: &str) -> Result<Color, ColorError> {
        match model.map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => from_model(m.split('/').next().unwrap_or(m), spec)
                .ok_or_else(|| ColorError::Syntax(format!("[{m}]{{{spec}}}"))),
            None => self.eval(spec),
        }
    }

    /// Evaluates an xcolor expression: `[-]name[!pct[!name]]...` (a missing last
    /// name is `white`). Each step mixes in the model of the colour so far.
    pub fn eval(&self, expr: &str) -> Result<Color, ColorError> {
        let e = expr.trim();
        let (neg, e) = match e.strip_prefix('-') {
            Some(r) => (true, r.trim_start()),
            None => (false, e),
        };
        let syntax = || ColorError::Syntax(expr.to_string());
        let mut parts = e.split('!');
        let first = parts.next().ok_or_else(syntax)?;
        let mut cur = self.lookup(first)?;
        let rest: Vec<&str> = parts.collect();
        // keep: trailing `!!` postfix operators (`!!+`, `!![n]`) are not supported
        if rest.iter().any(|p| p.is_empty()) {
            return Err(syntax());
        }
        let mut i = 0;
        while i < rest.len() {
            let pct = read_decimal(rest[i]).ok_or_else(syntax)?;
            let other = match rest.get(i + 1) {
                Some(n) => self.lookup(n)?,
                None => self.lookup("white")?,
            };
            cur = mix(cur, other, pct);
            i += 2;
        }
        Ok(if neg { complement(cur) } else { cur })
    }

    fn lookup(&self, name: &str) -> Result<Color, ColorError> {
        let n = name.trim();
        if n.is_empty() {
            return Err(ColorError::Syntax(name.to_string()));
        }
        if let Some(c) = self.names.get(n) {
            return Ok(*c);
        }
        // keep: `.` (the current colour) is approximated by black
        if n == "." {
            return Ok(Color::BLACK);
        }
        Err(ColorError::Undefined(n.to_string()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn t() -> ColorTable {
        let mut t = ColorTable::new();
        t.load_options(&["dvipsnames".to_string()]);
        t
    }

    fn rgb(r: &str, g: &str, b: &str) -> Color {
        Color::Rgb(
            read_decimal(r).unwrap() as u32,
            read_decimal(g).unwrap() as u32,
            read_decimal(b).unwrap() as u32,
        )
    }

    fn show(c: Color) -> String {
        comps(c)
            .into_iter()
            .map(print_scaled)
            .collect::<Vec<_>>()
            .join(" ")
    }

    // SPEC §5.9: TeX's number reading and printing.
    #[test]
    fn s5_9_tex_decimals_round_trip() {
        assert_eq!(read_decimal("0.3"), Some(19_661));
        assert_eq!(print_scaled(19_661), "0.3");
        assert_eq!(print_scaled(65_536), "1");
        assert_eq!(read_decimal("12.5"), Some(12 * 65_536 + 32_768));
        assert_eq!(read_decimal("x"), None);
    }

    // SPEC §5.9: the values pdflatex writes for RGB and HTML colours (from the
    // paper target and the corpus).
    #[test]
    fn s5_9_rgb_and_html_match_pdflatex() {
        let t = t();
        let html = |h: &str| show(t.eval_with(Some("HTML"), h).unwrap());
        assert_eq!(html("73C264"), "0.45097 0.76077 0.39217");
        assert_eq!(html("FFFFFF"), "1 1 1");
        let c = t.eval_with(Some("RGB"), "20,60,200").unwrap();
        assert_eq!(show(c), "0.07843 0.23529 0.78432");
    }

    // SPEC §5.9: mixing as in the corpus document 09_xcolor.
    #[test]
    fn s5_9_mix_expressions() {
        let t = t();
        assert_eq!(show(t.eval("red!40!blue").unwrap()), "0.4 0 0.6");
        assert_eq!(show(t.eval("cyan!50!black").unwrap()), "0.5 0 0 0.5");
        assert_eq!(show(t.eval("gray!30").unwrap()), "0.85");
        assert_eq!(show(t.eval("green!20").unwrap()), "0.8 1 0.8");
        assert_eq!(show(t.eval("red!25").unwrap()), "1 0.75 0.75");
        assert_eq!(t.eval("blue!100").unwrap(), t.eval("blue").unwrap());
        assert_eq!(show(t.eval("-red").unwrap()), "0 1 1");
        assert_eq!(show(t.eval("ForestGreen").unwrap()), "0.91 0 0.88 0.12");
        assert_eq!(t.eval("red!50!black").unwrap(), rgb("0.5", "0", "0"));
        // keep: a gray colour so far takes the other colour's model (pdflatex probe)
        assert_eq!(show(t.eval("white!70!blue").unwrap()), "0.7 0.7 1");
        assert_eq!(show(t.eval("black!15!blue").unwrap()), "0 0 0.85");
        assert_eq!(show(t.eval("black!15").unwrap()), "0.85");
        // keep: above 100: extrapolated away from white, out-of-range parts clamped
        // (pdflatex: `red!150` is rgb 1,-0.5,-0.5)
        assert_eq!(show(t.eval("red!150").unwrap()), "1 0 0");
        assert_eq!(show(t.eval("gray!150").unwrap()), "0.25");
    }

    #[test]
    fn s5_9_svgnames_override_dvipsnames() {
        let mut t = ColorTable::new();
        t.load_options(&["dvipsnames".into(), "svgnames".into()]);
        assert_eq!(show(t.eval("ForestGreen").unwrap()), "0.132 0.545 0.132");
        assert_eq!(show(t.eval("Tomato").unwrap()), "1 0.39 0.28");
    }

    #[test]
    fn s5_9_errors() {
        let t = t();
        assert_eq!(
            t.eval("nosuch!20"),
            Err(ColorError::Undefined("nosuch".into()))
        );
        assert!(matches!(t.eval("red!x"), Err(ColorError::Syntax(_))));
        assert!(matches!(t.eval(""), Err(ColorError::Syntax(_))));
        assert!(t.eval_with(Some("HTML"), "12").is_err());
    }

    mod props {
        use super::super::*;
        use proptest::prelude::*;

        fn name() -> impl Strategy<Value = &'static str> {
            prop::sample::select(vec![
                "red",
                "green",
                "blue",
                "cyan",
                "black",
                "white",
                "gray",
                "orange",
                "ForestGreen",
                "Apricot",
            ])
        }

        proptest! {
            // SPEC §5.9: any expression evaluates without panicking, and its
            // components stay in [0, 1].
            #[test]
            fn s5_9_expressions_never_panic(s in "[-a-zA-Z!0-9.,]{0,24}") {
                let mut t = ColorTable::new();
                t.load_options(&["dvipsnames".to_string()]);
                if let Ok(c) = t.eval(&s) {
                    for v in comps(c) {
                        prop_assert!((0..=65_536).contains(&v));
                    }
                }
            }

            // SPEC §5.9: `c!p!d` stays between `c` and `d` componentwise (same model: c's,
            // or d's when c is gray and d is not), `c!100` is `c`, and `c!0!d` is `d` in
            // that model.
            #[test]
            fn s5_9_mix_is_between(a in name(), b in name(), p in 0u32..=100) {
                let mut t = ColorTable::new();
                t.load_options(&["dvipsnames".to_string()]);
                let a0 = t.eval(a).unwrap();
                let b0 = t.eval(b).unwrap();
                let ca = match (a0, b0) {
                    (Color::Gray(_), Color::Rgb(..) | Color::Cmyk(..)) => convert(a0, b0),
                    _ => a0,
                };
                let cb = convert(b0, ca);
                let m = t.eval(&format!("{a}!{p}!{b}")).unwrap();
                for ((x, y), z) in comps(ca).into_iter().zip(comps(cb)).zip(comps(m)) {
                    prop_assert!(z >= x.min(y) - 1 && z <= x.max(y) + 1, "{x} {y} {z}");
                }
                prop_assert_eq!(t.eval(&format!("{a}!100")).unwrap(), a0);
                prop_assert_eq!(t.eval(&format!("{a}!0!{b}")).unwrap(), cb);
            }

            // SPEC §5.9: printing a component and reading it back is the identity.
            #[test]
            fn s5_9_print_read_round_trip(v in 0i64..=65_536) {
                prop_assert_eq!(read_decimal(&print_scaled(v)), Some(v));
            }
        }
    }
}
