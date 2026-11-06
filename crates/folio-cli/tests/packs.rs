//! The CLI's data-pack tier without a network (SPEC §8.1, ADR-0013): a file in a cached
//! pack is found there; one in an uncached pack is `W0803` when fetching is off.

use std::process::Command;

fn index() -> String {
    let h = |c: char| c.to_string().repeat(64);
    format!(
        "folio-pack-index 1\nindex test.1\ntexlive 2023 70616\npacks 2\nexcluded 0\ndirs 2\nfiles 2\n\
         P\talpha\t2\t3072\t{}\t100\tLPPL-1.3c\talpha@1\n\
         P\tbeta\t2\t3072\t{}\t100\tLPPL-1.3c\tbeta@1\n\
         D\ttex/latex/alpha\nD\ttex/latex/beta\n\
         alpha.sty\t0\t0\nbeta.sty\t1\t1\n",
        h('a'),
        h('b')
    )
}

// SPEC §8.1: the pack cache answers after the data trees; an uncached pack with
// fetching off is W0803, naming the pack and the file.
#[test]
fn s8_1_pack_cache_and_offline_miss() {
    let d = std::env::temp_dir().join(format!("folio-cli-packs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let cache = d.join("cache");
    let alpha = cache
        .join("packs")
        .join("a".repeat(64))
        .join("tex/latex/alpha");
    std::fs::create_dir_all(&alpha).expect("temp dir");
    std::fs::write(alpha.join("alpha.sty"), "\\relax\n").expect("temp file");
    std::fs::create_dir_all(cache.join("index")).expect("temp dir");
    std::fs::write(cache.join("index/test.1.fpi"), index()).expect("temp file");
    let work = d.join("work");
    std::fs::create_dir_all(&work).expect("temp dir");
    // the lock selects the index version (found in the cache)
    std::fs::write(work.join("folio.lock"), "index test.1 -\n").expect("temp file");
    std::fs::write(
        work.join("doc.tex"),
        "\\documentclass{article}\\begin{document}\
         \\IfFileExists{alpha.sty}{A}{a}\\IfFileExists{beta.sty}{B}{b}\\end{document}\n",
    )
    .expect("temp file");
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(&work)
        .env("FOLIO_CACHE", &cache)
        .env("FOLIO_OFFLINE", "1")
        .env("FOLIO_FALLBACK", "never")
        .env_remove("FOLIO_PACKS")
        .env_remove("FOLIO_PACKS_INDEX")
        .args(["--trace-files=doc.trace", "doc.tex"])
        .output()
        .expect("folio runs");
    let err = String::from_utf8_lossy(&out.stderr);
    let trace = std::fs::read_to_string(work.join("doc.trace")).unwrap_or_default();
    assert!(
        trace
            .lines()
            .any(|l| l.starts_with("trace\ttex\talpha.sty\tpack\t") && l.contains(&"a".repeat(64))),
        "alpha.sty from the cached pack:\n{trace}\n{err}"
    );
    assert!(
        err.contains("W0803") && err.contains("`beta`") && err.contains("tex/latex/beta/beta.sty"),
        "offline miss reported:\n{err}"
    );
    let _ = std::fs::remove_dir_all(&d);
}
