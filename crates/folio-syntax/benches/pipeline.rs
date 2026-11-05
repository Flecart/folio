//! Criterion benchmark: lex, parse and expand the largest corpus document (`99_stress.tex`).
use criterion::{criterion_group, criterion_main, Criterion};
use folio_diag::{DiagSink, SourceMap};

fn load() -> Option<String> {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../slimtex/tests/corpus/99_stress.tex"
    );
    std::fs::read_to_string(p).ok()
}

fn bench(c: &mut Criterion) {
    let Some(text) = load() else {
        eprintln!("99_stress.tex not found; skipping");
        return;
    };
    let mut sm = SourceMap::new();
    let f = sm
        .add_file("99_stress.tex", text.clone())
        .expect("small file");
    let mut g = c.benchmark_group("stress");
    g.throughput(criterion::Throughput::Bytes(text.len() as u64));
    g.bench_function("lex", |b| b.iter(|| folio_syntax::lex(&text).len()));
    g.bench_function("parse", |b| b.iter(|| folio_syntax::parse(&sm, f).0.len()));
    let (ast, _) = folio_syntax::parse(&sm, f);
    g.bench_function("expand", |b| {
        b.iter(|| {
            let mut sink = DiagSink::new();
            folio_syntax::expand(&ast, &mut sink).ast.len()
        });
    });
    g.bench_function("lex+parse+expand", |b| {
        b.iter(|| {
            let (ast, _) = folio_syntax::parse(&sm, f);
            let mut sink = DiagSink::new();
            folio_syntax::expand(&ast, &mut sink).ast.len()
        });
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
