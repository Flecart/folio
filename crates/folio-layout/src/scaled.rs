//! Fixed-point dimensions in scaled points (SPEC §6.1).
//!
//! One scaled point (sp) is 1/65536 pt. All layout arithmetic is done on
//! [`Scaled`] values with TeX's integer rules (TeX: The Program §99–§108), so
//! results are bit-for-bit identical on every platform.

use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// A dimension in scaled points (1 pt = 65536 sp).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[must_use]
pub struct Scaled(pub i32);

/// `unity`: one point.
pub const UNITY: i32 = 0x1_0000;

/// TeX's `inf_bad`: the badness of an infinitely bad box.
pub const INF_BAD: i32 = 10_000;

/// TeX's `inf_penalty`: a penalty that forbids a break.
pub const INF_PENALTY: i32 = 10_000;

/// TeX's `eject_penalty`: a penalty that forces a break.
pub const EJECT_PENALTY: i32 = -10_000;

/// TeX's `awful_bad` (2^30 − 1).
pub const AWFUL_BAD: i32 = 0o7_777_777_777;

/// Units of measure accepted by [`Scaled::from_unit`] (SPEC §4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Printer's point (the TeX `pt`).
    Pt,
    /// Big (PostScript) point, 1/72 in.
    Bp,
    /// Millimetre.
    Mm,
    /// Centimetre.
    Cm,
    /// Inch.
    In,
    /// Pica, 12 pt.
    Pc,
    /// Didot point.
    Dd,
    /// Cicero, 12 dd.
    Cc,
    /// Scaled point.
    Sp,
}

impl Unit {
    /// The conversion ratio `num/denom` to points, as in TeX §458.
    fn ratio(self) -> Option<(i32, i32)> {
        match self {
            Unit::Pt | Unit::Sp => None,
            Unit::In => Some((7227, 100)),
            Unit::Pc => Some((12, 1)),
            Unit::Cm => Some((7227, 254)),
            Unit::Mm => Some((7227, 2540)),
            Unit::Bp => Some((7227, 7200)),
            Unit::Dd => Some((1238, 1157)),
            Unit::Cc => Some((14856, 1157)),
        }
    }

    /// Every unit, in TeX's order (§458).
    pub const ALL: [Unit; 9] = [
        Unit::Pt,
        Unit::Bp,
        Unit::Mm,
        Unit::Cm,
        Unit::In,
        Unit::Pc,
        Unit::Dd,
        Unit::Cc,
        Unit::Sp,
    ];

    /// The unit's keyword (`pt`, `bp`, ...).
    pub const fn keyword(self) -> &'static str {
        match self {
            Unit::Pt => "pt",
            Unit::Bp => "bp",
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::In => "in",
            Unit::Pc => "pc",
            Unit::Dd => "dd",
            Unit::Cc => "cc",
            Unit::Sp => "sp",
        }
    }

    /// Parses a unit keyword (`pt`, `bp`, ...). Case-sensitive (lowercase).
    pub fn from_keyword(s: &str) -> Option<Unit> {
        Self::ALL.into_iter().find(|u| u.keyword() == s)
    }
}

impl Scaled {
    /// Zero.
    pub const ZERO: Scaled = Scaled(0);
    /// TeX's `max_dimen` (2^30 − 1 sp, about 16383.99998 pt).
    pub const MAX_DIMEN: Scaled = Scaled(0o7_777_777_777);

    /// `n` whole points.
    pub const fn pt(n: i32) -> Scaled {
        Scaled(n * UNITY)
    }

    /// The raw value in scaled points.
    pub const fn sp(self) -> i32 {
        self.0
    }

    /// Converts a decimal number of points, given as an integer part and
    /// decimal digits, with TeX's `round_decimals` (§102). For example
    /// `Scaled::from_decimal(3, "33333")` is 3.33333 pt.
    pub fn from_decimal(int_part: i32, digits: &str) -> Scaled {
        Scaled(int_part * UNITY + round_decimals(digits))
    }

    /// Converts `int_part.digits` in `unit` to scaled points with TeX's
    /// exact rules (§453–§458). Values beyond `max_dimen` are clamped.
    pub fn from_unit(int_part: i32, digits: &str, unit: Unit) -> Scaled {
        let frac = round_decimals(digits);
        match unit {
            Unit::Sp => Scaled(int_part),
            Unit::Pt => Scaled(int_part.saturating_mul(UNITY).saturating_add(frac)),
            _ => {
                let (num, denom) = unit.ratio().unwrap_or((1, 1));
                let (mut v, rem) = xn_over_d_rem(int_part, num, denom);
                let f = (i64::from(num) * i64::from(frac) + i64::from(UNITY) * i64::from(rem))
                    / i64::from(denom);
                v = v.saturating_add((f / i64::from(UNITY)) as i32);
                let f = (f % i64::from(UNITY)) as i32;
                Scaled(
                    v.saturating_mul(UNITY)
                        .saturating_add(f)
                        .min(Scaled::MAX_DIMEN.0),
                )
            }
        }
    }

    /// Parses a dimension such as `12pt`, `-0.5in` or `3.33333 pt`.
    pub fn parse(s: &str) -> Option<Scaled> {
        let s = s.trim();
        let split = s.find(|c: char| c.is_ascii_alphabetic())?;
        let (num, unit) = s.split_at(split);
        let unit = Unit::from_keyword(unit.trim())?;
        let num = num.trim();
        let (neg, num) = match num.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, num.strip_prefix('+').unwrap_or(num)),
        };
        let (int, frac) = match num.split_once(['.', ',']) {
            Some((i, f)) => (i, f),
            None => (num, ""),
        };
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let int: i32 = if int.is_empty() { 0 } else { int.parse().ok()? };
        let v = Scaled::from_unit(int, frac, unit);
        Some(if neg { -v } else { v })
    }

    /// The value in points as a float (for display and the PDF writer only;
    /// never used for layout decisions).
    pub fn to_pt_f64(self) -> f64 {
        f64::from(self.0) / f64::from(UNITY)
    }

    /// TeX's `x_over_n`: division truncated towards zero.
    pub fn div_int(self, n: i32) -> Scaled {
        if n == 0 {
            Scaled(0)
        } else {
            Scaled(self.0 / n)
        }
    }

    /// TeX's `nx_plus_y` with `y = 0`, saturating at `max_dimen`.
    pub fn mul_int(self, n: i32) -> Scaled {
        let v = i64::from(self.0) * i64::from(n);
        Scaled(v.clamp(
            -i64::from(Scaled::MAX_DIMEN.0),
            i64::from(Scaled::MAX_DIMEN.0),
        ) as i32)
    }

    /// TeX's `xn_over_d(x, n, d)`: `x*n/d` truncated towards zero.
    pub fn xn_over_d(self, n: i32, d: i32) -> Scaled {
        Scaled(xn_over_d_rem(self.0, n, d).0)
    }

    /// The larger of two dimensions.
    pub fn max(self, other: Scaled) -> Scaled {
        if self >= other {
            self
        } else {
            other
        }
    }

    /// The smaller of two dimensions.
    pub fn min(self, other: Scaled) -> Scaled {
        if self <= other {
            self
        } else {
            other
        }
    }

    /// Absolute value.
    pub fn abs(self) -> Scaled {
        Scaled(self.0.wrapping_abs())
    }
}

#[allow(clippy::many_single_char_names)] // keep: TeX §107 names
/// `xn_over_d` returning `(quotient, remainder)` (both with the sign of `x`).
fn xn_over_d_rem(x: i32, n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        return (0, 0);
    }
    let t = i64::from(x).abs() * i64::from(n);
    let q = t / i64::from(d);
    let r = t % i64::from(d);
    let q = q.clamp(-i64::from(i32::MAX), i64::from(i32::MAX)) as i32;
    if x >= 0 {
        (q, r as i32)
    } else {
        (-q, -(r as i32))
    }
}

/// TeX's `round_decimals` (§102): converts decimal digits `.d1d2...` to a
/// fraction of `unity`, correctly rounded. Only the first 17 digits matter.
pub fn round_decimals(digits: &str) -> i32 {
    let ds: Vec<i32> = digits
        .bytes()
        .take(17)
        .map(|b| i32::from(b.wrapping_sub(b'0')) % 10)
        .collect();
    let mut a: i32 = 0;
    for &d in ds.iter().rev() {
        a = (a + d * 0x2_0000) / 10;
    }
    (a + 1) / 2
}

/// TeX's `badness(t, s)` (§108): approximately 100(t/s)^3, capped at
/// [`INF_BAD`].
pub fn badness(t: Scaled, s: Scaled) -> i32 {
    let (t, s) = (t.0, s.0);
    if t == 0 {
        return 0;
    }
    if s <= 0 {
        return INF_BAD;
    }
    let r: i32 = if t <= 7_230_584 {
        (t * 297) / s
    } else if s >= 1_663_497 {
        t / (s / 297)
    } else {
        t
    };
    if r > 1290 {
        INF_BAD
    } else {
        (r * r * r + 0o400_000) / 0o1_000_000
    }
}

impl Add for Scaled {
    type Output = Scaled;
    fn add(self, rhs: Scaled) -> Scaled {
        Scaled(self.0.wrapping_add(rhs.0))
    }
}

impl Sub for Scaled {
    type Output = Scaled;
    fn sub(self, rhs: Scaled) -> Scaled {
        Scaled(self.0.wrapping_sub(rhs.0))
    }
}

impl Neg for Scaled {
    type Output = Scaled;
    fn neg(self) -> Scaled {
        Scaled(self.0.wrapping_neg())
    }
}

impl AddAssign for Scaled {
    fn add_assign(&mut self, rhs: Scaled) {
        *self = *self + rhs;
    }
}

impl SubAssign for Scaled {
    fn sub_assign(&mut self, rhs: Scaled) {
        *self = *self - rhs;
    }
}

impl std::iter::Sum for Scaled {
    fn sum<I: Iterator<Item = Scaled>>(iter: I) -> Scaled {
        iter.fold(Scaled::ZERO, |a, b| a + b)
    }
}

/// Prints like TeX's `print_scaled` (§103): at most five decimals, at least one.
impl fmt::Display for Scaled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = i64::from(self.0);
        if s < 0 {
            f.write_str("-")?;
            s = -s;
        }
        write!(f, "{}.", s / i64::from(UNITY))?;
        let mut s = 10 * (s % i64::from(UNITY)) + 5;
        let mut delta: i64 = 10;
        loop {
            if delta > i64::from(UNITY) {
                s += 0o100_000 - 50_000; // keep: round the last digit
            }
            write!(f, "{}", s / i64::from(UNITY))?;
            s = 10 * (s % i64::from(UNITY));
            delta *= 10;
            if s <= delta {
                break;
            }
        }
        Ok(())
    }
}

impl fmt::Debug for Scaled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}pt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §6.1: fixed-point arithmetic with TeX's rules.
    #[test]
    fn s6_1_print_scaled_matches_tex() {
        assert_eq!(Scaled::pt(12).to_string(), "12.0");
        assert_eq!(Scaled(218_453).to_string(), "3.33333");
        assert_eq!(Scaled(-UNITY / 2).to_string(), "-0.5");
        assert_eq!(Scaled(1).to_string(), "0.00002");
        assert_eq!(Scaled::from_decimal(3, "33333").0, 218_453);
    }

    #[test]
    fn s6_1_units_follow_tex_conversion() {
        // keep: 1in = 72.27pt exactly as TeX computes it.
        assert_eq!(Scaled::parse("1in"), Some(Scaled(4_736_286)));
        assert_eq!(Scaled::parse("1bp"), Some(Scaled(65_781)));
        assert_eq!(Scaled::parse("345pt"), Some(Scaled::pt(345)));
        assert_eq!(Scaled::parse("-0.5pt"), Some(Scaled(-32_768)));
        assert_eq!(Scaled::parse("10mm"), Some(Scaled(1_864_679)));
        assert_eq!(Scaled::parse("3 furlongs"), None);
    }

    #[test]
    fn s6_1_badness_matches_tex_table() {
        assert_eq!(badness(Scaled(0), Scaled(0)), 0);
        assert_eq!(badness(Scaled::pt(1), Scaled(0)), INF_BAD);
        assert_eq!(badness(Scaled::pt(1), Scaled::pt(1)), 100);
        assert_eq!(badness(Scaled::pt(1), Scaled::pt(2)), 12);
        assert_eq!(badness(Scaled::pt(3), Scaled::pt(1)), 2698);
        assert_eq!(badness(Scaled::pt(5), Scaled::pt(1)), INF_BAD);
    }

    #[test]
    fn s6_1_xn_over_d_truncates_towards_zero() {
        assert_eq!(Scaled(7).xn_over_d(3, 2), Scaled(10));
        assert_eq!(Scaled(-7).xn_over_d(3, 2), Scaled(-10));
    }
}
