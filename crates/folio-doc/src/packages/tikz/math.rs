//! pgfmath expressions (SPEC §5.11), entry points `eval` and `number`: numbers with
//! optional TeX units, `+ - * / ^`, parentheses, comparisons, `?:`, the common
//! functions and constants, and length registers. A value is a plain number unless a unit or a register occurs in it; then
//! it is a dimension in points, as pgfmath's "units declared" flag says.

/// What an expression can refer to.
pub(crate) trait MathEnv {
    /// A length register (`textwidth`) in points, without backslash.
    fn register(&self, name: &str) -> Option<f64>;
    /// `1em` of the current font, in points.
    fn em(&self) -> f64;
    /// `1ex` of the current font, in points.
    fn ex(&self) -> f64;
}

/// An environment that knows no registers (the builder: `\foreach` lists,
/// `\pgfmathsetmacro`), with Computer Modern's 10pt em and ex.
pub(crate) struct NoEnv;

impl MathEnv for NoEnv {
    fn register(&self, _: &str) -> Option<f64> {
        None
    }
    fn em(&self) -> f64 {
        10.0
    }
    fn ex(&self) -> f64 {
        4.3
    }
}

/// A value: the number and whether it carries a unit (it is then in points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Val {
    pub(crate) v: f64,
    pub(crate) dim: bool,
}

/// Evaluates `s`; `None` if it is not an expression folio understands.
pub(crate) fn eval(s: &str, env: &dyn MathEnv) -> Option<Val> {
    // e-TeX's `\dimexpr .. \relax` is the same arithmetic
    let owned;
    let s = if s.contains("\\dimexpr") || s.contains("\\numexpr") || s.contains("\\relax") {
        owned = s
            .replace("\\dimexpr", "")
            .replace("\\numexpr", "")
            .replace("\\relax", "");
        owned.as_str()
    } else {
        s
    };
    let mut p = P {
        s: s.as_bytes(),
        i: 0,
        env,
    };
    let v = p.cond()?;
    p.ws();
    (p.i >= p.s.len()).then_some(v)
}

/// `s` as a plain number (a dimension counts in points).
pub(crate) fn number(s: &str, env: &dyn MathEnv) -> Option<f64> {
    eval(s, env).map(|v| v.v)
}

/// The points of one TeX unit.
pub(crate) fn unit_pt(u: &str) -> Option<f64> {
    Some(match u {
        "pt" => 1.0,
        "cm" => 72.27 / 2.54,
        "mm" => 72.27 / 25.4,
        "in" => 72.27,
        "bp" => 72.27 / 72.0,
        "pc" => 12.0,
        "dd" => 1238.0 / 1157.0,
        "cc" => 12.0 * 1238.0 / 1157.0,
        "sp" => 1.0 / 65536.0,
        _ => return None,
    })
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
    env: &'a dyn MathEnv,
}

fn val(v: f64) -> Val {
    Val { v, dim: false }
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_str(&mut self, t: &str) -> bool {
        self.ws();
        if self.s[self.i..].starts_with(t.as_bytes()) {
            self.i += t.len();
            true
        } else {
            false
        }
    }

    fn cond(&mut self) -> Option<Val> {
        let c = self.cmp()?;
        if self.eat(b'?') {
            let a = self.cond()?;
            if !self.eat(b':') {
                return None;
            }
            let b = self.cond()?;
            return Some(if c.v == 0.0 { b } else { a });
        }
        Some(c)
    }

    fn cmp(&mut self) -> Option<Val> {
        let a = self.sum()?;
        type Cmp = fn(f64, f64) -> bool;
        let ops: [(&str, Cmp); 6] = [
            ("==", |a, b| (a - b).abs() < 1e-9),
            ("!=", |a, b| (a - b).abs() >= 1e-9),
            ("<=", |a, b| a <= b),
            (">=", |a, b| a >= b),
            ("<", |a, b| a < b),
            (">", |a, b| a > b),
        ];
        for (t, f) in ops {
            if self.eat_str(t) {
                let b = self.sum()?;
                return Some(val(f64::from(u8::from(f(a.v, b.v)))));
            }
        }
        Some(a)
    }

    fn sum(&mut self) -> Option<Val> {
        let mut a = self.product()?;
        loop {
            if self.eat(b'+') {
                let b = self.product()?;
                a = Val {
                    v: a.v + b.v,
                    dim: a.dim || b.dim,
                };
            } else if self.peek() == Some(b'-') {
                self.i += 1;
                let b = self.product()?;
                a = Val {
                    v: a.v - b.v,
                    dim: a.dim || b.dim,
                };
            } else {
                return Some(a);
            }
        }
    }

    fn product(&mut self) -> Option<Val> {
        let mut a = self.unary()?;
        loop {
            if self.eat(b'*') {
                let b = self.unary()?;
                a = Val {
                    v: a.v * b.v,
                    dim: a.dim || b.dim,
                };
            } else if self.eat(b'/') {
                let b = self.unary()?;
                if b.v == 0.0 {
                    return None;
                }
                // a dimension divided by a dimension is a ratio
                a = Val {
                    v: a.v / b.v,
                    dim: a.dim != b.dim && a.dim,
                };
            } else {
                // TeX-style juxtaposition: `2\textwidth`, `0.5\linewidth`
                let save = self.i;
                if self.peek() == Some(b'\\') {
                    if let Some(b) = self.power() {
                        a = Val {
                            v: a.v * b.v,
                            dim: a.dim || b.dim,
                        };
                        continue;
                    }
                }
                self.i = save;
                return Some(a);
            }
        }
    }

    fn unary(&mut self) -> Option<Val> {
        if self.eat(b'-') {
            let v = self.unary()?;
            return Some(Val { v: -v.v, ..v });
        }
        if self.eat(b'+') {
            return self.unary();
        }
        if self.eat(b'!') {
            let v = self.unary()?;
            return Some(val(f64::from(u8::from(v.v == 0.0))));
        }
        self.power()
    }

    fn power(&mut self) -> Option<Val> {
        let a = self.atom()?;
        if self.eat(b'^') {
            let b = self.unary()?;
            return Some(Val {
                v: a.v.powf(b.v),
                dim: a.dim,
            });
        }
        // factorial / degree marker `r` (radians) are rare; not supported
        Some(a)
    }

    fn atom(&mut self) -> Option<Val> {
        match self.peek()? {
            b'(' | b'{' => {
                let close = if self.s[self.i] == b'(' { b')' } else { b'}' };
                self.i += 1;
                let v = self.cond()?;
                if !self.eat(close) {
                    return None;
                }
                Some(self.unit(v))
            }
            b'0'..=b'9' | b'.' => {
                let st = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.')
                {
                    self.i += 1;
                }
                // scientific notation `1e-3`
                if self.i < self.s.len()
                    && matches!(self.s[self.i], b'e' | b'E')
                    && self
                        .s
                        .get(self.i + 1)
                        .is_some_and(|c| c.is_ascii_digit() || *c == b'-' || *c == b'+')
                {
                    self.i += 2;
                    while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                }
                let t = std::str::from_utf8(&self.s[st..self.i]).ok()?;
                let v: f64 = if t == "." { 0.0 } else { t.parse().ok()? };
                Some(self.unit(val(v)))
            }
            b'\\' => {
                self.i += 1;
                let st = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_alphabetic() || self.s[self.i] == b'@')
                {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[st..self.i]).ok()?;
                let v = match name {
                    "pgflinewidth" => 0.4,
                    _ => self.env.register(name)?,
                };
                Some(Val { v, dim: true })
            }
            c if c.is_ascii_alphabetic() => {
                let st = self.i;
                while self.i < self.s.len() && self.s[self.i].is_ascii_alphanumeric() {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[st..self.i]).ok()?.to_string();
                self.function(&name)
            }
            _ => None,
        }
    }

    /// A unit after a number or a parenthesised expression.
    fn unit(&mut self, v: Val) -> Val {
        self.ws();
        let rest = &self.s[self.i..];
        let take = |n: usize| rest.get(n).is_none_or(|c| !c.is_ascii_alphabetic());
        if rest.len() >= 2 && take(2) {
            let u = std::str::from_utf8(&rest[..2]).unwrap_or("");
            let f = match u {
                "em" => Some(self.env.em()),
                "ex" => Some(self.env.ex()),
                _ => unit_pt(u),
            };
            if let Some(f) = f {
                self.i += 2;
                return Val {
                    v: v.v * f,
                    dim: true,
                };
            }
        }
        v
    }

    fn function(&mut self, name: &str) -> Option<Val> {
        let d2r = std::f64::consts::PI / 180.0;
        match name {
            "pi" => return Some(val(std::f64::consts::PI)),
            "e" => return Some(val(std::f64::consts::E)),
            "true" => return Some(val(1.0)),
            "false" => return Some(val(0.0)),
            _ => {}
        }
        let mut args = Vec::new();
        if self.eat(b'(') {
            if !self.eat(b')') {
                loop {
                    args.push(self.cond()?);
                    if self.eat(b')') {
                        break;
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
        } else {
            // `sin 30`: a function applied to the next factor
            args.push(self.power()?);
        }
        let a = |i: usize| args.get(i).map(|v: &Val| v.v);
        let x = a(0)?;
        let v = match (name, args.len()) {
            ("sin", 1) => (x * d2r).sin(),
            ("cos", 1) => (x * d2r).cos(),
            ("tan", 1) => (x * d2r).tan(),
            ("asin", 1) => x.asin() / d2r,
            ("acos", 1) => x.acos() / d2r,
            ("atan", 1) => x.atan() / d2r,
            ("atan2", 2) => x.atan2(a(1)?) / d2r,
            ("sqrt", 1) => x.sqrt(),
            ("abs", 1) => {
                return Some(Val {
                    v: x.abs(),
                    dim: args[0].dim,
                })
            }
            ("exp", 1) => x.exp(),
            ("ln", 1) => x.ln(),
            ("log10", 1) => x.log10(),
            ("log2", 1) => x.log2(),
            ("pow", 2) => x.powf(a(1)?),
            ("mod", 2) => x % a(1)?,
            ("Mod", 2) => x.rem_euclid(a(1)?),
            ("min", _) => args.iter().map(|v| v.v).fold(f64::INFINITY, f64::min),
            ("max", _) => args.iter().map(|v| v.v).fold(f64::NEG_INFINITY, f64::max),
            ("int" | "trunc", 1) => x.trunc(),
            ("round", 1) => x.round(),
            ("floor", 1) => x.floor(),
            ("ceil", 1) => x.ceil(),
            ("deg", 1) => x / d2r,
            ("rad", 1) => x * d2r,
            ("veclen", 2) => x.hypot(a(1)?),
            ("neg", 1) => -x,
            ("sign", 1) => x.signum(),
            ("frac", 1) => x.fract(),
            _ => return None,
        };
        let dim = matches!(name, "min" | "max" | "veclen" | "mod" | "neg") && args[0].dim;
        Some(Val { v, dim })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> f64 {
        number(s, &NoEnv).unwrap_or(f64::NAN)
    }

    // SPEC §5.11: pgfmath arithmetic, units and functions
    #[test]
    fn s5_11_pgfmath_expressions() {
        assert!((ev("1+2*3") - 7.0).abs() < 1e-9);
        assert!((ev("(1+2)*3") - 9.0).abs() < 1e-9);
        assert!((ev("2^3") - 8.0).abs() < 1e-9);
        assert!((ev("-3+1") + 2.0).abs() < 1e-9);
        assert!((ev("sin(30)") - 0.5).abs() < 1e-9);
        assert!((ev("cos 60") - 0.5).abs() < 1e-9);
        assert!((ev("sqrt(16)/2") - 2.0).abs() < 1e-9);
        assert!((ev("1cm") - 28.452_755).abs() < 1e-5);
        assert!((ev("2*1cm") - 56.905_51).abs() < 1e-4);
        assert!((ev("max(1,5,3)") - 5.0).abs() < 1e-9);
        assert!((ev("3>2 ? 4 : 5") - 4.0).abs() < 1e-9);
        assert!((ev("0.5*pi") - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert!(eval("1cm", &NoEnv).is_some_and(|v| v.dim));
        assert!(eval("3", &NoEnv).is_some_and(|v| !v.dim));
        assert!(eval("2+", &NoEnv).is_none());
        assert!(eval("\\textwidth", &NoEnv).is_none());
    }
}
