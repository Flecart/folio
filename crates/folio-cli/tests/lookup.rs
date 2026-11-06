//! SPEC §8.1: the system tree is a lazy fallback. A run that the folio data tree
//! satisfies never reaches the system tree, which `--trace-files` shows: here the
//! system tree has every file the document looks up (and a `cmr10.vf` and a
//! `pdftex.map` the data tree lacks), so any lookup that reached it would be traced as
//! a `system` hit.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const DOC: &str = "\\documentclass{article}\\begin{document}Hello.\\end{document}\n";

/// The files an article with one word reads: (name, format, subdirectory).
const FILES: [(&str, folio_data::FileFormat, &str); 5] = [
    ("hyphen.tex", folio_data::FileFormat::Tex, "tex/generic/x"),
    ("ot1cmr.fd", folio_data::FileFormat::Tex, "tex/latex/x"),
    (
        "glyphtounicode.tex",
        folio_data::FileFormat::Tex,
        "tex/generic/y",
    ),
    ("cmr10.tfm", folio_data::FileFormat::Tfm, "fonts/tfm/x"),
    ("cmr10.pfb", folio_data::FileFormat::Type1, "fonts/type1/x"),
];

/// Writes a texmf tree at `root` with `files` (subdirectory, name, contents) and its
/// `ls-R`.
fn tree(root: &Path, files: &[(String, String, Vec<u8>)]) {
    let mut dirs: std::collections::BTreeMap<&str, Vec<&str>> = std::collections::BTreeMap::new();
    for (sub, name, bytes) in files {
        std::fs::create_dir_all(root.join(sub)).unwrap();
        std::fs::write(root.join(sub).join(name), bytes).unwrap();
        dirs.entry(sub).or_default().push(name);
    }
    let mut ls =
        String::from("% ls-R -- filename database for kpathsea; do not change this line.\n");
    for (d, names) in dirs {
        let _ = write!(ls, "./{d}:\n{}\n\n", names.join("\n"));
    }
    std::fs::write(root.join("ls-R"), ls).unwrap();
}

fn run(dir: &Path, data: &Path, cnf: &Path) -> (Option<i32>, String, String) {
    let trace = dir.join("doc.trace");
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .current_dir(dir)
        .env("TEXMFCNF", cnf)
        .env("HOME", dir)
        .env("FOLIO_FALLBACK", "never")
        .env("FOLIO_PACKS", "never") // no downloads in tests (ADR-0005, ADR-0013)
        .env_remove("FOLIO_DATA")
        .env_remove("FOLIO_SYSTEM_TEXMF")
        .arg("--data-dir")
        .arg(data)
        .arg(format!("--trace-files={}", trace.display()))
        .arg("doc.tex")
        .output()
        .unwrap();
    (
        out.status.code(),
        std::fs::read_to_string(&trace).unwrap_or_default(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// SPEC §8.1
#[test]
fn s8_1_bundle_satisfied_run_never_reaches_the_system_tree() {
    let tl = folio_data::Search::new("pdflatex", &folio_data::DataConfig::system_only());
    let mut files: Vec<(String, String, Vec<u8>)> = Vec::new();
    for (name, fmt, sub) in FILES {
        let Some(p) = folio_testkit::require(tl.find(name, fmt), name) else {
            return;
        };
        files.push((sub.into(), name.into(), std::fs::read(p).unwrap()));
    }
    let map = (
        "fonts/map/pdftex/x".to_string(),
        "pdftex.map".to_string(),
        b"cmr10 CMR10 <cmr10.pfb\n".to_vec(),
    );
    let d: PathBuf = std::env::temp_dir().join(format!("folio-lookup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("doc.tex"), DOC).unwrap();

    // the system tree: every file, plus a VF and a map the data tree does not have
    let sys = d.join("sys");
    let mut sys_files = files.clone();
    sys_files.push(map.clone());
    sys_files.push(("fonts/vf/x".into(), "cmr10.vf".into(), b"not a VF".to_vec()));
    tree(&sys, &sys_files);
    let s = sys.display();
    let cnf = d.join("web2c");
    std::fs::create_dir_all(&cnf).unwrap();
    let vars: Vec<String> = [
        ("TEXINPUTS", "tex//"),
        ("TFMFONTS", "fonts/tfm//"),
        ("VFFONTS", "fonts/vf//"),
        ("T1FONTS", "fonts/type1//"),
        ("ENCFONTS", "fonts/enc//"),
        ("TEXFONTMAPS", "fonts/map//"),
        ("PKFONTS", "fonts/pk//"),
    ]
    .iter()
    .map(|(v, p)| format!("{v} = .:!!{s}/{p}"))
    .collect();
    std::fs::write(
        cnf.join("texmf.cnf"),
        format!("TEXMF = {s}\nTEXMFDBS = {s}\n{}\n", vars.join("\n")),
    )
    .unwrap();

    // the data tree has every file the document needs
    let data = d.join("data");
    let mut data_files = files.clone();
    data_files.push(map.clone());
    tree(&data, &data_files);
    std::fs::write(data.join(folio_data::MARKER), "version: test\n").unwrap();
    let (code, trace, err) = run(&d, &data, &cnf);
    assert_eq!(code, Some(0), "{err}");
    assert!(trace.contains("\tcmr10.tfm\tbundle\t"), "{trace}");
    // the VF of a data-tree font is looked up in the data tree only
    assert!(trace.contains("trace\tvf\tcmr10.vf\t-\t-"), "{trace}");
    assert!(!trace.contains("\tsystem\t"), "{trace}");

    // the control: without the outline in the data tree, the system tree supplies it
    // (so the run above would have shown a system lookup had it made one)
    let _ = std::fs::remove_dir_all(&data);
    let data_files: Vec<_> = data_files
        .into_iter()
        .filter(|f| f.1 != "cmr10.pfb")
        .collect();
    tree(&data, &data_files);
    std::fs::write(data.join(folio_data::MARKER), "version: test\n").unwrap();
    let (code, trace, err) = run(&d, &data, &cnf);
    assert_eq!(code, Some(0), "{err}");
    assert!(trace.contains("\tcmr10.pfb\tsystem\t"), "{trace}");
    let _ = std::fs::remove_dir_all(&d);
}
