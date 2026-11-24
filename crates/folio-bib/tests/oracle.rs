//! Differential tests against real `bibtex` (SPEC §7.1: the `.bbl` text must be
//! byte-identical).
//!
//! `tests/oracle/cases.txt` lists the cases (`name style bibs keys`); the reference
//! outputs are `tests/oracle/expected/<name>.bbl`, produced by `bibtex` 0.99d (TeX
//! Live). Regenerate them with
//!
//! ```text
//! FOLIO_BIB_REGEN=1 cargo test -p folio-bib --test oracle
//! ```
//!
//! which runs `bibtex` on a generated `.aux` in a temporary directory. Styles are found
//! with kpathsea; a case whose style is not installed is skipped.

use folio_bib::{run_bytes, BibFile, Citations, Locator, Options};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

struct Case {
    name: String,
    style: String,
    bibs: Vec<String>,
    keys: Vec<String>,
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle")
}

fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(dir().join("cases.txt")).expect("cases.txt");
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(f.len(), 4, "bad case line: {line}");
        // keep: A key file from the maintainer's private papers (gitignored, AGENTS.md
        // "Private data") exists only in the maintainer's checkout: skip its case where
        // it is absent (CI, worktrees), like the private `.bib` inputs below.
        if f[3]
            .strip_prefix('@')
            .is_some_and(|file| !dir().join(file).exists())
        {
            eprintln!("skip {}: key file not present (private, gitignored)", f[0]);
            continue;
        }
        let keys = if let Some(file) = f[3].strip_prefix('@') {
            std::fs::read_to_string(dir().join(file))
                .expect("key file")
                .lines()
                .map(str::to_owned)
                .filter(|k| !k.is_empty())
                .collect()
        } else {
            f[3].split(',').map(str::to_owned).collect()
        };
        out.push(Case {
            name: f[0].to_owned(),
            style: f[1].to_owned(),
            bibs: f[2].split(',').map(str::to_owned).collect(),
            keys,
        });
    }
    out
}

/// Runs `bibtex` on the case; returns the `.bbl` bytes.
fn regenerate(case: &Case, bst: &Path) -> Vec<u8> {
    let tmp = std::env::temp_dir().join(format!(
        "folio-bib-oracle-{}-{}",
        std::process::id(),
        case.name
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("tmp dir");
    let mut aux = String::new();
    for k in &case.keys {
        let _ = writeln!(aux, "\\citation{{{k}}}");
    }
    let names: Vec<String> = (0..case.bibs.len()).map(|i| format!("db{i}")).collect();
    for (b, n) in case.bibs.iter().zip(&names) {
        std::fs::copy(dir().join("bibs").join(b), tmp.join(format!("{n}.bib"))).expect("copy bib");
    }
    std::fs::copy(bst, tmp.join("style.bst")).expect("copy bst");
    let _ = writeln!(aux, "\\bibstyle{{style}}");
    let _ = writeln!(aux, "\\bibdata{{{}}}", names.join(","));
    std::fs::write(tmp.join("job.aux"), aux).expect("aux");
    let st = std::process::Command::new("bibtex")
        .arg("-terse")
        .arg("job")
        .current_dir(&tmp)
        .status()
        .expect("run bibtex");
    assert!(
        st.code().is_some_and(|c| c <= 2),
        "bibtex failed on {}",
        case.name
    );
    let bbl = std::fs::read(tmp.join("job.bbl")).expect("bbl");
    let _ = std::fs::remove_dir_all(&tmp);
    bbl
}

// SPEC §7.1: byte-identical .bbl output on every oracle case
#[test]
fn s7_1_oracle_agreement() {
    let regen = std::env::var_os("FOLIO_BIB_REGEN").is_some();
    let loc = Locator::new();
    let (mut same, mut total, mut skipped) = (0, 0, 0);
    let mut failures = Vec::new();
    for case in cases() {
        let Some(bst_path) = loc.find_style(&case.style) else {
            folio_testkit::skip(&format!("{}.bst (oracle case {})", case.style, case.name));
            skipped += 1;
            continue;
        };
        // keep: Cases built from private data (e.g. the user's paper bibs) are kept
        // out of git; skip them when their inputs are absent.
        if case
            .bibs
            .iter()
            .any(|b| !dir().join("bibs").join(b).exists())
        {
            eprintln!(
                "skip {}: bib inputs not present (private, gitignored)",
                case.name
            );
            skipped += 1;
            continue;
        }
        let expected_path = dir().join("expected").join(format!("{}.bbl", case.name));
        if regen {
            std::fs::write(&expected_path, regenerate(&case, &bst_path)).expect("write expected");
        }
        let expected =
            std::fs::read(&expected_path).expect("expected .bbl (run with FOLIO_BIB_REGEN=1)");
        let bst = std::fs::read(&bst_path).expect("bst");
        let bibs: Vec<BibFile> = case
            .bibs
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let src = std::fs::read(dir().join("bibs").join(b)).expect("bib");
                BibFile::parse_bytes(&format!("db{i}.bib"), &src)
            })
            .collect();
        let bbl = run_bytes(
            &bst,
            &Citations::from_keys(case.keys.clone()),
            &bibs,
            &Options::named(&case.style),
        );
        total += 1;
        if bbl.bytes == expected {
            same += 1;
        } else {
            failures.push(case.name.clone());
        }
    }
    eprintln!("oracle: {same}/{total} byte-identical ({skipped} skipped)");
    assert!(failures.is_empty(), "differ from bibtex: {failures:?}");
}

// SPEC §7.1: the parsed .bbl has one item per entry
#[test]
fn s7_1_natbib_bbl_parses_into_items() {
    let text = std::fs::read_to_string(dir().join("expected/refs_abbrvnat.bbl")).expect("bbl");
    let b = folio_bib::Bibliography::parse(&text);
    assert!(b.found);
    assert_eq!(b.items.len(), text.matches("\\bibitem").count());
    assert!(b.items.iter().all(|i| i.natbib.is_some()));
}
