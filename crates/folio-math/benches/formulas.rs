//! Typesetting 1000 formulas (parse once, then build + Appendix G).
use criterion::{criterion_group, criterion_main, Criterion};
use folio_layout::{FontStore, KpseResolver};
use folio_math::{MathConfig, MathFonts, MathLayout, MathParams, Style};
use folio_syntax::NodeKind;

const FORMULAS: &[&str] = &[
    r"x^2+y^2=z^2",
    r"\frac{a}{b}+\sqrt{x}",
    r"\sum_{i=1}^n \frac{1}{i^2} = \frac{\pi^2}{6}",
    r"\int_0^\infty e^{-x^2}\,dx=\frac{\sqrt\pi}{2}",
    r"\left( \frac{a+b}{c} \right)^2",
    r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
    r"f(x)=\begin{cases} x & x>0 \\ -x & \text{otherwise} \end{cases}",
    r"\lim_{n\to\infty}\Bigl(1+\frac1n\Bigr)^n=e",
    r"\mathbb{E}[X]=\sum_x x\,P(X=x)",
    r"\alpha\beta\gamma+\hat{x}+\overline{y}+\vec{v}",
];

fn bench(c: &mut Criterion) {
    let kpse = KpseResolver::new("pdflatex");
    let mut store = FontStore::new();
    let Ok(fonts) = MathFonts::load(&kpse, &mut store, MathConfig::ams_10pt()) else {
        eprintln!("math fonts not found: skipping the benchmark");
        return;
    };
    let params = MathParams::latex(10);
    // one document with 1000 formulas
    let mut src = String::from(r"\usepackage{amsmath,amssymb}");
    for i in 0..1000 {
        src.push('$');
        src.push_str(FORMULAS[i % FORMULAS.len()]);
        src.push_str("$ ");
    }
    let (_sm, ast, _d) = folio_syntax::parse_str(&src);
    let bodies: Vec<Vec<folio_syntax::NodeId>> = ast
        .root_children()
        .iter()
        .filter_map(|&n| match ast.kind(n) {
            NodeKind::Math(m) => Some(m.body.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(bodies.len(), 1000);
    c.bench_function("math/1000_formulas", |b| {
        b.iter(|| {
            let mut ml = MathLayout::new(&ast, &fonts, &store, &params);
            let mut w = 0i64;
            for body in &bodies {
                let f = ml.formula(body, Style::Text, false);
                w += i64::from(f.into_hbox().width.0);
            }
            w
        });
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
