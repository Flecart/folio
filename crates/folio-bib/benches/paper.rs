//! The real paper (abbrvnat, two databases, 96 citations): folio-bib in-process
//! (parse + run) against the `bibtex` binary (process start included, as a user
//! sees it).

use criterion::{criterion_group, criterion_main, Criterion};
use folio_bib::{run_bytes, BibFile, Citations, Locator, Options};
use std::path::Path;

fn bench(c: &mut Criterion) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle");
    let Some(bst_path) = Locator::new().find_style("abbrvnat") else {
        eprintln!("abbrvnat.bst not installed; skipping");
        return;
    };
    let bst = std::fs::read(&bst_path).expect("bst");
    // keep: Private (gitignored) inputs: the bench only runs where they exist.
    let (Ok(custom), Ok(zotero)) = (
        std::fs::read(dir.join("bibs/custom.bib")),
        std::fs::read(dir.join("bibs/zotero.bib")),
    ) else {
        eprintln!("paper bibs not present (private); skipping");
        return;
    };
    let keys: Vec<String> = std::fs::read_to_string(dir.join("paper.keys"))
        .expect("keys")
        .lines()
        .map(str::to_owned)
        .collect();
    let cites = Citations::from_keys(keys.clone());
    let opts = Options::named("abbrvnat");

    let mut g = c.benchmark_group("paper");
    g.bench_function("folio-bib", |b| {
        b.iter(|| {
            let bibs = [
                BibFile::parse_bytes("custom.bib", &custom),
                BibFile::parse_bytes("zotero.bib", &zotero),
            ];
            run_bytes(&bst, &cites, &bibs, &opts)
        });
    });

    let tmp = std::env::temp_dir().join(format!("folio-bib-bench-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmp");
    std::fs::write(tmp.join("custom.bib"), &custom).expect("write");
    std::fs::write(tmp.join("zotero.bib"), &zotero).expect("write");
    let mut aux = String::new();
    for k in &keys {
        aux.push_str("\\citation{");
        aux.push_str(k);
        aux.push_str("}\n");
    }
    aux.push_str("\\bibstyle{abbrvnat}\n\\bibdata{custom,zotero}\n");
    std::fs::write(tmp.join("job.aux"), aux).expect("write");
    let has_bibtex = std::process::Command::new("bibtex")
        .arg("-version")
        .output()
        .is_ok();
    if has_bibtex {
        g.bench_function("bibtex", |b| {
            b.iter(|| {
                std::process::Command::new("bibtex")
                    .args(["-terse", "job"])
                    .current_dir(&tmp)
                    .output()
                    .expect("bibtex")
            });
        });
    }
    g.finish();
    let _ = std::fs::remove_dir_all(&tmp);
}

criterion_group!(benches, bench);
criterion_main!(benches);
