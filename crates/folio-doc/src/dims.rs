//! Length expressions (SPEC §4.5): `0.5\textwidth`, `2cm`, `1em`,
//! `3pt plus 1pt minus 1fil`, `\textwidth-2\tabcolsep` (calc), evaluated with TeX's
//! unit conversion against the current font and the length registers.

use folio_layout::{Glue, Order, Scaled};

/// What an expression can refer to.
pub trait LengthEnv {
    /// A register (`textwidth`), without backslash.
    fn register(&self, name: &str) -> Option<Glue>;
    /// `1em` of the current font.
    fn em(&self) -> Scaled;
    /// `1ex` of the current font.
    fn ex(&self) -> Scaled;
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_whitespace()
                || self.s[self.i] == b'{'
                || self.s[self.i] == b'}')
        {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn keyword(&mut self, k: &str) -> bool {
        self.ws();
        let kb = k.as_bytes();
        if self.s.len() >= self.i + kb.len()
            && self.s[self.i..self.i + kb.len()].eq_ignore_ascii_case(kb)
        {
            self.i += kb.len();
            true
        } else {
            false
        }
    }

    /// A decimal number: (negative, integer, fraction digits).
    fn number(&mut self) -> Option<(bool, i32, String)> {
        self.ws();
        let mut neg = false;
        while let Some(c) = self.peek() {
            match c {
                b'-' => neg = !neg,
                b'+' => {}
                b' ' => {}
                _ => break,
            }
            self.i += 1;
        }
        let start = self.i;
        let mut int: i64 = 0;
        let mut any = false;
        while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
            int = (int * 10 + i64::from(c - b'0')).min(1 << 30);
            self.i += 1;
            any = true;
        }
        let mut frac = String::new();
        if matches!(self.peek(), Some(b'.' | b',')) {
            self.i += 1;
            while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
                frac.push(char::from(c));
                self.i += 1;
                any = true;
            }
        }
        if !any {
            self.i = start;
            return if neg {
                Some((true, 1, String::new()))
            } else {
                None
            };
        }
        Some((neg, int as i32, frac))
    }

    fn control_word(&mut self) -> Option<String> {
        self.ws();
        if self.peek() != Some(b'\\') {
            return None;
        }
        let start = self.i + 1;
        let mut j = start;
        while j < self.s.len() && (self.s[j].is_ascii_alphabetic() || self.s[j] == b'@') {
            j += 1;
        }
        if j == start {
            return None;
        }
        self.i = j;
        Some(String::from_utf8_lossy(&self.s[start..j]).into_owned())
    }
}

/// `int.frac` times `v` with TeX's arithmetic (`3.5ex`: §455's `nx_plus_y` and
/// `xn_over_d` on the fraction rounded with `round_decimals`), negated when `neg`.
pub(crate) fn apply_factor(v: Scaled, neg: bool, int: i32, frac: &str) -> Scaled {
    let f = folio_layout::scaled::round_decimals(frac);
    let r = Scaled(
        (i64::from(v.0) * i64::from(int) + (i64::from(v.0) * i64::from(f)) / 65536)
            .clamp(-i64::from(i32::MAX), i64::from(i32::MAX)) as i32,
    );
    if neg {
        -r
    } else {
        r
    }
}

/// One dimension with an optional fil order (for stretch/shrink).
fn dimen(p: &mut P<'_>, env: &dyn LengthEnv, allow_fil: bool) -> Option<(Scaled, Order)> {
    let (neg, int, frac) = match p.number() {
        Some(n) => n,
        None => (false, 1, String::new()),
    };
    if let Some(name) = p.control_word() {
        let base = env.register(&name)?.width;
        return Some((apply_factor(base, neg, int, &frac), Order::Normal));
    }
    if allow_fil {
        for (k, o) in [
            ("filll", Order::Filll),
            ("fill", Order::Fill),
            ("fil", Order::Fil),
        ] {
            if p.keyword(k) {
                let v = Scaled::from_decimal(int, &frac);
                return Some((if neg { -v } else { v }, o));
            }
        }
    }
    p.ws();
    let rest = &p.s[p.i..];
    let unit_len = rest.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let unit = std::str::from_utf8(&rest[..unit_len.min(2)]).unwrap_or("");
    let v = match unit {
        "em" => {
            p.i += 2;
            apply_factor(env.em(), false, int, &frac)
        }
        "ex" => {
            p.i += 2;
            apply_factor(env.ex(), false, int, &frac)
        }
        "mu" => {
            p.i += 2;
            apply_factor(env.em().div_int(18), false, int, &frac)
        }
        u => {
            let unit = folio_layout::Unit::from_keyword(u)?;
            p.i += 2;
            Scaled::from_unit(int, &frac, unit)
        }
    };
    Some((if neg { -v } else { v }, Order::Normal))
}

/// Evaluates a glue expression; `None` if it can't be parsed.
pub fn eval_glue(s: &str, env: &dyn LengthEnv) -> Option<Glue> {
    let s = s.trim();
    let s = s
        .strip_prefix("\\dimexpr")
        .or_else(|| s.strip_prefix("\\glueexpr"))
        .unwrap_or(s);
    let mut p = P {
        s: s.as_bytes(),
        i: 0,
    };
    // a bare register keeps its stretch and shrink
    {
        let mut q = P {
            s: s.as_bytes(),
            i: 0,
        };
        if let Some(name) = q.control_word() {
            q.ws();
            if q.i >= q.s.len() {
                return env.register(&name);
            }
        }
    }
    let (w, _) = dimen(&mut p, env, false)?;
    let mut g = Glue::fixed(w);
    // calc-style + and - of further terms
    loop {
        p.ws();
        match p.peek() {
            Some(b'+' | b'-') if !p.s[p.i..].starts_with(b"plus") => {
                let neg = p.peek() == Some(b'-');
                p.i += 1;
                if let Some((d, _)) = dimen(&mut p, env, false) {
                    g.width = if neg { g.width - d } else { g.width + d };
                } else {
                    break;
                }
            }
            Some(b'*') => {
                p.i += 1;
                if let Some((neg, int, frac)) = p.number() {
                    g.width = apply_factor(g.width, neg, int, &frac);
                }
            }
            Some(b'/') => {
                p.i += 1;
                if let Some((_, int, _)) = p.number() {
                    if int != 0 {
                        g.width = g.width.div_int(int);
                    }
                }
            }
            _ => break,
        }
    }
    if p.keyword("plus") {
        if let Some((d, o)) = dimen(&mut p, env, true) {
            g.stretch = d;
            g.stretch_order = o;
        }
    }
    if p.keyword("minus") {
        if let Some((d, o)) = dimen(&mut p, env, true) {
            g.shrink = d;
            g.shrink_order = o;
        }
    }
    Some(g)
}

/// Evaluates a dimension (the natural width of [`eval_glue`]).
pub fn eval_dimen(s: &str, env: &dyn LengthEnv) -> Option<Scaled> {
    eval_glue(s, env).map(|g| g.width)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct E;
    impl LengthEnv for E {
        fn register(&self, n: &str) -> Option<Glue> {
            match n {
                "textwidth" => Some(Glue::fixed(Scaled::pt(345))),
                "parskip" => Some(Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::ZERO)),
                _ => None,
            }
        }
        fn em(&self) -> Scaled {
            Scaled::pt(10)
        }
        fn ex(&self) -> Scaled {
            Scaled::from_decimal(4, "30554")
        }
    }

    #[test]
    fn s4_5_lengths() {
        assert_eq!(
            eval_dimen("0.5\\textwidth", &E),
            Some(Scaled::from_decimal(172, "5"))
        );
        assert_eq!(eval_dimen("2em", &E), Some(Scaled::pt(20)));
        assert_eq!(eval_dimen("-1em", &E), Some(Scaled::pt(-10)));
        assert_eq!(
            eval_dimen("\\textwidth-2cm", &E).map(|s| s.0 / 65536),
            Some(288)
        );
        let g = eval_glue("3pt plus 1fil minus 2pt", &E).expect("glue");
        assert_eq!(g.stretch_order, Order::Fil);
        assert_eq!(g.shrink, Scaled::pt(2));
        assert_eq!(
            eval_glue("\\parskip", &E).map(|g| g.stretch),
            Some(Scaled::pt(1))
        );
    }

    // SPEC §4.5 (R7): the syntax stage's unit keywords (token-level parser; syntax cannot
    // depend on layout) and the layout's unit table, which every string-level parser here
    // converts through, name the same absolute units; the font-relative ones are this
    // module's (em, ex, mu) and the glue orders' (fil...).
    #[test]
    fn s4_5_unit_tables_agree() {
        use folio_syntax::ast::Unit as SynUnit;
        let syn: Vec<&str> = SynUnit::KEYWORDS
            .iter()
            .filter(|(_, u)| u.is_absolute())
            .map(|(k, _)| *k)
            .collect();
        let lay: Vec<&str> = folio_layout::Unit::ALL
            .iter()
            .map(|u| u.keyword())
            .collect();
        assert_eq!(syn, lay);
        for (k, u) in SynUnit::KEYWORDS {
            assert_eq!(
                folio_layout::Unit::from_keyword(k).is_some(),
                u.is_absolute(),
                "{k}"
            );
            if u.is_absolute() {
                // the same value through both stages' numbers
                assert_eq!(
                    eval_dimen(&format!("1.5{k}"), &E),
                    Scaled::parse(&format!("1.5{k}"))
                );
            }
        }
        for rel in ["em", "ex", "mu", "fil", "fill", "filll"] {
            assert!(
                SynUnit::from_keyword(rel).is_some_and(|u| !u.is_absolute()),
                "{rel}"
            );
        }
    }
}
