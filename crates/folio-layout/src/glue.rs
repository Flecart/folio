//! Glue specifications and glue setting (SPEC §6.1).

use crate::scaled::Scaled;
use std::fmt;

/// The order of infinity of a glue component (`normal`, `fil`, `fill`, `filll`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Order {
    /// Finite.
    #[default]
    Normal = 0,
    /// First-order infinity (`fil`).
    Fil = 1,
    /// Second-order infinity (`fill`).
    Fill = 2,
    /// Third-order infinity (`filll`).
    Filll = 3,
}

impl Order {
    /// All orders, from finite to `filll`.
    pub const ALL: [Order; 4] = [Order::Normal, Order::Fil, Order::Fill, Order::Filll];

    /// Index 0..=3.
    pub fn index(self) -> usize {
        self as usize
    }

    fn suffix(self) -> &'static str {
        match self {
            Order::Normal => "",
            Order::Fil => "fil",
            Order::Fill => "fill",
            Order::Filll => "filll",
        }
    }
}

/// A glue specification: natural width plus stretch and shrink components.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Glue {
    /// Natural width.
    pub width: Scaled,
    /// Stretchability.
    pub stretch: Scaled,
    /// Shrinkability.
    pub shrink: Scaled,
    /// Order of infinity of the stretch component.
    pub stretch_order: Order,
    /// Order of infinity of the shrink component.
    pub shrink_order: Order,
}

impl Glue {
    /// Zero glue (`\z@skip`).
    pub const ZERO: Glue = Glue {
        width: Scaled::ZERO,
        stretch: Scaled::ZERO,
        shrink: Scaled::ZERO,
        stretch_order: Order::Normal,
        shrink_order: Order::Normal,
    };

    /// Rigid glue of the given width.
    pub fn fixed(width: Scaled) -> Glue {
        Glue {
            width,
            ..Glue::ZERO
        }
    }

    /// Finite glue `width plus stretch minus shrink`.
    pub fn new(width: Scaled, stretch: Scaled, shrink: Scaled) -> Glue {
        Glue {
            width,
            stretch,
            shrink,
            ..Glue::ZERO
        }
    }

    /// `0pt plus 1fil` (`\hfil`, `\vfil`, `\parfillskip`).
    pub fn fil() -> Glue {
        Glue {
            stretch: Scaled::pt(1),
            stretch_order: Order::Fil,
            ..Glue::ZERO
        }
    }

    /// `0pt plus 1fill`.
    pub fn fill() -> Glue {
        Glue {
            stretch: Scaled::pt(1),
            stretch_order: Order::Fill,
            ..Glue::ZERO
        }
    }

    /// Is this exactly zero glue?
    pub fn is_zero(&self) -> bool {
        *self == Glue::ZERO
    }

    /// Replaces infinite shrinkability with finite shrinkability (TeX's
    /// `finite_shrink`, §826). Returns `true` if a change was made.
    pub fn make_shrink_finite(&mut self) -> bool {
        if self.shrink_order != Order::Normal && self.shrink != Scaled::ZERO {
            self.shrink_order = Order::Normal;
            true
        } else {
            false
        }
    }
}

/// Prints like TeX's `print_spec` (§178) with unit `pt`.
impl fmt::Display for Glue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.width)?;
        if self.stretch != Scaled::ZERO {
            write!(f, " plus {}", self.stretch)?;
            f.write_str(if self.stretch_order == Order::Normal {
                "pt"
            } else {
                self.stretch_order.suffix()
            })?;
        }
        if self.shrink != Scaled::ZERO {
            write!(f, " minus {}", self.shrink)?;
            f.write_str(if self.shrink_order == Order::Normal {
                "pt"
            } else {
                self.shrink_order.suffix()
            })?;
        }
        Ok(())
    }
}

/// Whether the glue of a box is stretched, shrunk, or at natural size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlueSign {
    /// Glue at its natural width.
    #[default]
    Natural,
    /// Glue is stretched.
    Stretching,
    /// Glue is shrunk.
    Shrinking,
}

/// The glue setting of a packed box (TeX's `glue_sign`, `glue_order`,
/// `glue_set`).
///
/// TeX stores the glue ratio as a floating-point number. Folio stores it as
/// an exact rational `num/den` (both in sp), so the amount each glue item
/// receives is computed with integer arithmetic (SPEC §6.1, D-008).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlueSet {
    /// Stretching, shrinking or natural.
    pub sign: GlueSign,
    /// Which order of infinity takes part.
    pub order: Order,
    /// Numerator of the ratio: the excess (or deficit) to distribute.
    pub num: i64,
    /// Denominator of the ratio: the total stretch (or shrink) of `order`.
    pub den: i64,
}

impl GlueSet {
    /// Natural setting.
    pub const NATURAL: GlueSet = GlueSet {
        sign: GlueSign::Natural,
        order: Order::Normal,
        num: 0,
        den: 1,
    };

    /// The ratio as a float, for display only.
    pub fn ratio_f64(&self) -> f64 {
        if self.den == 0 {
            0.0
        } else {
            #[allow(clippy::cast_precision_loss)] // keep: display only
            let r = self.num as f64 / self.den as f64;
            r
        }
    }

    /// The signed amount by which a glue item with the given stretch/shrink
    /// is changed. Uses round-half-away-from-zero on the exact rational.
    pub fn adjustment(&self, glue: &Glue) -> Scaled {
        match self.sign {
            GlueSign::Stretching if glue.stretch_order == self.order => {
                Scaled(rounded_ratio(i64::from(glue.stretch.0), self.num, self.den))
            }
            GlueSign::Shrinking if glue.shrink_order == self.order => {
                -Scaled(rounded_ratio(i64::from(glue.shrink.0), self.num, self.den))
            }
            _ => Scaled::ZERO,
        }
    }

    /// The set width of a glue item.
    pub fn set_width(&self, glue: &Glue) -> Scaled {
        glue.width + self.adjustment(glue)
    }

    /// The cumulative adjustment for a running total of stretch (or shrink)
    /// in this box's order. The PDF writer positions glue by cumulative
    /// totals, as TeX's `hlist_out` does, so rounding errors never add up.
    pub fn cumulative(&self, total: i64) -> i64 {
        match self.sign {
            GlueSign::Natural => 0,
            GlueSign::Stretching => i64::from(rounded_ratio(total, self.num, self.den)),
            GlueSign::Shrinking => -i64::from(rounded_ratio(total, self.num, self.den)),
        }
    }
}

/// `round(a * num / den)`, half away from zero, saturating to `i32`.
fn rounded_ratio(a: i64, num: i64, den: i64) -> i32 {
    if den == 0 {
        return 0;
    }
    let p = i128::from(a) * i128::from(num);
    let d = i128::from(den);
    let q = if (p >= 0) == (d > 0) {
        (p.abs() + d.abs() / 2) / d.abs()
    } else {
        -((p.abs() + d.abs() / 2) / d.abs())
    };
    q.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §6.1: glue with stretch/shrink orders.
    #[test]
    fn s6_1_glue_prints_like_tex() {
        let g = Glue::new(
            Scaled::from_decimal(3, "33333"),
            Scaled::from_decimal(1, "66666"),
            Scaled::from_decimal(1, "11111"),
        );
        assert_eq!(g.to_string(), "3.33333 plus 1.66666pt minus 1.11111pt");
        assert_eq!(Glue::fil().to_string(), "0.0 plus 1.0fil");
    }

    #[test]
    fn s6_1_glue_set_only_affects_matching_order() {
        let gs = GlueSet {
            sign: GlueSign::Stretching,
            order: Order::Fil,
            num: 10,
            den: 1,
        };
        assert_eq!(
            gs.adjustment(&Glue::new(Scaled::ZERO, Scaled::pt(5), Scaled::ZERO)),
            Scaled::ZERO
        );
        assert_eq!(gs.adjustment(&Glue::fil()), Scaled(10 * 65536));
    }
}
