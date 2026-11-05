//! Snapshot tests of box dumps (SPEC §6.5). Review changes to the `.snap`
//! files like code: they are TeX's boxes (they match pdflatex's `\showbox`).

mod common;

use folio_layout::dump::dump_box;

fn snap(src: &str, display: bool) -> Option<String> {
    let env = common::env(10)?;
    let b = common::typeset(&env, src, display);
    Some(dump_box(&b, true, &env.store))
}

macro_rules! box_snapshot {
    ($name:ident, $src:expr, $display:expr) => {
        #[test]
        fn $name() {
            let Some(dump) = folio_testkit::require(snap($src, $display), "CM/AMS math TFM files")
            else {
                return;
            };
            insta::assert_snapshot!(dump);
        }
    };
}

box_snapshot!(s6_5_snapshot_scripts, "x_i^2+f'(x)", false);
box_snapshot!(
    s6_5_snapshot_fraction_display,
    r"\frac{1}{2}+\binom{n}{k}",
    true
);
box_snapshot!(s6_5_snapshot_radical, r"\sqrt[3]{x^2+y^2}", false);
box_snapshot!(
    s6_5_snapshot_left_right,
    r"\left( \frac{a}{b} \middle| c \right)",
    true
);
box_snapshot!(
    s6_5_snapshot_operators,
    r"\sum_{i=1}^n \int_0^1 \lim_{x\to 0}",
    true
);
box_snapshot!(
    s6_5_snapshot_accents,
    r"\hat{x}+\widehat{xyz}+\hat{\bar{y}}",
    false
);
box_snapshot!(
    s6_5_snapshot_matrix,
    r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
    false
);
box_snapshot!(
    s6_5_snapshot_cases,
    r"\begin{cases} x & x>0 \\ -x & \text{else} \end{cases}",
    false
);
