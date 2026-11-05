//! Benchmark: Knuth-Plass line breaking (with hyphenation) of 1000 paragraphs.
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use criterion::{criterion_group, criterion_main, Criterion};
use folio_layout::*;

const TEXT: &str = "As any dedicated reader can clearly see, the Ideal of practical reason is a \
representation of, as far as I know, the things in themselves; as I have shown elsewhere, the \
phenomena should only be used as a canon for our understanding. The paralogisms of practical \
reason are what first give rise to the architectonic of practical reason. As will easily be \
shown in the next section, reason would thereby be made to contradict, in view of these \
considerations, the Ideal of practical reason, yet the manifold depends on the phenomena.";

fn bench(c: &mut Criterion) {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let Ok(rm) = fonts.load(&kpse, "cmr10", FontSize::Design) else {
        eprintln!("cmr10 not found, skipping");
        return;
    };
    let hyph = Hyphenator::english(&kpse).unwrap();
    let words: Vec<&str> = TEXT.split(' ').collect();
    // 1000 different paragraphs: rotations of the word list
    let paras: Vec<NodeList> = (0..1000)
        .map(|i| {
            let k = i % words.len();
            let s = words[k..]
                .iter()
                .chain(&words[..k])
                .copied()
                .collect::<Vec<_>>()
                .join(" ");
            let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
            b.indent(Scaled::pt(15));
            b.text(&s);
            b.finish()
        })
        .collect();
    let par = ParParams::latex_article_10pt();
    let mut g = c.benchmark_group("linebreak");
    g.sample_size(10);
    g.bench_function("break_1000_paragraphs", |b| {
        b.iter(|| {
            let mut lines = 0;
            for p in &paras {
                lines += break_paragraph(p.clone(), &par, &fonts, Some(&hyph)).len();
            }
            lines
        });
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
