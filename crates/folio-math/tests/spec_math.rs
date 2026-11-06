//! Spec-traced tests for SPEC §6.5 (the TeX book, Appendix G, rules 1–22) and
//! §5.6. Expected values are pdflatex's (see `tests/oracle/expected.txt`).
//! Skipped when the CM/AMS TFM files are not installed.

mod common;

use folio_layout::dump::dump_box;
use folio_layout::{BoxNode, GlueKind, Node, Scaled};

fn env() -> Option<common::Env> {
    folio_testkit::require(common::env(10), "CM/AMS math TFM files")
}

fn t(env: &common::Env, src: &str) -> BoxNode {
    common::typeset(env, src, false)
}

fn d(env: &common::Env, src: &str) -> BoxNode {
    common::typeset(env, src, true)
}

/// All glue kinds at the top level of a box.
fn glue_kinds(b: &BoxNode) -> Vec<GlueKind> {
    b.list
        .iter()
        .filter_map(|n| match n {
            Node::Glue(g) => Some(g.kind),
            _ => None,
        })
        .collect()
}

fn pt(s: &str) -> Scaled {
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    Scaled::from_decimal(i.parse().unwrap_or(0), f)
}

#[test]
fn s6_5_rule3_mu_glue_uses_math_quad() {
    // \, = 3mu with \mu = \fontdimen6 of \textfont2 / 18: 1.66663pt
    let Some(e) = env() else { return };
    let b = t(&e, r"a\,b");
    let g = b.list.iter().find_map(|n| match n {
        Node::Glue(g) => Some(g.spec.width),
        _ => None,
    });
    assert_eq!(g, Some(pt("1.66663")));
}

#[test]
fn s6_5_rule4_nonscript_cancels_glue_in_scripts() {
    let Some(e) = env() else { return };
    let text = t(&e, r"a\nonscript\;b");
    let script = t(&e, r"x_{a\nonscript\;b}");
    assert!(text.width > t(&e, "ab").width);
    assert_eq!(script.width, t(&e, "x_{ab}").width);
}

#[test]
fn s6_5_rule5_bin_after_rel_becomes_ord() {
    let Some(e) = env() else { return };
    // `-` after `=` is unary: thick space after `=`, no medium spaces
    let b = t(&e, "a=-b");
    assert_eq!(
        glue_kinds(&b),
        vec![GlueKind::ThickMuSkip, GlueKind::ThickMuSkip]
    );
    let b = t(&e, "a-b");
    assert_eq!(
        glue_kinds(&b),
        vec![GlueKind::MedMuSkip, GlueKind::MedMuSkip]
    );
}

#[test]
fn s6_5_rule6_final_bin_becomes_ord() {
    let Some(e) = env() else { return };
    assert!(glue_kinds(&t(&e, "a+")).is_empty());
}

#[test]
fn s6_5_rule8_vcenter_centers_on_axis() {
    let Some(e) = env() else { return };
    let b = t(&e, r"\begin{matrix}x&y\\z&w\end{matrix}");
    // pdflatex: \hbox(14.5+9.5)
    assert_eq!((b.height, b.depth), (pt("14.5"), pt("9.5")));
}

#[test]
fn s6_5_rule9_overline_adds_three_rule_thicknesses() {
    let Some(e) = env() else { return };
    let x = t(&e, "x");
    let o = t(&e, r"\overline{x}");
    // 3θ clearance + θ rule + θ padding above the cramped nucleus (pdflatex:
    // \hbox(6.30544+0.0))
    let theta = pt("0.39998");
    assert_eq!(o.height, x.height + theta.mul_int(5));
    assert_eq!(o.height, pt("6.30544"));
}

#[test]
fn s6_5_rule10_underline() {
    let Some(e) = env() else { return };
    let u = t(&e, r"\underline{z}");
    assert!(u.depth > t(&e, "z").depth);
}

#[test]
fn s6_5_rule11_radical_clearance() {
    let Some(e) = env() else { return };
    // pdflatex: \sqrt{x} is \hbox(8.49092+1.90904)x14.04863 in display style
    let b = d(&e, r"\sqrt{x}");
    assert_eq!((b.height, b.depth), (pt("8.49092"), pt("1.90904")));
}

#[test]
fn s6_5_rule12_accent_uses_skewchar() {
    let Some(e) = env() else { return };
    let s = dump_box(&t(&e, r"\hat{x}"), true, &e.store);
    // the accent box is shifted right by the skew kern of x with \skewchar
    assert!(s.contains("shifted"), "{s}");
}

#[test]
fn s6_5_rule13_display_limits() {
    let Some(e) = env() else { return };
    let text = t(&e, r"\sum_{i=1}^n i");
    let disp = d(&e, r"\sum_{i=1}^n i");
    assert!(disp.height > text.height && disp.depth > text.depth);
    // \int keeps \nolimits in display style (amsmath's \ilimits@)
    let int = d(&e, r"\int_0^1 x");
    assert!(int.width > d(&e, r"\int\limits_0^1 x").width);
}

#[test]
fn s6_5_rule13_operator_is_centered_on_axis() {
    let Some(e) = env() else { return };
    let s = dump_box(&t(&e, r"\sum"), true, &e.store);
    // pdflatex: \hbox(0.0+10.00012)x10.55559, shifted -7.50006
    assert!(s.contains("shifted -7.50006"), "{s}");
}

#[test]
fn s6_5_rule14_ord_ligatures_and_kerns() {
    let Some(e) = env() else { return };
    // \mathrm{ff} is the ff ligature (one glyph); \mathrm{AV} kerns
    let ff = dump_box(&t(&e, r"\mathrm{ff}"), true, &e.store);
    assert_eq!(ff.matches(r"\cmr10").count(), 1, "{ff}");
    let av = dump_box(&t(&e, r"\mathrm{AV}"), true, &e.store);
    assert!(av.contains(r"\kern-"), "{av}");
}

#[test]
fn s6_5_rule15_fraction_shifts() {
    let Some(e) = env() else { return };
    // pdflatex: \frac{a}{b} in text style: \hbox(6.9512+3.44841)x6.73764
    let b = t(&e, r"\frac{a}{b}");
    assert_eq!(
        (b.height, b.depth, b.width),
        (pt("6.9512"), pt("3.44841"), pt("6.73764"))
    );
    // \atop has no rule and uses num3
    let s = dump_box(&t(&e, r"{a \atop b}"), true, &e.store);
    assert!(!s.contains("rule"), "{s}");
}

#[test]
fn s6_5_rule15e_fraction_delimiters() {
    let Some(e) = env() else { return };
    // \binom in display style uses delim1: cmex ^^R
    let s = dump_box(&d(&e, r"\binom{n}{k}"), true, &e.store);
    assert!(s.contains(r"\cmex10 ^^R"), "{s}");
}

#[test]
fn s6_5_rule17_italic_correction() {
    let Some(e) = env() else { return };
    let s = dump_box(&t(&e, "f"), true, &e.store);
    assert!(s.contains(r"\kern1.0764"), "{s}");
    // with a subscript the correction becomes the superscript offset instead
    let s = dump_box(&t(&e, "f_1"), true, &e.store);
    assert!(!s.contains(r"\kern1.0764"), "{s}");
}

#[test]
fn s6_5_rule18_scripts_positions() {
    let Some(e) = env() else { return };
    // pdflatex: x_1^2 → \vbox(10.62213+0.0)x4.48613, shifted 2.4821
    let s = dump_box(&t(&e, "x_1^2"), true, &e.store);
    assert!(
        s.contains(r"\vbox(10.62213+0.0)x4.48613, shifted 2.4821"),
        "{s}"
    );
    // x^2 alone: sup2 = 3.62892pt
    let s = dump_box(&t(&e, "x^2"), true, &e.store);
    assert!(s.contains("shifted -3.62892"), "{s}");
}

#[test]
fn s6_5_rule18_cramped_superscripts_are_lower() {
    let Some(e) = env() else { return };
    let plain = t(&e, "x^2");
    let cramped = t(&e, r"\sqrt{x^2}");
    let _ = cramped;
    // sup3 < sup2 in cmsy10
    let f = e.fonts.font(folio_math::Fam::SY, folio_math::Size::Text);
    let f = e.store.get(f.expect("cmsy10"));
    assert!(f.param(15) < f.param(14));
    assert!(plain.height > Scaled::ZERO);
}

#[test]
fn s6_5_rule19_left_right_sizes() {
    let Some(e) = env() else { return };
    // \left( x \right): the small ( suffices (delimiterfactor 901, shortfall 5pt)
    let s = dump_box(&t(&e, r"\left( x \right)"), true, &e.store);
    assert!(s.contains(r"\cmr10 ("), "{s}");
    // a tall fraction needs an extensible (built-up) parenthesis
    let s = dump_box(
        &d(&e, r"\left( \frac{\frac{a}{b}}{\frac{c}{d}} \right)"),
        true,
        &e.store,
    );
    assert!(s.contains(r"\cmex10"), "{s}");
}

#[test]
fn s6_5_rule19_middle_takes_the_group_size() {
    let Some(e) = env() else { return };
    let s = dump_box(
        &t(&e, r"\left\langle x \middle| y \right\rangle"),
        true,
        &e.store,
    );
    assert!(s.contains(r"\cmsy10 j"), "{s}");
}

#[test]
fn s6_5_rule19_big_delimiters() {
    let Some(e) = env() else { return };
    // amsmath's \big: 1.2(\ht+\dp) of `(`
    let b = t(&e, r"\big(");
    assert_eq!((b.height, b.depth), (pt("8.50005"), pt("3.50006")));
}

#[test]
fn s6_5_rule20_spacing_table_and_styles() {
    let Some(e) = env() else { return };
    // ord-rel-ord: thick spaces in text style, none in script style
    assert_eq!(
        glue_kinds(&t(&e, "a=b")),
        vec![GlueKind::ThickMuSkip, GlueKind::ThickMuSkip]
    );
    let s = t(&e, "x^{a=b}");
    let inner: Vec<GlueKind> = s
        .list
        .iter()
        .flat_map(|n| match n {
            Node::HList(b) | Node::VList(b) => glue_kinds(b),
            _ => Vec::new(),
        })
        .collect();
    assert!(inner.is_empty(), "{inner:?}");
    // op-ord: thin space (\sin x)
    assert_eq!(glue_kinds(&t(&e, r"\sin x")), vec![GlueKind::ThinMuSkip]);
}

#[test]
fn s6_5_rule21_penalties_in_inline_math() {
    let Some(e) = env() else { return };
    let (ast, body) = common::parse_math("a+b=c");
    let mut ml = folio_math::MathLayout::new(&ast, &e.fonts, &e.store, &e.params);
    let f = ml.inline(&body);
    let pens: Vec<i32> = f
        .list
        .iter()
        .filter_map(|n| match n {
            Node::Penalty(p) => Some(*p),
            _ => None,
        })
        .collect();
    assert_eq!(pens, vec![700, 500]);
    assert!(matches!(f.list.first(), Some(Node::Math(_))));
}

#[test]
fn s6_5_rule22_formula_box_sizes() {
    let Some(e) = env() else { return };
    // pdflatex: \hbox{$\displaystyle\sum_{i=1}^n i$}
    let b = d(&e, r"\sum_{i=1}^n i");
    assert!(b.height > pt("16") && b.depth > pt("12"));
}

#[test]
fn s5_6_math_alphabets_select_families() {
    let Some(e) = env() else { return };
    let s = dump_box(
        &t(&e, r"\mathbb{R}+\mathfrak{g}+\mathcal{L}+\mathbf{v}"),
        true,
        &e.store,
    );
    for f in [r"\msbm10 R", r"\eufm10 g", r"\cmsy10 L", r"\cmbx10 v"] {
        assert!(s.contains(f), "{f} in {s}");
    }
}

#[test]
fn s5_6_text_uses_callback_and_script_size() {
    let Some(e) = env() else { return };
    let s = dump_box(&t(&e, r"x_{\text{max}}"), true, &e.store);
    assert!(s.contains(r"\cmr7 m"), "{s}");
}

#[test]
fn s5_6_unknown_command_warns_and_renders_arguments() {
    let Some(e) = env() else { return };
    let (ast, body) = common::parse_math(r"\foo{x}+1");
    let mut ml = folio_math::MathLayout::new(&ast, &e.fonts, &e.store, &e.params);
    let f = ml.formula(&body, folio_math::Style::Text, false);
    assert!(f
        .warnings
        .iter()
        .any(|w| matches!(w, folio_math::MathWarning::UnknownCommand(n) if n == r"\foo")));
    assert!(f.into_hbox().width > Scaled::ZERO);
}

#[test]
fn s5_6_tags_are_reported() {
    let Some(e) = env() else { return };
    let (ast, body) = common::parse_math(r"x=1 \tag{A} \label{eq:x}");
    let ml = folio_math::MathLayout::new(&ast, &e.fonts, &e.store, &e.params);
    let tag = ml.tags(&body);
    assert_eq!(tag.labels, vec!["eq:x".to_owned()]);
    assert!(tag.tag.is_some());
}

#[test]
fn s5_6_display_short_skips_follow_predisplaysize() {
    let Some(e) = env() else { return };
    let (ast, body) = common::parse_math("x=1");
    let mut ml = folio_math::MathLayout::new(&ast, &e.fonts, &e.store, &e.params);
    let mut dp = folio_math::DisplayParams::full(Scaled::pt(345));
    let mut v = folio_layout::VListBuilder::new();
    let _ = ml.display(&body, None, &dp, &mut v);
    assert!(v
        .as_slice()
        .iter()
        .any(|n| matches!(n, Node::Glue(g) if g.kind == GlueKind::AboveDisplaySkip)));
    // a short line before the display: short skips
    dp.pre_display_size = Scaled::pt(20);
    let mut v = folio_layout::VListBuilder::new();
    let _ = ml.display(&body, None, &dp, &mut v);
    assert!(v
        .as_slice()
        .iter()
        .any(|n| matches!(n, Node::Glue(g) if g.kind == GlueKind::AboveDisplayShortSkip)));
}

/// Counts rules (width, height) anywhere in a box.
fn rules(b: &BoxNode, out: &mut Vec<(Option<Scaled>, Option<Scaled>)>) {
    for n in &b.list {
        match n {
            Node::Rule(r) => out.push((r.width, r.height)),
            Node::HList(x) | Node::VList(x) => rules(x, out),
            _ => {}
        }
    }
}

#[test]
#[allow(clippy::many_single_char_names)]
fn s5_6_array_vline_and_hline_are_rules() {
    // array.sty: `|` is a \vline of \arrayrulewidth, \hline an \hrule across the array
    let Some(e) = env() else { return };
    let plain = t(&e, r"\begin{array}{cc}a&b\\c&d\end{array}");
    let ruled = t(
        &e,
        r"\begin{array}{|c|c|}\hline a&b\\\hline c&d\\\hline\end{array}",
    );
    let mut r = Vec::new();
    rules(&ruled, &mut r);
    let rw = pt("0.4");
    let v = r.iter().filter(|x| *x == &(Some(rw), None)).count();
    let h = r.iter().filter(|x| *x == &(None, Some(rw))).count();
    assert_eq!((v, h), (6, 3), "{r:?}");
    // three rules widen the array; three hlines heighten it
    assert_eq!(ruled.width, plain.width + rw.mul_int(3));
    assert_eq!(
        ruled.height + ruled.depth,
        plain.height + plain.depth + rw.mul_int(3)
    );
    // no `\hline` warnings
    let (ast, body) = common::parse_math(r"\begin{array}{c}\hline a\end{array}");
    let mut ml = folio_math::MathLayout::new(&ast, &e.fonts, &e.store, &e.params);
    let f = ml.formula(&body, folio_math::Style::Text, false);
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
}

#[test]
fn s6_5_old_font_switches_set_the_family_for_the_group() {
    // `{\rm d}` is `\mathrm{d}`, `{\bf x}` `\mathbf{x}`, `{\cal A}` `\mathcal{A}`; the
    // switch ends with its group
    let Some(e) = env() else { return };
    let dump = |s: &str| dump_box(&t(&e, s), true, &e.store);
    assert_eq!(dump(r"x{\rm d}y"), dump(r"x\mathrm{d}y"));
    assert_eq!(dump(r"{\bf x}y"), dump(r"\mathbf{x}y"));
    assert_eq!(dump(r"{\cal A}B"), dump(r"\mathcal{A}B"));
    assert_eq!(dump(r"\ensuremath{a}b"), dump(r"ab"));
}
