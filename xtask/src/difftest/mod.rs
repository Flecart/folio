//! `cargo xtask difftest <area|all> [--n N] [--seed S] [--reduce] [--keep DIR]`:
//! differential testing of layout against pdflatex with generated documents (SPEC §9.2).
//!
//! Per area a generator (`gen.rs`) writes random but valid documents with marker words;
//! each is compiled by pdflatex (cached by document hash, so reruns and reductions only
//! pay for folio) and by folio, and the markers' page, column and baseline y are
//! compared (`compare.rs`, poppler's `pdftotext -bbox`). Mismatching documents are
//! listed with their *class* (the first pair of markers whose gap differs: the
//! construct that causes it), the classes are ranked by the number of documents, and
//! `--reduce` shrinks each mismatching document by delta debugging (`reduce.rs`) while
//! its class persists, writing `reduced.tex` next to it. A reduced document is the
//! starting point of a fix and, once fixed, a spec-traced regression test
//! (`crates/folio-doc/tests/difftest.rs`).
//!
//! The pdflatex cache is `$FOLIO_DIFFTEST_CACHE` (default `~/.cache/folio/difftest`),
//! keyed by the document and the pdflatex version; work directories are under the
//! cargo target directory (`difftest/<area>-<seed>/`), or `--keep DIR`.
//!
//! Does not own: the corpus comparison of real documents (`conform/`, `corpus/`).

pub mod compare;
pub mod gen;
pub mod reduce;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::conform::det_env;
use crate::util::{self, Result};
use compare::Outcome;

const USAGE: &str = "\
cargo xtask difftest <AREA|all> [--n N] [--seed S | --seeds A,B,..] [-j J] [--reduce] [--keep DIR]
        [--bin FOLIO] [--no-build] [--tol PT] [--x] [--doc FILE].. [-v] [--list]
  differential layout test against pdflatex: generate N documents of AREA (seeds S..S+N-1,
  default --n 40 --seed 0), compile with pdflatex (cached) and folio, compare the page,
  column and baseline of their marker words (tolerance --tol, default 1.5pt), rank the
  mismatch classes (--x: also the x of markers that start a construct, class `x K`);
  --reduce shrinks each mismatching document to reduced.tex;
  --doc compares a given marked document instead of generating; --list prints the areas
  and marker kinds; --keep DIR keeps every work directory there (default: only the
  mismatching ones, under the target directory)";

/// One compile is cut off after this long.
const TIMEOUT: Duration = Duration::from_secs(60);

struct Opts {
    areas: Vec<&'static str>,
    n: u64,
    seed: u64,
    jobs: usize,
    reduce: bool,
    keep: Option<PathBuf>,
    bin: Option<PathBuf>,
    build: bool,
    tol: f64,
    /// `--x`: compare the x of construct-starting markers too.
    xcheck: bool,
    docs: Vec<PathBuf>,
    /// `--seeds a,b,..`: these seeds instead of a range.
    seeds: Vec<u64>,
    verbose: bool,
}

fn parse(args: &[String]) -> Result<Option<Opts>> {
    let mut o = Opts {
        areas: Vec::new(),
        n: 40,
        seed: 0,
        jobs: std::thread::available_parallelism().map_or(4, std::num::NonZero::get),
        reduce: false,
        keep: None,
        bin: None,
        build: true,
        tol: 1.5,
        xcheck: false,
        docs: Vec::new(),
        seeds: Vec::new(),
        verbose: false,
    };
    let mut it = args.iter();
    let num = |v: Option<&String>, what: &str| -> Result<u64> {
        v.and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("{what} needs a number\n{USAGE}"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--n" => o.n = num(it.next(), "--n")?,
            "--seed" => o.seed = num(it.next(), "--seed")?,
            "-j" => o.jobs = usize::try_from(num(it.next(), "-j")?).unwrap_or(1).max(1),
            "--reduce" => o.reduce = true,
            "--keep" => o.keep = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--bin" => o.bin = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--no-build" => o.build = false,
            "--tol" => {
                o.tol = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("--tol needs a number")?;
            }
            "--x" => o.xcheck = true,
            "--doc" => o.docs.push(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--seeds" => {
                for x in it.next().ok_or(USAGE)?.split(',') {
                    o.seeds
                        .push(x.trim().parse().map_err(|_| format!("--seeds: `{x}`"))?);
                }
            }
            "-v" | "--verbose" => o.verbose = true,
            "--list" => {
                println!("areas:");
                for (a, _, d) in gen::AREAS {
                    println!("  {a:<10} {d}");
                }
                println!("marker kinds (<Kind><n>q):");
                for (k, d) in gen::KINDS {
                    println!("  {k:<4} {d}");
                }
                return Ok(None);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "all" => o.areas.extend(gen::AREAS.iter().map(|a| a.0)),
            s => {
                let a = gen::AREAS
                    .iter()
                    .find(|a| a.0 == s)
                    .ok_or_else(|| format!("unknown area or option `{s}`\n{USAGE}"))?;
                o.areas.push(a.0);
            }
        }
    }
    if o.areas.is_empty() && o.docs.is_empty() {
        return Err(USAGE.into());
    }
    Ok(Some(o))
}

/// The engines and the reference cache.
pub struct Engines {
    folio: PathBuf,
    cache: PathBuf,
    pdflatex_id: String,
    tol: f64,
    xcheck: bool,
    ref_time: Mutex<(Duration, usize, usize)>,
    folio_time: Mutex<Duration>,
}

/// The result of checking one document.
pub enum Check {
    Done(Outcome),
    /// The reference has TeX errors (the generator wrote something invalid).
    RefError(String),
    /// folio wrote no PDF.
    FolioFailed(String),
}

impl Check {
    fn class(&self) -> Option<String> {
        match self {
            Check::Done(o) if o.mismatch() => o.class.clone(),
            Check::FolioFailed(_) => Some("folio failed".into()),
            _ => None,
        }
    }
}

fn cols_of(tex: &str) -> u8 {
    if let Some(c) = tex
        .lines()
        .next()
        .and_then(|l| l.split_once("cols="))
        .and_then(|(_, c)| c.chars().next())
    {
        return if c == '2' { 2 } else { 1 };
    }
    let class = tex
        .lines()
        .find(|l| l.contains("\\documentclass"))
        .unwrap_or("");
    let two =
        (class.contains("twocolumn") || class.contains("IEEEtran") || class.contains("reprint"))
            && !class.contains("onecolumn");
    if two {
        2
    } else {
        1
    }
}

/// The setup of an area-`paragraphs` document (`% difftest area=paragraphs setup=..`).
fn paragraphs_setup(tex: &str) -> Option<&str> {
    let first = tex.lines().next()?;
    if !first.contains("area=paragraphs") {
        return None;
    }
    first
        .split_whitespace()
        .find_map(|w| w.strip_prefix("setup="))
}

fn pdftotext_layout(pdf: &Path) -> Result<String> {
    let out = Command::new("pdftotext")
        .args(["-bbox-layout", "-enc", "UTF-8"])
        .arg(pdf)
        .arg("-")
        .output()
        .map_err(|e| format!("pdftotext: {e} (install poppler-utils)"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn pdftotext_bbox(pdf: &Path) -> Result<String> {
    let out = Command::new("pdftotext")
        .args(["-bbox"])
        .arg(pdf)
        .arg("-")
        .output()
        .map_err(|e| format!("pdftotext: {e} (install poppler-utils)"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl Engines {
    /// The reference PDF of `tex`, from the cache or a fresh pdflatex run.
    fn reference(&self, tex: &str) -> std::result::Result<PathBuf, String> {
        let key = util::Fnv::default()
            .update(self.pdflatex_id.as_bytes())
            .update(tex.as_bytes())
            .hex();
        let dir = self.cache.join(&key);
        let pdf = dir.join("t.pdf");
        let errors = dir.join("errors.txt");
        if errors.is_file() {
            let e = std::fs::read_to_string(&errors).unwrap_or_default();
            return if e.is_empty() && pdf.is_file() {
                self.ref_time.lock().map(|mut t| t.2 += 1).ok();
                Ok(pdf)
            } else {
                Err(e)
            };
        }
        let tmp = self.cache.join(format!(
            "tmp-{key}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join("t.tex"), tex).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("pdflatex");
        cmd.args(["-interaction=nonstopmode", "-halt-on-error", "t.tex"]);
        det_env(&mut cmd, &tmp);
        let t0 = Instant::now();
        let exit = util::run_with_timeout(&mut cmd, &tmp.join("out.txt"), TIMEOUT);
        let dt = t0.elapsed();
        self.ref_time
            .lock()
            .map(|mut t| {
                t.0 += dt;
                t.1 += 1;
            })
            .ok();
        let log = std::fs::read_to_string(tmp.join("t.log")).unwrap_or_default();
        let mut err: String = log
            .lines()
            .filter(|l| l.starts_with('!'))
            .take(3)
            .collect::<Vec<_>>()
            .join("; ");
        if err.is_empty() && !tmp.join("t.pdf").is_file() {
            err = format!("pdflatex wrote no PDF ({})", exit.describe());
        }
        for f in ["t.aux", "out.txt"] {
            let _ = std::fs::remove_file(tmp.join(f));
        }
        let _ = std::fs::write(tmp.join("errors.txt"), &err);
        if std::fs::rename(&tmp, &dir).is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        if err.is_empty() {
            Ok(pdf)
        } else {
            Err(err)
        }
    }

    /// Compile `tex` with folio in `wd`.
    fn folio(&self, tex: &str, wd: &Path) -> std::result::Result<PathBuf, String> {
        std::fs::create_dir_all(wd).map_err(|e| e.to_string())?;
        let src = wd.join("t.tex");
        std::fs::write(&src, tex).map_err(|e| e.to_string())?;
        let pdf = wd.join("t.pdf");
        let _ = std::fs::remove_file(&pdf);
        let mut cmd = Command::new(&self.folio);
        cmd.env("FOLIO_PACKS", "never")
            .args(["--fallback=never", "t.tex"]);
        det_env(&mut cmd, wd);
        let t0 = Instant::now();
        let exit = util::run_with_timeout(&mut cmd, &wd.join("folio.log"), TIMEOUT);
        if let Ok(mut t) = self.folio_time.lock() {
            *t += t0.elapsed();
        }
        if pdf.is_file() {
            Ok(pdf)
        } else {
            Err(format!(
                "folio: {} (see {})",
                exit.describe(),
                wd.join("folio.log").display()
            ))
        }
    }

    /// Compile and compare one document in work dir `wd`.
    pub fn check(&self, tex: &str, wd: &Path) -> Check {
        let rpdf = match self.reference(tex) {
            Ok(p) => p,
            Err(e) => return Check::RefError(e),
        };
        let fpdf = match self.folio(tex, &wd.join("folio")) {
            Ok(p) => p,
            Err(e) => return Check::FolioFailed(e),
        };
        let _ = std::fs::create_dir_all(wd.join("ref"));
        let _ = std::fs::copy(&rpdf, wd.join("ref/t.pdf"));
        let _ = std::fs::write(wd.join("ref/t.tex"), tex);
        if let Some(setup) = paragraphs_setup(tex) {
            // area `paragraphs`: the line breaks of every paragraph
            let (Ok(rb), Ok(fb)) = (pdftotext_layout(&rpdf), pdftotext_layout(&fpdf)) else {
                return Check::FolioFailed("pdftotext failed".into());
            };
            let pb = crate::conform::parbreak::agreement(&rb, &fb);
            let broken = pb.paragraphs - pb.agree;
            return Check::Done(Outcome {
                markers: pb.paragraphs,
                broken_paragraphs: broken,
                class: (broken > 0).then(|| format!("lines {setup}")),
                at: format!(
                    "{} of {} paragraphs break differently ({} not matched)",
                    broken,
                    pb.paragraphs,
                    pb.paragraphs - pb.matched
                ),
                ..Outcome::default()
            });
        }
        let cols = cols_of(tex);
        let (Ok(rb), Ok(fb)) = (pdftotext_bbox(&rpdf), pdftotext_bbox(&fpdf)) else {
            return Check::FolioFailed("pdftotext failed".into());
        };
        let (rm, rp) = compare::marks(&rb, cols);
        let (fm, fp) = compare::marks(&fb, cols);
        if tex.lines().next().is_some_and(|l| l.contains("area=math")) {
            // area `math`: marker x and y, then the paragraphs' line breaks
            let mut o = compare::compare_math(&rm, &fm, (rp, fp), self.tol);
            if let (Ok(rl), Ok(fl)) = (pdftotext_layout(&rpdf), pdftotext_layout(&fpdf)) {
                // paragraphs whose words align (formula glyphs extract differently
                // in the two PDFs, so unmatched paragraphs are not counted)
                // the text words only: formula glyphs come out in an order decided
                // by sub-bp noise, their scripts and fractions make lines of their own
                // (a break inside a formula moves the next marker's x or y instead)
                let text = |w: &str| {
                    let w = w.trim_end_matches(['.', ',', ';', ':']);
                    w.len() >= 3 && w.chars().all(|c| c.is_ascii_alphanumeric())
                };
                let pb = crate::conform::parbreak::agreement_of(&rl, &fl, &text);
                o.broken_paragraphs = pb.matched - pb.agree;
                if o.class.is_none() && o.broken_paragraphs > 0 {
                    o.class = Some("lines".into());
                    o.at = format!(
                        "{} of {} matched paragraphs break differently",
                        o.broken_paragraphs, pb.matched
                    );
                }
            }
            return Check::Done(o);
        }
        Check::Done(compare::compare(&rm, &fm, (rp, fp), self.tol, self.xcheck))
    }

    /// Shrink `tex` while it keeps the mismatch `class` (for a gap, of about the same
    /// size `dy`); work in `wd` with `jobs` compiles in parallel.
    pub fn reduce(&self, tex: &str, class: &str, dy: f64, wd: &Path, jobs: usize) -> String {
        let k = AtomicUsize::new(0);
        let test = |t: &str| {
            let d = wd.join(format!("r{}", k.fetch_add(1, Ordering::Relaxed)));
            let c = self.check(t, &d);
            let _ = std::fs::remove_dir_all(&d);
            match c {
                Check::Done(o) if o.mismatch() && o.class.as_deref() == Some(class) => {
                    dy == 0.0 || (o.dy - dy).abs() <= (dy.abs() / 2.0).max(1.0)
                }
                c => c.class().as_deref() == Some(class),
            }
        };
        reduce::reduce_doc(tex, jobs, &test)
    }
}

/// The class line of a document, short (`article 12pt,twocolumn`).
fn describe(tex: &str) -> String {
    if let Some(s) = paragraphs_setup(tex) {
        return format!("setup {s}");
    }
    if let Some(s) = tex
        .lines()
        .next()
        .filter(|l| l.contains("area=math"))
        .and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix("setup=")))
    {
        return format!("math {s}");
    }
    tex.lines()
        .find_map(|l| l.strip_prefix("\\documentclass"))
        .map(|l| {
            let (opts, cls) = l
                .strip_prefix('[')
                .and_then(|r| r.split_once(']'))
                .unwrap_or(("", l));
            format!("{} {opts}", cls.trim_matches(['{', '}']))
        })
        .unwrap_or_default()
}

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| util::root().join("target"), PathBuf::from)
}

fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FOLIO_DIFFTEST_CACHE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::var_os("HOME").map_or_else(
        || target_dir().join("difftest-cache"),
        |h| PathBuf::from(h).join(".cache/folio/difftest"),
    )
}

struct Job {
    name: String,
    tex: String,
    wd: PathBuf,
}

/// `cargo xtask difftest`.
pub fn main(args: &[String]) -> Result<()> {
    let Some(o) = parse(args)? else {
        return Ok(());
    };
    for tool in ["pdflatex", "pdftotext"] {
        if util::which(tool).is_none() {
            return Err(format!("difftest needs `{tool}` (TeX Live, poppler-utils)"));
        }
    }
    let folio = if let Some(b) = &o.bin {
        b.clone()
    } else {
        if o.build {
            util::run(util::cargo().args(["build", "--release", "-p", "folio-cli"]))?;
        }
        target_dir().join("release/folio")
    };
    if !folio.is_file() {
        return Err(format!("no folio binary at {}", folio.display()));
    }
    let cache = cache_dir();
    std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let pdflatex_id = util::capture(Command::new("pdflatex").arg("--version"))
        .and_then(|s| s.lines().next().map(str::to_string))
        .unwrap_or_default();
    let eng = Engines {
        folio: folio.clone(),
        cache,
        pdflatex_id,
        tol: o.tol,
        xcheck: o.xcheck,
        ref_time: Mutex::new((Duration::ZERO, 0, 0)),
        folio_time: Mutex::new(Duration::ZERO),
    };
    let work = o
        .keep
        .clone()
        .unwrap_or_else(|| target_dir().join("difftest"));
    let mut jobs = Vec::new();
    for d in &o.docs {
        let tex = std::fs::read_to_string(d).map_err(|e| format!("{}: {e}", d.display()))?;
        let stem = d
            .file_stem()
            .map_or("doc".into(), |s| s.to_string_lossy().into_owned());
        jobs.push(Job {
            wd: work.join(format!("doc-{stem}")),
            name: format!("doc-{stem}"),
            tex,
        });
    }
    for area in &o.areas {
        let g = gen::generator(area).ok_or("unknown area")?;
        let seeds: Vec<u64> = if o.seeds.is_empty() {
            (o.seed..o.seed + o.n).collect()
        } else {
            o.seeds.clone()
        };
        for seed in seeds {
            let d = g(seed);
            let name = format!("{}-{}", d.area, d.seed);
            jobs.push(Job {
                wd: work.join(&name),
                tex: d.tex,
                name,
            });
        }
    }
    println!(
        "difftest: {} document(s), folio {}, tolerance {}pt, -j {}",
        jobs.len(),
        folio.display(),
        o.tol,
        o.jobs
    );
    let t0 = Instant::now();
    let results: Vec<Mutex<Option<Check>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
    run_pool(o.jobs, jobs.len(), |i| {
        let j = &jobs[i];
        let _ = std::fs::remove_dir_all(&j.wd);
        let c = eng.check(&j.tex, &j.wd);
        if let Ok(mut r) = results[i].lock() {
            *r = Some(c);
        }
    });
    let results: Vec<Check> = results
        .into_iter()
        .map(|m| {
            m.into_inner()
                .ok()
                .flatten()
                .unwrap_or(Check::FolioFailed("not run".into()))
        })
        .collect();
    // report
    let mut classes: std::collections::BTreeMap<String, Vec<(String, f64)>> =
        std::collections::BTreeMap::new();
    let (mut bad, mut referr, mut failed) = (0, 0, 0);
    let mut to_reduce = Vec::new();
    for (j, c) in jobs.iter().zip(&results) {
        let desc = describe(&j.tex);
        match c {
            Check::Done(out) if out.mismatch() => {
                bad += 1;
                let class = out.class.clone().unwrap_or_default();
                println!("  {:<14} {:<28} {}", j.name, desc, out.summary());
                if o.verbose {
                    for d in out.diffs.iter().take(5) {
                        println!(
                            "      {} ref {} folio {}",
                            d.reference.name,
                            d.reference.pos(),
                            d.folio.as_ref().map_or("absent".into(), compare::Mark::pos)
                        );
                    }
                }
                classes
                    .entry(class.clone())
                    .or_default()
                    .push((j.name.clone(), out.dy));
                to_reduce.push((j, class, out.dy));
            }
            Check::Done(out) => {
                if o.verbose {
                    println!("  {:<14} {:<28} ok ({} markers)", j.name, desc, out.markers);
                }
                if o.keep.is_none() {
                    let _ = std::fs::remove_dir_all(&j.wd);
                }
            }
            Check::RefError(e) => {
                referr += 1;
                println!(
                    "  {:<14} {:<28} reference has TeX errors: {e}",
                    j.name, desc
                );
            }
            Check::FolioFailed(e) => {
                failed += 1;
                println!("  {:<14} {:<28} {e}", j.name, desc);
                classes
                    .entry("folio failed".into())
                    .or_default()
                    .push((j.name.clone(), 0.0));
            }
        }
    }
    let valid = jobs.len() - referr;
    println!(
        "\nmismatching: {} of {valid} (reference errors {referr}, folio failures {failed})",
        bad + failed
    );
    if !classes.is_empty() {
        let mut ranked: Vec<_> = classes.into_iter().collect();
        ranked.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        println!("classes (first localised difference per document):");
        for (class, docs) in &ranked {
            let mut dys: Vec<f64> = docs.iter().map(|d| d.1).collect();
            dys.sort_by(f64::total_cmp);
            let med = dys[dys.len() / 2];
            let mut eg = String::new();
            for (n, _) in docs.iter().take(4) {
                let _ = write!(eg, " {n}");
            }
            let dy = if med == 0.0 {
                String::new()
            } else {
                format!("median {med:+.2}pt")
            };
            println!("  {:>4}  {class:<22} {dy:<18} e.g.{eg}", docs.len());
        }
    }
    let (rt, rn, rc) = eng.ref_time.lock().map(|t| *t).unwrap_or_default();
    let ft = eng.folio_time.lock().map(|t| *t).unwrap_or_default();
    println!(
        "time: pdflatex {:.1}s for {rn} run(s) ({rc} cached), folio {:.1}s for {} run(s); wall {:.1}s",
        rt.as_secs_f64(),
        ft.as_secs_f64(),
        jobs.len() - referr,
        t0.elapsed().as_secs_f64()
    );
    if bad > 0 {
        println!("work directories: {}", work.display());
    }
    if o.reduce && !to_reduce.is_empty() {
        println!("\nreducing {} document(s)..", to_reduce.len());
        for (j, class, dy) in &to_reduce {
            let out = eng.reduce(&j.tex, class, *dy, &j.wd.join("reduce"), o.jobs);
            let path = j.wd.join("reduced.tex");
            let _ = std::fs::write(&path, &out);
            let _ = std::fs::remove_dir_all(j.wd.join("reduce"));
            println!(
                "  {:<14} {class:<22} {:>3} lines  {}",
                j.name,
                out.lines().count(),
                path.display()
            );
        }
    }
    Ok(())
}

/// The outcome of one area at a fixed seed range, for `cargo xtask goal` (G2).
pub struct AreaSummary {
    /// Documents whose reference compiled.
    pub valid: usize,
    /// Of those, mismatching or folio failed.
    pub mismatching: usize,
    /// Mismatch classes, most documents first: (class, documents, first seeds).
    pub classes: Vec<(String, usize, Vec<String>)>,
    pub secs: f64,
}

/// Generate `n` documents of `area` (seeds `seed..seed+n`), check each with `folio`
/// on `jobs` threads and summarise, without printing (the pdflatex cache is shared
/// with `cargo xtask difftest`; work directories are removed).
pub fn area_summary(
    area: &str,
    n: u64,
    seed: u64,
    jobs: usize,
    folio: &Path,
) -> Result<AreaSummary> {
    let g = gen::generator(area).ok_or_else(|| format!("unknown difftest area `{area}`"))?;
    let cache = cache_dir();
    std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let eng = Engines {
        folio: folio.to_path_buf(),
        cache,
        pdflatex_id: util::capture(Command::new("pdflatex").arg("--version"))
            .and_then(|s| s.lines().next().map(str::to_string))
            .unwrap_or_default(),
        tol: 1.5,
        // the goal's gate counts vertical mismatches (`--x` is a diagnostic)
        xcheck: false,
        ref_time: Mutex::new((Duration::ZERO, 0, 0)),
        folio_time: Mutex::new(Duration::ZERO),
    };
    let work = target_dir().join("goal/difftest");
    let docs: Vec<(String, String)> = (seed..seed + n)
        .map(|s| {
            let d = g(s);
            (format!("{}-{}", d.area, d.seed), d.tex)
        })
        .collect();
    let t0 = Instant::now();
    let classes: Mutex<std::collections::BTreeMap<String, Vec<String>>> = Mutex::default();
    let (valid, bad) = (AtomicUsize::new(0), AtomicUsize::new(0));
    run_pool(jobs, docs.len(), |i| {
        let (name, tex) = &docs[i];
        let wd = work.join(name);
        let c = eng.check(tex, &wd);
        let _ = std::fs::remove_dir_all(&wd);
        if matches!(c, Check::RefError(_)) {
            return;
        }
        valid.fetch_add(1, Ordering::Relaxed);
        if let Some(class) = c.class() {
            bad.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut m) = classes.lock() {
                m.entry(class).or_default().push(name.clone());
            }
        }
    });
    let mut ranked: Vec<(String, usize, Vec<String>)> = classes
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .map(|(c, mut d)| {
            d.sort_by_key(|n| {
                n.rsplit('-')
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
            });
            (c, d.len(), d.into_iter().take(3).collect())
        })
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(AreaSummary {
        valid: valid.into_inner(),
        mismatching: bad.into_inner(),
        classes: ranked,
        secs: t0.elapsed().as_secs_f64(),
    })
}

/// Run `f(0..n)` on `jobs` threads.
fn run_pool(jobs: usize, n: usize, f: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(n).max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s9_2_columns_and_description() {
        assert_eq!(cols_of("% difftest area=x seed=1 cols=2\n"), 2);
        assert_eq!(cols_of("\\documentclass[conference]{IEEEtran}\n"), 2);
        assert_eq!(cols_of("\\documentclass[12pt]{article}\n"), 1);
        assert_eq!(
            describe("\\documentclass[12pt,twocolumn]{article}\n"),
            "article 12pt,twocolumn"
        );
    }
}
