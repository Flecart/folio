//! `cargo xtask ci-deps`: does `.github/workflows/ci.yml` install every Debian package
//! whose TeX files the tests and `dist check` read?
//!
//! It compiles the golden documents (`crates/folio-doc/tests/golden`), the corpus
//! (`tests/corpus`) and the common-paper documents (`tests/dist`) with the debug
//! `folio` binary and `--trace-files` against the system TeX Live, adds the core-tier
//! files of `dist/manifest.tsv` (what `dist check` copies from TeX Live into the data
//! tree, from `dist/selection.txt`), maps every file to its Debian package with dpkg's
//! file lists (what `dpkg -S` reads), and compares the packages with the
//! `apt-get install` list of `ci.yml`, closed over the installed packages' `Depends`.
//! Missing packages are printed and fail the command. Without dpkg (not Debian) it is
//! skipped with a note, so it can run in `cargo xtask ci`.
//!
//! The test suites' inline snippets (`folio_doc::testing`, `tests/*.rs`) are not
//! traced here; when one needs a package the runner lacks, the test itself fails naming
//! the file and the package (`folio-testkit`'s `check_inputs`). This module does not own
//! `dist check` (`dist/check.rs`).

use crate::util::{self, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const DPKG_INFO: &str = "/var/lib/dpkg/info";

pub fn main(args: &[String]) -> Result<()> {
    let mut verbose = false;
    for a in args {
        match a.as_str() {
            "-v" | "--verbose" => verbose = true,
            other => return Err(format!("`ci-deps`: unknown argument `{other}`")),
        }
    }
    if !Path::new(DPKG_INFO).is_dir() || util::which("dpkg-query").is_none() {
        eprintln!(
            "ci-deps: skipped (no dpkg here: the package check needs a Debian/Ubuntu TeX Live)"
        );
        return Ok(());
    }
    if util::which("kpsewhich").is_none() {
        eprintln!("ci-deps: skipped (no TeX Live here: install it to trace the tests' inputs)");
        return Ok(());
    }
    let t = Instant::now();
    let root = util::root();
    let ci = std::fs::read_to_string(root.join(".github/workflows/ci.yml"))
        .map_err(|e| format!(".github/workflows/ci.yml: {e}"))?;
    let listed = apt_packages(&ci);
    if listed.is_empty() {
        return Err("no `apt-get install` list found in .github/workflows/ci.yml".into());
    }

    // files read: traced compiles + the core tier of the data tree
    let bin = folio_binary()?;
    let mut files: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for (path, doc) in traced_files(&bin, &documents())? {
        files.entry(path).or_default().insert(doc);
    }
    let roots = crate::dist::default_roots();
    let manifest = crate::dist::manifest::read(
        &std::fs::read_to_string(root.join("dist/manifest.tsv")).map_err(|e| e.to_string())?,
    )?;
    let mut not_here = Vec::new();
    for e in manifest
        .entries
        .iter()
        .filter(|e| e.tier == crate::dist::select::Tier::Core && e.generated == "-")
    {
        match crate::dist::build::source(&roots, &e.path) {
            Some(p) => {
                files
                    .entry(p)
                    .or_default()
                    .insert("dist/selection.txt".into());
            }
            None => not_here.push(e.path.clone()),
        }
    }

    // files -> packages
    let owners = dpkg_owners();
    let mut needed: BTreeMap<String, (usize, BTreeSet<String>)> = BTreeMap::new();
    let mut unowned = Vec::new();
    for (path, docs) in &files {
        if path.starts_with(&root) || generated(path) {
            continue;
        }
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        match owners.get(path).or_else(|| owners.get(&canon)) {
            Some(pkg) => {
                let e = needed.entry(pkg.clone()).or_default();
                e.0 += 1;
                e.1.extend(docs.iter().cloned());
            }
            None => unowned.push(path.clone()),
        }
    }

    let installed = installed_depends();
    let covered = closure(&listed, &installed);
    println!(
        "ci-deps: {} TeX files read ({} documents traced + dist/selection.txt core tier) from {} Debian packages",
        files.len(),
        documents().len(),
        needed.len()
    );
    let mut missing = Vec::new();
    for (pkg, (n, docs)) in &needed {
        let how = if listed.contains(pkg) {
            "ci.yml"
        } else if covered.contains(pkg) {
            "dependency"
        } else {
            missing.push(pkg.clone());
            "MISSING"
        };
        let mut eg: Vec<&String> = docs.iter().take(3).collect();
        eg.sort();
        let eg: Vec<&str> = eg.iter().map(|s| s.as_str()).collect();
        println!(
            "  {how:<10} {pkg:<32} {n:>5} file(s)  e.g. {}{}",
            eg.join(", "),
            if docs.len() > 3 { ", .." } else { "" }
        );
    }
    if !unowned.is_empty() {
        println!(
            "  {} file(s) belong to no package (local installs); first: {}",
            unowned.len(),
            unowned[0].display()
        );
        if verbose {
            for u in &unowned {
                println!("    {}", u.display());
            }
        }
    }
    if !not_here.is_empty() {
        println!(
            "  note: {} core file(s) of dist/manifest.tsv are not installed here, so their \
             packages are unknown (first: {})",
            not_here.len(),
            not_here[0]
        );
    }
    println!("ci-deps: {:.1}s", t.elapsed().as_secs_f64());
    if missing.is_empty() {
        println!("ci-deps: ci.yml installs every package the tests read from");
        Ok(())
    } else {
        Err(format!(
            "ci.yml does not install: {}\n(add them to the `apt-get install` list of the TeX \
             Live step in .github/workflows/ci.yml)",
            missing.join(" ")
        ))
    }
}

/// The documents traced: golden, corpus and the common-paper documents.
fn documents() -> Vec<PathBuf> {
    let mut v = crate::dist::check::default_docs();
    v.extend(util::walk(
        &util::root().join("crates/folio-doc/tests/golden"),
        &|p| p.extension().is_some_and(|e| e == "tex"),
    ));
    v.sort();
    v.dedup();
    v
}

/// The debug `folio` (the test gate builds it; built here when missing or stale).
fn folio_binary() -> Result<PathBuf> {
    util::run(util::cargo().args(["build", "--quiet", "-p", "folio-cli", "--bin", "folio"]))?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| util::root().join("target"), PathBuf::from);
    let b = target.join("debug/folio");
    b.is_file()
        .then_some(b.clone())
        .ok_or_else(|| format!("{} not found", b.display()))
}

/// Compiles every document (in parallel) with `--trace-files`; returns the files found,
/// with the document that read them.
fn traced_files(bin: &Path, docs: &[PathBuf]) -> Result<Vec<(PathBuf, String)>> {
    let work = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| util::root().join("target"), PathBuf::from)
        .join("ci-deps");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let jobs = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(doc) = docs.get(i) else { break };
                let found = trace_one(bin, doc, &work.join(format!("{i}")));
                if let Ok(mut o) = out.lock() {
                    o.extend(found.into_iter().map(|p| (p, util::rel(doc))));
                }
            });
        }
    });
    Ok(out.into_inner().unwrap_or_default())
}

fn trace_one(bin: &Path, doc: &Path, out: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (doc.parent(), doc.file_name()) else {
        return Vec::new();
    };
    let trace = out.with_extension("trace");
    let _ = Command::new(bin)
        .current_dir(dir)
        .env("FOLIO_PACKS", "never")
        .env("FOLIO_FALLBACK", "never")
        .env("SOURCE_DATE_EPOCH", "1700000000")
        .args(["--quiet", "--hermetic", "-o"])
        .arg(out.with_extension("pdf"))
        .arg(format!("--trace-files={}", trace.display()))
        .arg(name)
        .output();
    // trace<TAB>format<TAB>name<TAB>tree<TAB>path
    std::fs::read_to_string(&trace)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 5 && f[4] != "-").then(|| PathBuf::from(f[4]))
        })
        .map(|p| if p.is_absolute() { p } else { dir.join(p) })
        .collect()
}

/// Files TeX Live generates at install time (maps, `ls-R`, formats, PK fonts): no
/// package owns them.
fn generated(p: &Path) -> bool {
    ["/var/lib/texmf", "/var/cache/fonts", "/etc/texmf"]
        .iter()
        .any(|d| p.starts_with(d))
        || p.components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|s| s.starts_with(".texlive") || s == "texmf-var")
        })
}

/// path -> package, from dpkg's file lists (TeX and font paths only).
fn dpkg_owners() -> HashMap<PathBuf, String> {
    let mut m = HashMap::new();
    let Ok(rd) = std::fs::read_dir(DPKG_INFO) else {
        return m;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "list") {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let pkg = stem.split(':').next().unwrap_or(stem).to_string();
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        for l in text.lines() {
            if l.starts_with("/usr/share/tex") || l.starts_with("/usr/share/fonts") {
                m.insert(PathBuf::from(l), pkg.clone());
            }
        }
    }
    m
}

/// installed package -> the packages its `Depends`/`Pre-Depends` name (all alternatives).
fn installed_depends() -> HashMap<String, Vec<String>> {
    let out = util::capture(Command::new("dpkg-query").args([
        "-W",
        "-f=${db:Status-Abbrev}\t${Package}\t${Depends}, ${Pre-Depends}\n",
    ]))
    .unwrap_or_default();
    let mut m = HashMap::new();
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() != 3 || !f[0].starts_with("ii") {
            continue;
        }
        let deps = f[2]
            .split([',', '|'])
            .filter_map(|d| {
                let n = d.trim().split([' ', ':']).next()?;
                (!n.is_empty()).then(|| n.to_string())
            })
            .collect();
        m.insert(f[1].to_string(), deps);
    }
    m
}

/// `listed` and everything it depends on, transitively.
fn closure(listed: &BTreeSet<String>, deps: &HashMap<String, Vec<String>>) -> BTreeSet<String> {
    let mut seen: BTreeSet<String> = listed.clone();
    let mut todo: Vec<String> = listed.iter().cloned().collect();
    while let Some(p) = todo.pop() {
        for d in deps.get(&p).into_iter().flatten() {
            if seen.insert(d.clone()) {
                todo.push(d.clone());
            }
        }
    }
    seen
}

/// The packages of every `apt-get install` command in a workflow (continued lines,
/// options dropped).
fn apt_packages(yml: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut lines = yml.lines();
    while let Some(l) = lines.next() {
        let Some(i) = l.find("apt-get install") else {
            continue;
        };
        let mut cmd = l[i + "apt-get install".len()..].to_string();
        while cmd.trim_end().ends_with('\\') {
            let t = cmd.trim_end();
            cmd = t[..t.len() - 1].to_string();
            match lines.next() {
                Some(n) => {
                    cmd.push(' ');
                    cmd.push_str(n);
                }
                None => break,
            }
        }
        out.extend(
            cmd.split_whitespace()
                .filter(|w| !w.starts_with('-'))
                .map(str::to_string),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apt_lists_are_read_across_continued_lines() {
        let y = "run: |\n  sudo apt-get update\n  sudo apt-get install -y --no-install-recommends \\\n    texlive-base lmodern \\\n    tex-gyre\n  mktexpk x\n";
        let want: BTreeSet<String> = ["texlive-base", "lmodern", "tex-gyre"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(apt_packages(y), want);
    }

    #[test]
    fn dependencies_are_closed_transitively() {
        let mut d = HashMap::new();
        d.insert("a".to_string(), vec!["b".to_string()]);
        d.insert("b".to_string(), vec!["c".to_string()]);
        let c = closure(&BTreeSet::from(["a".to_string()]), &d);
        assert!(c.contains("c"));
    }

    #[test]
    fn install_time_files_are_generated() {
        assert!(generated(Path::new(
            "/var/lib/texmf/fonts/map/pdftex/updmap/pdftex.map"
        )));
        assert!(!generated(Path::new(
            "/usr/share/texlive/texmf-dist/fonts/tfm/public/cm/cmr10.tfm"
        )));
    }
}
