//! Benchmark: writing a 100-page PDF (content streams, fonts, compression).
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use criterion::{criterion_group, criterion_main, Criterion};
use folio_layout::*;
use folio_pdf::{write_pdf, ImageStore, PdfOptions};

fn bench(c: &mut Criterion) {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let Ok(rm) = fonts.load(&kpse, "cmr10", FontSize::Design) else {
        eprintln!("cmr10 not found, skipping");
        return;
    };
    let par = ParParams::latex_article_10pt();
    let mut v = VListBuilder::new();
    let text = "The noumena have nothing to do with, thus, the Antinomies; in natural theology, \
        the transcendental unity of apperception has nothing to do with the Antinomies. As will \
        easily be shown in the next section, our sense perceptions are by their very nature \
        contradictory, but our ideas, with the sole exception of human reason, have nothing to do \
        with our sense perceptions.";
    let mut pages = Vec::new();
    while pages.len() < 100 {
        for _ in 0..50 {
            let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
            b.indent(Scaled::pt(15));
            b.text(text);
            v.append_paragraph(break_paragraph(b.finish(), &par, &fonts, None), &par);
        }
        let list = std::mem::take(&mut v).finish();
        pages.extend(build_pages(list, &PageParams::default()));
    }
    pages.truncate(100);
    let boxes: Vec<PageBox> = pages
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect();
    let opts = PdfOptions::default();
    let mut g = c.benchmark_group("pdf");
    g.sample_size(10);
    g.bench_function("write_100_pages", |b| {
        b.iter(|| {
            write_pdf(&boxes, &fonts, &ImageStore::new(), &kpse, &opts)
                .unwrap()
                .len()
        });
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
