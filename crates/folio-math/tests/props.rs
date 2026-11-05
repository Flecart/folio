//! Property tests (ENGINEERING.md): math layout never panics on any math
//! AST the parser produces, and box dimensions stay finite (SPEC §6.5).

mod common;

use folio_layout::{BoxNode, Node, Scaled};
use folio_math::{MathLayout, Style};
use proptest::prelude::*;

const ATOMS: &[&str] = &[
    "x",
    "1",
    "+",
    "-",
    "=",
    "(",
    ")",
    "[",
    "]",
    "|",
    ",",
    ".",
    "/",
    "'",
    r"\alpha",
    r"\sum",
    r"\int",
    r"\infty",
    r"\leq",
    r"\to",
    r"\cdot",
    r"\langle",
    r"\rangle",
    r"\{",
    r"\}",
    r"\ldots",
    r"\cdots",
    r"\dots",
    r"\,",
    r"\quad",
    r"\!",
    r"\sin",
    r"\lim",
    r"\nabla",
    r"\displaystyle",
    r"\scriptstyle",
    r"\limits",
    r"\nolimits",
    r"\over",
    r"\atop",
    "&",
    r"\\",
    r"\mathbb{R}",
    r"\neq",
    r"\notin",
    r"\cong",
    r"\mapsto",
    r"\vdots",
    r"\ddots",
    r"\big(",
    r"\Bigr]",
    r"\kern-3pt",
    r"\mkern2mu",
    r"\hspace{1pt}",
    "{}",
    r"\phantom{x}",
    r"\smash{y}",
    r"\text{ab}",
    r"\hat{x}",
    r"\hat{\hat{x}}",
    r"\overline{x}",
    r"\boxed{x}",
    r"\foo",
];

const WRAPS: &[&str] = &[
    "{{{}}}",
    r"\frac{{{}}}{{x}}",
    r"\sqrt{{{}}}",
    r"\sqrt[{{}}]{{y}}",
    "{{}}^{{2}}",
    "x_{{{}}}",
    r"\left( {} \right)",
    r"\left. {} \middle| y \right.",
    r"\mathrm{{{}}}",
    r"\operatorname{{{}}}",
    r"\overset{{{}}}{{=}}",
    r"\begin{{pmatrix}} {} & a \\ b \end{{pmatrix}}",
    r"\begin{{cases}} {} \\ x \end{{cases}}",
    r"\begin{{aligned}} a &= {} \end{{aligned}}",
    r"\binom{{{}}}{{k}}",
    r"\xrightarrow{{{}}}",
    r"\overrightarrow{{{}}}",
    r"\underbrace{{{}}}_{{n}}",
    r"\substack{{{} \\ i}}",
];

fn formula() -> impl Strategy<Value = String> {
    let leaf = prop::sample::select(ATOMS).prop_map(str::to_owned);
    leaf.prop_recursive(5, 48, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 1..4).prop_map(|v| v.join(" ")),
            (prop::sample::select(WRAPS), inner).prop_map(|(w, x)| w
                .replacen("{}", &x, 1)
                .replace("{{", "{")
                .replace("}}", "}")),
        ]
    })
}

fn finite(b: &BoxNode) -> bool {
    let ok = |s: Scaled| s.0.abs() <= Scaled::MAX_DIMEN.0;
    ok(b.width)
        && ok(b.height)
        && ok(b.depth)
        && b.list.iter().all(|n| match n {
            Node::HList(x) | Node::VList(x) => finite(x),
            _ => true,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn s6_5_layout_never_panics_and_is_finite(src in formula(), display in any::<bool>()) {
        let Some(env) = common::env(10) else { return Ok(()); };
        let b = common::typeset(&env, &src, display);
        prop_assert!(finite(&b), "{src}");
    }

    #[test]
    fn s6_5_arbitrary_math_text_never_panics(src in "[ -~]{0,40}") {
        let Some(env) = common::env(10) else { return Ok(()); };
        let (ast, body) = common::parse_math(&src);
        let mut ml = MathLayout::new(&ast, &env.fonts, &env.store, &env.params);
        let f = ml.formula(&body, Style::Text, false);
        prop_assert!(finite(&f.into_hbox()));
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// SPEC §5.6: the amsmath display environments never panic and give
    /// finite rows.
    #[test]
    fn s5_6_align_never_panics(cells in prop::collection::vec(formula(), 1..6),
                               env_ix in 0usize..5, width in 50i32..500) {
        let Some(env) = common::env(10) else { return Ok(()); };
        let names = ["align", "gather", "multline", "flalign", "align*"];
        let name = names[env_ix];
        let mut body = String::new();
        for (k, c) in cells.iter().enumerate() {
            if k > 0 {
                body.push_str(if k % 2 == 1 { " & " } else { r" \\ " });
            }
            body.push_str(c);
        }
        let src = format!("\\usepackage{{amsmath,amssymb}}\\begin{{{name}}}{body}\\end{{{name}}}");
        let (_sm, ast, _d) = folio_syntax::parse_str(&src);
        let Some(b) = ast.root_children().iter().find_map(|&n| match ast.kind(n) {
            folio_syntax::NodeKind::Environment(e) => Some(e.body.clone()),
            _ => None,
        }) else { return Ok(()); };
        let mut ml = MathLayout::new(&ast, &env.fonts, &env.store, &env.params);
        let rows = ml.align_rows(&b);
        let numbers: Vec<Option<BoxNode>> = rows
            .iter()
            .map(|_| Some(BoxNode { width: Scaled::pt(12), height: Scaled::pt(7), ..BoxNode::default() }))
            .collect();
        let dp = folio_math::DisplayParams::full(Scaled::pt(width));
        let mut v = folio_layout::VListBuilder::new();
        let mut inter = |_: &[folio_syntax::NodeId], _: &mut folio_layout::VListBuilder| {};
        let kind = folio_math::AlignKind::from_env(name).expect("kind");
        let _ = ml.align(kind, &rows, &numbers, &dp, &mut v, &mut inter);
        for n in v.finish() {
            if let Node::HList(x) | Node::VList(x) = n {
                prop_assert!(finite(&x));
            }
        }
    }
}
