//! Math parameters (TeX's `\thinmuskip`, `\scriptspace`, `\delimiterfactor`,
//! the display skips, ...) with LaTeX's values.

use folio_layout::{Glue, Order, Scaled};

/// Parameters of math layout. [`MathParams::latex`] gives LaTeX's values
/// (`fontmath.ltx`, `latex.ltx`, the class files), independent of the font
/// size except where noted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MathParams {
    /// `\thinmuskip` (3mu), in mu (65536 = 1mu).
    pub thin_mu_skip: Glue,
    /// `\medmuskip` (4mu plus 2mu minus 4mu).
    pub med_mu_skip: Glue,
    /// `\thickmuskip` (5mu plus 5mu).
    pub thick_mu_skip: Glue,
    /// `\scriptspace` (0.5pt).
    pub script_space: Scaled,
    /// `\nulldelimiterspace` (1.2pt).
    pub null_delimiter_space: Scaled,
    /// `\delimiterfactor` (901).
    pub delimiter_factor: i32,
    /// `\delimitershortfall` (5pt).
    pub delimiter_shortfall: Scaled,
    /// `\binoppenalty` (700).
    pub bin_op_penalty: i32,
    /// `\relpenalty` (500).
    pub rel_penalty: i32,
    /// `\mathsurround` (0pt).
    pub math_surround: Scaled,
    /// `\abovedisplayskip` (10pt: 10pt plus 2pt minus 5pt).
    pub above_display_skip: Glue,
    /// `\belowdisplayskip`.
    pub below_display_skip: Glue,
    /// `\abovedisplayshortskip` (10pt: 0pt plus 3pt).
    pub above_display_short_skip: Glue,
    /// `\belowdisplayshortskip` (10pt: 6pt plus 3pt minus 3pt; 11pt and 12pt: 6.5pt plus
    /// 3.5pt minus 3pt).
    pub below_display_short_skip: Glue,
    /// `\predisplaypenalty` (10000).
    pub pre_display_penalty: i32,
    /// `\postdisplaypenalty` (0).
    pub post_display_penalty: i32,
    /// `\baselineskip` (12pt at 10pt) — used for arrays and display rows.
    pub baseline_skip: Glue,
    /// `\lineskip` (1pt).
    pub line_skip: Glue,
    /// `\lineskiplimit` (0pt).
    pub line_skip_limit: Scaled,
    /// `\jot` (3pt): extra space between amsmath display rows.
    pub jot: Scaled,
    /// `\arraycolsep` (5pt).
    pub array_col_sep: Scaled,
    /// `\arraystretch` as a fraction of 65536 (1.0).
    pub array_stretch: i32,
    /// `\ht\strutbox` (0.7`\baselineskip`).
    pub strut_height: Scaled,
    /// `\dp\strutbox` (0.3`\baselineskip`).
    pub strut_depth: Scaled,
    /// `\displayindent` / `\mathindent`-like indentation of displays.
    pub display_indent: Scaled,
}

impl MathParams {
    /// LaTeX's values for a `size`-point class (`10`, `11` or `12`).
    pub fn latex(size: u8) -> MathParams {
        let pt = Scaled::pt;
        let mu = |n: i32| Scaled(n * 65536);
        let (above, short_above, short_below, baseline) = match size {
            11 => (
                Glue::new(pt(11), pt(3), pt(6)),
                Glue::new(pt(0), pt(3), pt(0)),
                // keep: size1x.clo: `6.5\p@ \@plus3.5\p@ \@minus3\p@`
                Glue::new(
                    pt(6) + Scaled::from_decimal(0, "5"),
                    pt(3) + Scaled::from_decimal(0, "5"),
                    pt(3),
                ),
                pt(13) + Scaled::from_decimal(0, "6"),
            ),
            12 => (
                Glue::new(pt(12), pt(3), pt(7)),
                Glue::new(pt(0), pt(3), pt(0)),
                // keep: size1x.clo: `6.5\p@ \@plus3.5\p@ \@minus3\p@`
                Glue::new(
                    pt(6) + Scaled::from_decimal(0, "5"),
                    pt(3) + Scaled::from_decimal(0, "5"),
                    pt(3),
                ),
                pt(14) + Scaled::from_decimal(0, "5"),
            ),
            _ => (
                Glue::new(pt(10), pt(2), pt(5)),
                Glue::new(pt(0), pt(3), pt(0)),
                Glue::new(pt(6), pt(3), pt(3)),
                pt(12),
            ),
        };
        MathParams {
            thin_mu_skip: Glue::fixed(mu(3)),
            med_mu_skip: Glue::new(mu(4), mu(2), mu(4)),
            thick_mu_skip: Glue::new(mu(5), mu(5), Scaled::ZERO),
            script_space: Scaled::from_decimal(0, "5"),
            null_delimiter_space: Scaled::from_decimal(1, "2"),
            delimiter_factor: 901,
            delimiter_shortfall: pt(5),
            bin_op_penalty: 700,
            rel_penalty: 500,
            math_surround: Scaled::ZERO,
            above_display_skip: above,
            below_display_skip: above,
            above_display_short_skip: short_above,
            below_display_short_skip: short_below,
            pre_display_penalty: 10000,
            post_display_penalty: 0,
            baseline_skip: Glue::fixed(baseline),
            line_skip: Glue::fixed(pt(1)),
            line_skip_limit: Scaled::ZERO,
            jot: pt(3),
            array_col_sep: pt(5),
            array_stretch: 65536,
            // keep: \strutbox: .7\baselineskip and .3\baselineskip (TeX's decimal scaling)
            strut_height: baseline.xn_over_d(folio_layout::scaled::round_decimals("7"), 65536),
            strut_depth: baseline.xn_over_d(folio_layout::scaled::round_decimals("3"), 65536),
            display_indent: Scaled::ZERO,
        }
    }

    /// The math parameters a math font package sets (mathptmx's muskips,
    /// ...; [`crate::setup::Setup::params`]).
    #[must_use]
    pub fn with_setup(mut self, setup: Option<&crate::setup::Setup>) -> MathParams {
        let Some(s) = setup else {
            return self;
        };
        let glue = |v: &str| parse_glue(v);
        if let Some(g) = s.param("thinmuskip").and_then(glue) {
            self.thin_mu_skip = g;
        }
        if let Some(g) = s.param("medmuskip").and_then(glue) {
            self.med_mu_skip = g;
        }
        if let Some(g) = s.param("thickmuskip").and_then(glue) {
            self.thick_mu_skip = g;
        }
        let dimen = |v: &str| parse_glue(v).map(|g| g.width);
        if let Some(d) = s.param("scriptspace").and_then(dimen) {
            self.script_space = d;
        }
        if let Some(d) = s.param("nulldelimiterspace").and_then(dimen) {
            self.null_delimiter_space = d;
        }
        if let Some(d) = s.param("delimitershortfall").and_then(dimen) {
            self.delimiter_shortfall = d;
        }
        if let Some(n) = s
            .param("delimiterfactor")
            .and_then(|v| v.trim().parse().ok())
        {
            self.delimiter_factor = n;
        }
        self
    }

    /// `0pt plus 1fil minus 1fil` (TeX's `ss_glue`).
    pub fn ss_glue() -> Glue {
        Glue {
            width: Scaled::ZERO,
            stretch: Scaled::pt(1),
            stretch_order: Order::Fil,
            shrink: Scaled::pt(1),
            shrink_order: Order::Fil,
        }
    }
}

impl Default for MathParams {
    fn default() -> Self {
        MathParams::latex(10)
    }
}

/// A glue as TeX prints it (`4.0mu plus 1.5mu minus 1.0mu`, `0.5pt`,
/// `0.0pt plus 1.0fil`); mu and pt both read as the number in units of 65536.
#[allow(clippy::many_single_char_names)]
fn parse_glue(s: &str) -> Option<Glue> {
    let num = |t: &str| -> Option<(Scaled, Order)> {
        let (v, order) = if let Some(v) = t.strip_suffix("filll") {
            (v, Order::Filll)
        } else if let Some(v) = t.strip_suffix("fill") {
            (v, Order::Fill)
        } else if let Some(v) = t.strip_suffix("fil") {
            (v, Order::Fil)
        } else {
            (
                t.trim_end_matches("mu").trim_end_matches("pt"),
                Order::Normal,
            )
        };
        let (neg, v) = v.strip_prefix('-').map_or((false, v), |r| (true, r));
        let (i, f) = v.split_once('.').unwrap_or((v, ""));
        let x = Scaled::from_decimal(i.parse().ok()?, f);
        Some((if neg { -x } else { x }, order))
    };
    let mut toks = s.split_whitespace();
    let (width, _) = num(toks.next()?)?;
    let mut g = Glue::fixed(width);
    while let Some(k) = toks.next() {
        let (v, o) = num(toks.next()?)?;
        match k {
            "plus" => {
                g.stretch = v;
                g.stretch_order = o;
            }
            "minus" => {
                g.shrink = v;
                g.shrink_order = o;
            }
            _ => return None,
        }
    }
    Some(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_5_package_params_parse() {
        let g = parse_glue("2.5mu plus 1.0mu minus 1.0mu").expect("glue");
        assert_eq!(g.width, Scaled::from_decimal(2, "5"));
        assert_eq!(g.stretch, Scaled::pt(1));
        assert_eq!(
            parse_glue("0.5pt").map(|g| g.width),
            Some(Scaled::from_decimal(0, "5"))
        );
    }
}
