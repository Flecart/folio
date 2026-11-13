//! `cargo xtask corpus <set|all> fetch|build-ref|run|report|all`: folio on sets of real
//! documents (`tests/corpus-sets/<set>.toml`: `arxiv` papers, long-form `books`, `beamer`
//! talks), against pdflatex. `cargo xtask arxiv <cmd>` is an alias of
//! `cargo xtask corpus arxiv <cmd>`.
//!
//! The sources are not in the repository (licences): they are downloaded into a cache
//! outside it, `$FOLIO_CORPUS_CACHE/<set>` or `~/.cache/folio/corpus/<set>/` (for the
//! arXiv set also `$FOLIO_ARXIV_CACHE`, and the pre-existing `~/.cache/folio/arxiv`):
//!
//! ```text
//! dl/...                   downloads (see fetch.rs): e-prints, archives, git checkouts
//! src/<key>/               the document root, pristine; .folio-source.json = detection
//! ref/<key>/               pdflatex build (work/), meta.json, extraction (ex/)
//! run/<key>/               folio build log, result.json, extraction (ex/), sbs/*.png
//! ```
//!
//! * `fetch` downloads at most one source every [`fetch::REQUEST_INTERVAL`], never
//!   re-downloads, verifies archive hashes and git commits, and stops at a per-set cap.
//! * `build-ref` runs pdflatex with the tools the document needs (bibtex or biber,
//!   makeindex for every `.idx`, makeglossaries, memoir glossaries, nomencl), rerunning
//!   while the log asks, with a timeout: the CLI's fallback driver
//!   (`crates/folio-cli/src/latexmk.rs`, mounted here by `#[path]`, SPEC §9.3), so a
//!   reference and `folio --fallback` build a document the same way; documents that need xelatex/lualatex are
//!   skipped and recorded. The TeX errors of the main `.log` go into `meta.json`
//!   (`tex_errors`, `tex_error_list`; `reflog.rs`): such a reference is invalid.
//! * `run` compiles with the release folio (`--fallback=never`), then measures one more
//!   pdflatex run in the finished reference dir (the steady-state per-run cost), and
//!   compares the PDFs: pages, word similarity, blank pages, the visual flags of
//!   `conform` ([`crate::conform::vdiff`], rendered in chunks so 600-page books fit on
//!   disk), time and peak RSS, folio's diagnostic codes, crashes and timeouts, the
//!   reference's TeX errors (`ref_errors`) and the first divergence
//!   (`first_divergence`: page, line, both texts, source line, drift pattern;
//!   [`conform::diverge`]). Runs are serial so timings don't compete.
//! * `compare REF.pdf FOLIO.pdf` does the same for any two PDFs (private papers), and
//!   refuses a reference whose log has TeX errors unless `--allow-ref-errors`.
//!   Its metrics are [`compare_metrics`], which `cargo xtask goal` (G1) also uses, as
//!   it uses [`fallback_run`] (G4) and [`ref_invalid`] (G3).
//! * `report` writes `target/corpus/report.md` (references with TeX errors, left out
//!   of the metrics; per set: composition, aggregates, ranked gaps, worst documents,
//!   first divergence by page; long-book scaling) and `target/corpus/results.json`,
//!   and copies the side-by-sides of flagged pages to `target/corpus/sbs/<set>/`.

mod fetch;
// the latexmk-like driver, shared with the CLI's fallback so the two cannot drift
#[path = "../../../crates/folio-cli/src/latexmk.rs"]
mod latexmk;
mod manifest;
mod reflog;
mod report;
mod source;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::conform::{self, diverge, metrics, parbreak, perf, vdiff};
use crate::util::{self, Exit, Result};

pub use manifest::{Paper, Source};

/// The sets, in report order.
pub const SETS: &[&str] = &["arxiv", "books", "beamer", "journals", "templates"];
/// Etiquette cap on the sources ever downloaded into one set's cache.
const MAX_DOWNLOADS_ARXIV: usize = 60;
const MAX_DOWNLOADS_OTHER: usize = 25;
/// Default timeouts: one pdflatex run, and one folio compile (arXiv / long sets).
const REF_TIMEOUT: Duration = Duration::from_secs(600);
const FOLIO_TIMEOUT_ARXIV: Duration = Duration::from_secs(180);
const FOLIO_TIMEOUT_OTHER: Duration = Duration::from_secs(600);
/// Pages rendered at a time for the visual flags (bounded disk use on long books).
const VISUAL_CHUNK: usize = 40;
/// Side-by-sides kept per document (the pages with the most flags).
pub const SBS_PER_DOC: usize = 4;
/// Word-similarity budget: the edit distance is computed exactly up to this many
/// edits (Myers is O((n+m)·d)); beyond, the ratio is reported as "below floor".
const MAX_EDITS: f64 = 30_000.0;

const USAGE: &str = "\
cargo xtask corpus <SET|all> <fetch|build-ref|run|report|all> [IDS..] [options]
  SET         arxiv, books, beamer (tests/corpus-sets/<SET>.toml), or all
  fetch       download + unpack the sources (cached; 1 request / 3 s; pinned hashes/commits)
  build-ref   pdflatex (+ bibtex/biber/makeindex/makeglossaries, reruns) reference builds
                                                  [--timeout SECS] [-j N] [--force]
  run         folio vs the reference              [--timeout SECS] [--no-build] [--force]
                                                  [--bin FILE (default: snapshot of target/release/folio)]
                                                  [--reuse-pdflatex (keep the last run's pdflatex timing)]
                                                  [--timing-runs N (default 3: the minimum of N
                                                  runs each of folio and pdflatex, timed one at a
                                                  time across the -j workers)]
  report      target/corpus/report.md + results.json + sbs/ (always over every set)
  all         fetch, build-ref, run, report
cargo xtask corpus compare REF.pdf FOLIO.pdf [--sbs DIR] [--json FILE] [--src DIR]
              [--ref-log FILE] [--allow-ref-errors]
              the run metrics for any two PDFs (private papers): pages, similarity (and in
              column order), visual flags per page; side-by-sides of the worst pages; the
              first divergence (page, line, both texts, source file:line under --src,
              default REF's directory) and the drift pattern; refuses a reference whose
              log (default REF.log) has TeX errors
cargo xtask arxiv <cmd> ..  is  cargo xtask corpus arxiv <cmd> ..
Cache: $FOLIO_CORPUS_CACHE/<SET> or ~/.cache/folio/corpus/<SET>";

const COMPARE_USAGE: &str = "usage: corpus compare REF.pdf FOLIO.pdf [--sbs DIR] [--json FILE] \
                             [--src DIR] [--ref-log FILE] [--allow-ref-errors]";

struct Opts {
    ids: Vec<String>,
    timeout: Option<Duration>,
    jobs: usize,
    build: bool,
    force: bool,
    /// `--bin FILE`: this folio instead of (a snapshot of) target/release/folio.
    bin: Option<PathBuf>,
    /// `--reuse-pdflatex`: keep the pdflatex timing of the document's previous run
    /// instead of timing pdflatex again (faster iteration on folio changes).
    reuse_pdflatex: bool,
    /// `--timing-runs N`: folio and pdflatex are each timed N times, the minimum kept.
    timing_runs: usize,
}

/// The default number of timed runs of each engine (`--timing-runs`).
pub(crate) const TIMING_RUNS: usize = 3;

/// Timed runs hold this lock, so that no two of them overlap whatever `-j` is (folio is
/// multithreaded: a concurrent compile takes its cores and its turbo headroom). The
/// untimed work of the workers (references, comparisons) still runs alongside.
static TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `run` `n` times (at least once) under [`TIMING`]; the first run's exit and the
/// minimum seconds and maximum peak RSS over the runs. A run that times out, cannot
/// start or is killed by a signal ends the repetition (its time is not a compile's); an
/// exit with errors is a compile (folio's exit 1 still writes the PDF).
pub(crate) fn timed_min(
    n: usize,
    mut run: impl FnMut() -> (Exit, f64, Option<u64>),
) -> (Exit, f64, Option<u64>) {
    let once = |run: &mut dyn FnMut() -> (Exit, f64, Option<u64>)| {
        let _g = TIMING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        run()
    };
    let (exit, mut secs, mut rss) = once(&mut run);
    let finished = |e: &Exit| matches!(e, Exit::Status(s) if s.code().is_some());
    if !finished(&exit) {
        return (exit, secs, rss);
    }
    for _ in 1..n {
        let (e, t, r) = once(&mut run);
        if !finished(&e) {
            break;
        }
        secs = secs.min(t);
        rss = rss.max(r);
    }
    (exit, secs, rss)
}

/// One loaded set.
pub struct Set {
    pub name: String,
    pub cache: PathBuf,
    pub papers: Vec<Paper>,
}

/// `cargo xtask arxiv ..`: the arXiv set.
pub fn arxiv_alias(args: &[String]) -> Result<()> {
    let mut a = vec!["arxiv".to_string()];
    a.extend_from_slice(args);
    main(&a)
}

pub fn main(args: &[String]) -> Result<()> {
    let Some((set, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    if matches!(set.as_str(), "help" | "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if set == "compare" {
        return compare(rest);
    }
    let Some((cmd, rest)) = rest.split_first() else {
        return Err(USAGE.into());
    };
    let names: Vec<&str> = if set == "all" {
        SETS.to_vec()
    } else if SETS.contains(&set.as_str())
        || util::root()
            .join(format!("tests/corpus-sets/{set}.toml"))
            .is_file()
    {
        vec![set.as_str()]
    } else {
        return Err(format!("corpus: unknown set `{set}`\n{USAGE}"));
    };
    let mut o = Opts {
        ids: Vec::new(),
        timeout: None,
        jobs: 4,
        build: true,
        force: false,
        bin: None,
        reuse_pdflatex: false,
        timing_runs: TIMING_RUNS,
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--timeout" => {
                let v: f64 = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("--timeout needs seconds")?;
                o.timeout = Some(Duration::from_secs_f64(v));
            }
            "-j" | "--jobs" => {
                o.jobs = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("-j needs a number")?;
                o.jobs = o.jobs.max(1);
            }
            "--no-build" => o.build = false,
            "--bin" => {
                o.bin = Some(PathBuf::from(it.next().ok_or("--bin needs a file")?));
                o.build = false;
            }
            "--force" => o.force = true,
            "--reuse-pdflatex" => o.reuse_pdflatex = true,
            "--timing-runs" => {
                o.timing_runs = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("--timing-runs needs a number")?;
                o.timing_runs = o.timing_runs.max(1);
            }
            s if s.starts_with('-') => {
                return Err(format!("corpus: unknown option `{s}`\n{USAGE}"))
            }
            s => o.ids.push(s.to_string()),
        }
    }
    let mut sets = Vec::new();
    for n in &names {
        let s = load_set(n, &o.ids)?;
        if !s.papers.is_empty() {
            sets.push(s);
        }
    }
    if sets.is_empty() {
        return Err(format!("no manifest document matches {:?}", o.ids));
    }
    for s in &sets {
        std::fs::create_dir_all(&s.cache).map_err(|e| format!("{}: {e}", s.cache.display()))?;
        eprintln!(
            "corpus {}: {} document(s), cache {}",
            s.name,
            s.papers.len(),
            s.cache.display()
        );
    }
    // The report always covers every set (the results come from the caches).
    let report = || -> Result<()> {
        let all: Vec<Set> = SETS.iter().filter_map(|n| load_set(n, &[]).ok()).collect();
        report::write(&all)
    };
    match cmd.as_str() {
        "fetch" => fetch_all(&sets),
        "build-ref" => {
            for s in &sets {
                build_refs(s, &o);
            }
            Ok(())
        }
        "run" => {
            let bin = folio_bin(&o, &sets[0].cache)?;
            for s in &sets {
                run_all(s, &o, &bin);
            }
            Ok(())
        }
        "report" => report(),
        "all" => {
            fetch_all(&sets)?;
            for s in &sets {
                build_refs(s, &o);
            }
            let bin = folio_bin(&o, &sets[0].cache)?;
            for s in &sets {
                run_all(s, &o, &bin);
            }
            report()
        }
        other => Err(format!("corpus: unknown subcommand `{other}`\n{USAGE}")),
    }
}

pub fn manifest_path(set: &str) -> PathBuf {
    util::root().join(format!("tests/corpus-sets/{set}.toml"))
}

fn load_set(name: &str, ids: &[String]) -> Result<Set> {
    let path = manifest_path(name);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut papers = manifest::parse(name, &text)?;
    if !ids.is_empty() {
        papers.retain(|p| {
            ids.iter()
                .any(|i| p.id.starts_with(i.as_str()) || p.key() == *i)
        });
    }
    Ok(Set {
        name: name.to_string(),
        cache: cache_dir(name),
        papers,
    })
}

fn home_cache() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// `$FOLIO_CORPUS_CACHE/<set>`, else `~/.cache/folio/corpus/<set>` (`$XDG_CACHE_HOME`
/// honoured). For `arxiv`, `$FOLIO_ARXIV_CACHE` wins, and an existing pre-corpus cache
/// `~/.cache/folio/arxiv` is linked in rather than downloaded again.
pub fn cache_dir(set: &str) -> PathBuf {
    if let Some(d) = std::env::var_os("FOLIO_CORPUS_CACHE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join(set);
    }
    if set == "arxiv" {
        if let Some(d) = std::env::var_os("FOLIO_ARXIV_CACHE").filter(|d| !d.is_empty()) {
            return PathBuf::from(d);
        }
    }
    let base = home_cache().join("folio/corpus");
    let dir = base.join(set);
    if set == "arxiv" {
        let legacy = home_cache().join("folio/arxiv");
        if legacy.is_dir() && std::fs::symlink_metadata(&dir).is_err() {
            let _ = std::fs::create_dir_all(&base);
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&legacy, &dir);
        }
    }
    dir
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn write_json(p: &Path, v: &Value) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        p,
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", p.display()))
}

// --------------------------------------------------------------------------- fetch

fn fetch_all(sets: &[Set]) -> Result<()> {
    let mut polite = fetch::Polite::default();
    for s in sets {
        let cap = if s.name == "arxiv" {
            MAX_DOWNLOADS_ARXIV
        } else {
            MAX_DOWNLOADS_OTHER
        };
        for p in &s.papers {
            let key = p.key();
            if let Some(why) = &p.skip {
                eprintln!("  {key:<28} skipped (not fetched): {why}");
                continue;
            }
            if let Err(e) = fetch::ensure(p, &s.cache, &mut polite, cap) {
                eprintln!("  {key}: {e}");
                if e.contains("(cap ") {
                    return Err(format!("fetch: {e}"));
                }
                continue;
            }
            match prepare_source(p, &s.cache) {
                Ok(info) => eprintln!(
                    "  {key:<28} {:<8} main={:<40} class={:<12} engine={} bib={} index={}{}",
                    p.source.kind(),
                    info.main.as_deref().unwrap_or("?"),
                    info.class.as_deref().unwrap_or("?"),
                    info.engine,
                    info.bib,
                    info.index,
                    p.class
                        .as_ref()
                        .filter(|c| info.class.as_ref() != Some(*c))
                        .map_or(String::new(), |c| format!("  (manifest expects class {c})"))
                ),
                Err(e) => eprintln!("  {key}: {e}"),
            }
        }
    }
    Ok(())
}

/// A fingerprint of what the prepared source depends on in the manifest.
fn source_fingerprint(p: &Paper) -> String {
    format!(
        "{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}",
        p.source.kind(),
        p.source.pin(),
        p.subdir,
        p.main,
        p.files,
        p.engine,
        p.wrap
    )
}

/// Unpack/copy (once) and scan the source; the result is cached in `.folio-source.json`.
fn prepare_source(p: &Paper, cache: &Path) -> Result<source::Info> {
    let key = p.key();
    let src = cache.join("src").join(&key);
    let meta = src.join(".folio-source.json");
    let fp = source_fingerprint(p);
    if let Some(v) = read_json(&meta) {
        let same = match p.source {
            // pre-corpus caches have no fingerprint
            Source::Arxiv { .. } => v["manifest_main"].as_str() == p.main.as_deref(),
            _ => v["fingerprint"].as_str() == Some(&fp),
        };
        if same && v["info"]["index"].is_string() {
            return Ok(source::Info::from_json(&v["info"]));
        }
    }
    let loc = fetch::location(p, cache);
    if !loc.exists() {
        return Err(format!(
            "not downloaded (run `cargo xtask corpus {} fetch`)",
            p.set
        ));
    }
    let _ = std::fs::remove_dir_all(&src);
    let kind = if let Source::Arxiv { .. } = &p.source {
        let kind = source::unpack(&loc, &src, &p.id)?;
        if kind == source::Kind::Pdf {
            return Err("the e-print is a PDF (no source)".into());
        }
        kind.name()
    } else {
        let root = p.subdir.as_ref().map_or(loc.clone(), |d| loc.join(d));
        if !root.is_dir() {
            return Err(format!("no directory `{}` in the source", root.display()));
        }
        link_tree(&root, &src).map_err(|e| format!("copy {}: {e}", root.display()))?;
        source::remove_symlinks(&src);
        p.source.kind()
    };
    for spec in &p.files {
        let (rel, content) = spec
            .split_once('=')
            .map_or((spec.as_str(), String::new()), |(a, b)| {
                (a, format!("{b}\n"))
            });
        let f = src.join(rel);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        // never write through a hard link into the download
        let _ = std::fs::remove_file(&f);
        std::fs::write(&f, content).map_err(|e| e.to_string())?;
    }
    let mut main = source::detect_main(&src, p.main.as_deref());
    let mut info = source::scan(&src, main.as_deref());
    if let (Some(w), Some(m)) = (&p.wrap, main.clone()) {
        // The wrapper sits next to the main file, so relative inputs still resolve.
        let mp = Path::new(&m);
        let stem = mp
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let wrapped = mp.with_file_name(format!("{stem}-folio-wrap.tex"));
        std::fs::write(src.join(&wrapped), format!("{w}\\input{{{stem}}}\n"))
            .map_err(|e| e.to_string())?;
        main = Some(wrapped.to_string_lossy().into_owned());
        info.main.clone_from(&main);
    }
    if let Some(e) = &p.engine {
        if *e != info.engine {
            info.engine_reason = Some(if e == "pdflatex" {
                format!(
                    "manifest says pdflatex (scan guessed {}: {})",
                    info.engine,
                    info.engine_reason.as_deref().unwrap_or("?")
                )
            } else {
                format!("manifest: the document needs {e}")
            });
            info.engine.clone_from(e);
        }
    }
    write_json(
        &meta,
        &json!({ "kind": kind, "manifest_main": p.main, "fingerprint": fp, "info": info.to_json() }),
    )?;
    Ok(info)
}

/// Mirror `from` into `to` with hard links (copies across file systems): `src/` is
/// never built in, and the build work copies are real copies, so the download stays
/// pristine while long books are not stored twice.
fn link_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dst = to.join(e.file_name());
        let ft = e.file_type()?;
        if ft.is_dir() {
            link_tree(&e.path(), &dst)?;
        } else if ft.is_file() && std::fs::hard_link(e.path(), &dst).is_err() {
            std::fs::copy(e.path(), &dst)?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ reference build

fn work_copy(src: &Path, wd: &Path) -> Result<()> {
    if wd.exists() {
        std::fs::remove_dir_all(wd).map_err(|e| format!("{}: {e}", wd.display()))?;
    }
    conform::copy_dir(src, wd).map_err(|e| format!("copy {}: {e}", src.display()))
}

/// The deterministic environment, plus the manifest's `texinputs` (relative to the
/// document root `root`) on TEXINPUTS/BIBINPUTS/BSTINPUTS.
fn tex_env(cmd: &mut Command, dir: &Path, root: &Path, p: &Paper) {
    conform::det_env(cmd, dir);
    if !p.texinputs.is_empty() {
        let mut v: Vec<String> = p
            .texinputs
            .iter()
            .map(|t| root.join(t).to_string_lossy().into_owned())
            .collect();
        v.insert(0, ".".into());
        let s = format!("{}:", v.join(":"));
        for k in ["TEXINPUTS", "BIBINPUTS", "BSTINPUTS", "MPINPUTS"] {
            cmd.env(k, &s);
        }
    }
}

/// [`tex_env`] as the shared driver's tool environment (`None`: removed).
fn tool_env(dir: &Path, root: &Path, p: &Paper) -> Vec<(String, Option<std::ffi::OsString>)> {
    let mut c = Command::new("true");
    tex_env(&mut c, dir, root, p);
    c.get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(std::ffi::OsStr::to_os_string),
            )
        })
        .collect()
}

fn pdflatex_cmd(main_dir: &Path, root: &Path, main: &str, p: &Paper) -> Command {
    let mut cmd = Command::new("pdflatex");
    cmd.args(["-interaction=nonstopmode", "-file-line-error"])
        .arg(main);
    tex_env(&mut cmd, main_dir, root, p);
    cmd
}

fn build_refs(s: &Set, o: &Opts) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for _ in 0..o.jobs.min(s.papers.len()) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(p) = s.papers.get(i) else { break };
                match build_ref(p, &s.cache, o) {
                    Ok(m) => eprintln!(
                        "  ref {:<28} {} {}",
                        p.key(),
                        m["status"].as_str().unwrap_or("?"),
                        m["reason"].as_str().map_or_else(
                            || format!(
                                "pages {} runs {} tools {}",
                                m["pages"], m["runs"], m["tools"]
                            ),
                            str::to_string
                        )
                    ),
                    Err(e) => eprintln!("  ref {:<28} error: {e}", p.key()),
                }
            });
        }
    });
}

fn file_text(p: &Path) -> String {
    std::fs::read(p)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// The pdflatex reference build of one document; returns (and caches) its meta.json.
fn build_ref(p: &Paper, cache: &Path, o: &Opts) -> Result<Value> {
    let key = p.key();
    let dir = cache.join("ref").join(&key);
    let meta_path = dir.join("meta.json");
    if !o.force {
        if let Some(m) = read_json(&meta_path) {
            return Ok(m);
        }
    }
    let skip = |why: String| -> Result<Value> {
        let m = json!({ "status": "skipped", "reason": why });
        write_json(&meta_path, &m)?;
        Ok(m)
    };
    if let Some(s) = &p.skip {
        return skip(s.clone());
    }
    let info = match prepare_source(p, cache) {
        Ok(i) => i,
        Err(e) => return skip(e),
    };
    if info.engine != "pdflatex" {
        return skip(format!(
            "needs {} ({})",
            info.engine,
            info.engine_reason.as_deref().unwrap_or("?")
        ));
    }
    let Some(main) = info.main.clone() else {
        return skip("no main file found".into());
    };
    let wd = dir.join("work");
    work_copy(&cache.join("src").join(&key), &wd)?;
    let main_path = wd.join(&main);
    let main_dir = main_path.parent().unwrap_or(&wd).to_path_buf();
    let main_file = main_path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = main_file.trim_end_matches(".tex").to_string();
    // Sources often ship their PDF (TeX Live docs, templates): never mistake it for output.
    let _ = std::fs::remove_file(main_dir.join(format!("{stem}.pdf")));
    let timeout = o.timeout.unwrap_or(REF_TIMEOUT);
    let meter = perf::Meter::probe(&dir);
    let t = Instant::now();
    let mut peak: Option<u64> = None;
    let mut exit = Exit::Timeout;
    // the same driver as the CLI's fallback (SPEC §9.3), in place
    let job = latexmk::Job {
        dir: &main_dir,
        out: &main_dir,
        stem: &stem,
        tool_env: tool_env(&main_dir, &wd, p),
        bib_hint: Some(info.bib.as_str()),
    };
    let rep = latexmk::drive(
        &job,
        &mut || pdflatex_cmd(&main_dir, &wd, &main_file, p),
        &mut |step, cmd| {
            let log = match step {
                latexmk::Step::Engine(n) => format!("run{n}.out"),
                latexmk::Step::Tool { label, .. } if label.starts_with("bib") => "bib.out".into(),
                latexmk::Step::Tool { run, index, .. } => format!("index{run}-{index}.out"),
            };
            let (e, _, rss) = meter.run(cmd, &dir.join(log), timeout);
            peak = peak.max(rss);
            let o = match &e {
                Exit::Timeout | Exit::SpawnError(_) => latexmk::Outcome::Stop,
                Exit::Status(s) if s.success() => latexmk::Outcome::Ok,
                Exit::Status(_) => latexmk::Outcome::Failed,
            };
            if matches!(step, latexmk::Step::Engine(_)) {
                exit = e;
            }
            o
        },
    );
    let runs = rep.runs;
    let mut tools: Vec<String> = rep
        .tools
        .iter()
        .map(|(t, ok)| format!("{t} (exit {})", if *ok { "0" } else { "failed" }))
        .collect();
    tools.extend(rep.missing.iter().map(|t| format!("{t} (missing)")));
    let secs = t.elapsed().as_secs_f64();
    let pdf = main_dir.join(format!("{stem}.pdf"));
    let ok = pdf.is_file();
    let mut m = json!({
        "status": if ok { "ok" } else if matches!(exit, Exit::Timeout) { "timeout" } else { "failed" },
        "exit": exit.describe(),
        "runs": runs,
        "tools": tools,
        "driver": rep.summary("pdflatex"),
        "bib": tools.iter().find(|t| t.starts_with("bib")),
        "build_secs": secs,
        "build_rss_kb": peak,
        "main": main,
        "info": info.to_json(),
    });
    // TeX errors make the reference invalid (SPEC §9.2, reflog.rs)
    let errs = reflog::tex_errors(&file_text(&main_dir.join(format!("{stem}.log"))));
    (m["tex_errors"], m["tex_error_list"]) = reflog::meta_fields(&errs);
    if ok {
        let ex_dir = dir.join("ex");
        let _ = std::fs::remove_dir_all(&ex_dir);
        std::fs::create_dir_all(&ex_dir).map_err(|e| e.to_string())?;
        std::fs::copy(&pdf, ex_dir.join("ref.pdf")).map_err(|e| e.to_string())?;
        m["pages"] = json!(pdf_pages(&pdf));
    }
    write_json(&meta_path, &m)?;
    Ok(m)
}

fn pdf_pages(pdf: &Path) -> Option<usize> {
    let info = util::capture(Command::new("pdfinfo").arg(pdf))?;
    info.lines()
        .find_map(|l| l.strip_prefix("Pages:"))
        .and_then(|n| n.trim().parse().ok())
}

// ---------------------------------------------------------------------- folio run

/// The folio binary to run: `--bin`, else a snapshot of target/release/folio (built
/// first unless `--no-build`), since other sessions may rebuild it during a run.
fn folio_bin(o: &Opts, cache: &Path) -> Result<PathBuf> {
    if let Some(b) = &o.bin {
        return Ok(b.clone());
    }
    let root = util::root();
    let bin = root.join("target/release/folio");
    if o.build {
        let mut b = util::cargo();
        b.args(["build", "--release", "-p", "folio-cli"]);
        if let Err(e) = util::run(&mut b) {
            eprintln!("corpus: warning: {e}; using whatever folio binary exists");
        }
    }
    if !bin.is_file() {
        return Err(format!("{} not found", bin.display()));
    }
    let snap = cache.join("bin").join(format!("folio-{}", mtime(&bin)));
    if !snap.is_file() {
        std::fs::create_dir_all(cache.join("bin")).map_err(|e| e.to_string())?;
        std::fs::copy(&bin, &snap).map_err(|e| format!("snapshot {}: {e}", bin.display()))?;
    }
    eprintln!(
        "corpus: folio {} ({})",
        snap.display(),
        util::git_rev().unwrap_or_default()
    );
    Ok(snap)
}

fn run_all(s: &Set, o: &Opts, bin: &Path) {
    let meter = perf::Meter::probe(&s.cache.join("perf")).pinned();
    for p in &s.papers {
        match run_one(p, &s.cache, o, bin, &meter) {
            Ok(r) => eprintln!(
                "  run {:<28} {:<8} pages {}/{} sim {} flags {} folio {}s/{}MB",
                p.key(),
                r["status"].as_str().unwrap_or("?"),
                r["pages"]["folio"],
                r["pages"]["ref"],
                r["similarity"]
                    .as_f64()
                    .map_or("-".into(), |s| format!("{s:.3}")),
                r["vdiff_cell"].as_str().unwrap_or("-"),
                r["folio"]["secs"]
                    .as_f64()
                    .map_or("-".into(), |s| format!("{s:.2}")),
                r["folio"]["rss_kb"]
                    .as_f64()
                    .map_or("-".into(), |k| format!("{:.0}", k / 1024.0)),
            ),
            Err(e) => eprintln!("  run {:<28} error: {e}", p.key()),
        }
    }
}

/// The diagnostics of a folio log: (code, message) of each `warning[..]:`/`error[..]:`
/// header line, plus `fatal:` lines and a panic message as code `PANIC`.
pub fn diagnostics(log: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for l in log.lines() {
        for r in [l.strip_prefix("warning["), l.strip_prefix("error[")]
            .into_iter()
            .flatten()
        {
            if let Some((code, msg)) = r.split_once("]: ") {
                out.push((code.to_string(), msg.to_string()));
            }
        }
        if let Some(m) = l.strip_prefix("fatal: ") {
            out.push(("FATAL".into(), m.to_string()));
        }
        if l.contains("panicked at") {
            out.push(("PANIC".into(), l.trim().to_string()));
        }
    }
    out
}

/// Text extraction of one PDF: plain and `-layout` text, the `-bbox-layout` lines and
/// the links (`mutool run`), cached next to the PDF.
struct TextEx {
    raw: String,
    layout: String,
    bbox: String,
    links: Option<String>,
}

fn text_extract(pdf: &Path, dir: &Path) -> Result<TextEx> {
    let raw = conform::pdftotext(pdf, false)?;
    let layout = conform::pdftotext(pdf, true)?;
    let bbox = util::capture(
        Command::new("pdftotext")
            .args(["-bbox-layout", "-enc", "UTF-8"])
            .arg(pdf)
            .arg("-"),
    )
    .unwrap_or_default();
    let links = conform::links_of(pdf, dir);
    Ok(TextEx {
        raw,
        layout,
        bbox,
        links,
    })
}

/// The text of a two-column document in column order, from `pdftotext -bbox-layout`:
/// on every page the lines that cross the page's middle (titles, `figure*`), then the
/// left column, then the right one, each top to bottom. `None` when the document is
/// not two-column (fewer than a quarter of its lines start right of the middle).
/// pdftotext's own reading order often interleaves the columns, which makes the word
/// similarity of two-column documents meaningless.
fn column_text(bbox: &str) -> Option<String> {
    let attr = |tag: &str, name: &str| -> Option<f64> {
        let k = format!("{name}=\"");
        let s = tag.find(&k)? + k.len();
        let e = tag[s..].find('"')? + s;
        tag[s..e].parse().ok()
    };
    let (mut right_lines, mut all_lines) = (0usize, 0usize);
    let mut out = String::new();
    for page in bbox
        .split("<page")
        .skip(1)
        .filter(|p| p.starts_with([' ', '>', '\n']))
    {
        let (ptag, body) = page.split_once('>').unwrap_or((page, ""));
        let mid = attr(ptag, "width").unwrap_or(612.0) / 2.0;
        let slack = mid * 0.05;
        let mut lines: Vec<(u8, f64, f64, String)> = Vec::new();
        for line in body.split("<line ").skip(1) {
            let (tag, rest) = line.split_once('>').unwrap_or((line, ""));
            let words: Vec<&str> = rest
                .split("</line>")
                .next()
                .unwrap_or("")
                .split("<word ")
                .skip(1)
                .filter_map(|w| Some(w.split_once('>')?.1.split("</word>").next()?.trim()))
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                continue;
            }
            let (x0, x1) = (
                attr(tag, "xMin").unwrap_or(0.0),
                attr(tag, "xMax").unwrap_or(0.0),
            );
            let y = attr(tag, "yMin").unwrap_or(0.0);
            let col = if x0 < mid - slack && x1 > mid + slack {
                0
            } else if x0 >= mid - slack {
                right_lines += 1;
                2
            } else {
                1
            };
            all_lines += 1;
            lines.push((col, y, x0, words.join(" ")));
        }
        lines.sort_by(|a, b| {
            (a.0, a.1, a.2)
                .partial_cmp(&(b.0, b.1, b.2))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for l in lines {
            out.push_str(&l.3);
            out.push('\n');
        }
        out.push('\x0c');
    }
    (all_lines > 0 && right_lines * 4 >= all_lines).then_some(out)
}

/// Pages of a `pdftotext` text with no visible characters.
fn blank_pages(raw: &str) -> usize {
    let mut pages: Vec<&str> = raw.split('\x0c').collect();
    if pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    pages.iter().filter(|p| p.trim().is_empty()).count()
}

/// Render pages `a..=b` (1-based) of `pdf` into `dir/p%04d.ppm`; returns the files by page.
fn render(pdf: &Path, dir: &Path, a: usize, b: usize) -> Vec<(usize, PathBuf)> {
    let _ = std::fs::remove_dir_all(dir);
    if std::fs::create_dir_all(dir).is_err() {
        return Vec::new();
    }
    let _ = Command::new("mutool")
        .args([
            "draw",
            "-q",
            "-r",
            &vdiff::VDIFF_DPI.to_string(),
            "-c",
            "rgb",
            "-o",
        ])
        .arg(dir.join("p%04d.ppm"))
        .arg(pdf)
        .arg(format!("{a}-{b}"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    (a..=b)
        .map(|n| (n, dir.join(format!("p{n:04}.ppm"))))
        .filter(|(_, f)| f.is_file())
        .collect()
}

/// The visual flags of two PDFs, rendered [`VISUAL_CHUNK`] pages at a time; the
/// side-by-sides of the [`SBS_PER_DOC`] most-flagged pages go to `sbs_dir`.
fn visual_chunked(
    (rpdf, rex, rn): (&Path, &TextEx, usize),
    (cpdf, cex, cn): (&Path, &TextEx, usize),
    tmp: &Path,
    sbs_dir: &Path,
) -> vdiff::DocVisual {
    let (ol, cl) = (
        vdiff::parse_bbox_layout(&rex.bbox),
        vdiff::parse_bbox_layout(&cex.bbox),
    );
    let links_checked = rex.links.is_some() && cex.links.is_some();
    let (oli, cli) = (
        vdiff::page_links(rex.links.as_deref().unwrap_or(""), rn),
        vdiff::page_links(cex.links.as_deref().unwrap_or(""), cn),
    );
    let compared = rn.min(cn);
    let mut out = vdiff::DocVisual {
        ref_pages: rn,
        cand_pages: cn,
        compared,
        links_checked,
        pages: Vec::new(),
    };
    let load = |p: &Path| std::fs::read(p).ok().and_then(|d| vdiff::parse_ppm(&d));
    // (flag count, page, side-by-side PNG) of the worst pages so far
    let mut keep: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut a = 1;
    while a <= compared {
        let b = (a + VISUAL_CHUNK - 1).min(compared);
        let rr = render(rpdf, &tmp.join("r"), a, b);
        let cr = render(cpdf, &tmp.join("c"), a, b);
        for (n, rf) in &rr {
            let Some((_, cf)) = cr.iter().find(|x| x.0 == *n) else {
                continue;
            };
            let (Some(ia), Some(ib)) = (load(rf), load(cf)) else {
                continue;
            };
            let i = n - 1;
            let r = vdiff::Page {
                img: &ia,
                lines: ol.get(i).map_or(&[][..], Vec::as_slice),
                links: oli.get(i).map(Vec::as_slice).filter(|_| links_checked),
            };
            let c = vdiff::Page {
                img: &ib,
                lines: cl.get(i).map_or(&[][..], Vec::as_slice),
                links: cli.get(i).map(Vec::as_slice).filter(|_| links_checked),
            };
            let flags = vdiff::page_flags(&r, &c);
            if !flags.is_empty() {
                let nf = flags.len();
                if keep.len() < SBS_PER_DOC || keep.iter().any(|k| k.0 < nf) {
                    keep.push((nf, *n, vdiff::encode_png(&vdiff::side_by_side(&ia, &ib))));
                    keep.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
                    keep.truncate(SBS_PER_DOC);
                }
                out.pages.push((*n, flags));
            }
        }
        a = b + 1;
    }
    let _ = std::fs::remove_dir_all(tmp);
    let _ = std::fs::remove_dir_all(sbs_dir);
    if !keep.is_empty() && std::fs::create_dir_all(sbs_dir).is_ok() {
        for (_, n, png) in &keep {
            let _ = std::fs::write(sbs_dir.join(format!("p{n:04}.png")), png);
        }
    }
    out
}

/// The `.tex` sources under `dir` (name relative to `dir`, contents), for
/// [`diverge::locate_source`].
fn tex_sources(dir: &Path) -> Vec<(String, String)> {
    util::walk(dir, &|p| {
        p.extension()
            .is_some_and(|e| e == "tex" || e == "ltx" || e == "bbl")
            && std::fs::metadata(p).is_ok_and(|m| m.len() < 8 << 20)
    })
    .into_iter()
    .map(|f| {
        let name = f
            .strip_prefix(dir)
            .unwrap_or(&f)
            .to_string_lossy()
            .into_owned();
        (name, file_text(&f))
    })
    .collect()
}

/// The first divergence of folio's `-bbox-layout` text from the reference's, with the
/// source line of the reference line found in `src` (SPEC §9.2, `conform/diverge.rs`);
/// `{"kind": "none"}` when the pages agree.
pub fn divergence_json(rbbox: &str, cbbox: &str, src: Option<&Path>) -> Value {
    let (r, c) = (diverge::parse_pages(rbbox), diverge::parse_pages(cbbox));
    let Some(d) = diverge::first_divergence(&r, &c) else {
        return json!({"kind": "none", "version": diverge::VERSION,
                      "pattern": diverge::classify(&diverge::drift_series(&r, &c)).to_json()});
    };
    let mut v = d.to_json();
    v["version"] = json!(diverge::VERSION);
    if let (Some(line), Some(dir)) = (&d.ref_line, src) {
        if let Some(h) = diverge::locate_source(line, &tex_sources(dir)) {
            v["source"] = json!(format!("{}:{}", h.file, h.line));
            v["source_words"] = json!(h.words);
        }
    }
    v
}

/// The `-bbox-layout` text of a PDF (empty when pdftotext fails).
fn bbox_text(pdf: &Path) -> String {
    util::capture(
        Command::new("pdftotext")
            .args(["-bbox-layout", "-enc", "UTF-8"])
            .arg(pdf)
            .arg("-"),
    )
    .unwrap_or_default()
}

/// [`divergence_json`] of two PDFs.
pub fn divergence_of_pdfs(rpdf: &Path, cpdf: &Path, src: Option<&Path>) -> Value {
    divergence_json(&bbox_text(rpdf), &bbox_text(cpdf), src)
}

/// The paragraph line-break agreement (`conform/parbreak.rs`) as stored in a result.
pub fn parbreak_json(ref_bbox: &str, folio_bbox: &str) -> Value {
    let p = parbreak::agreement(ref_bbox, folio_bbox);
    json!({ "paragraphs": p.paragraphs, "matched": p.matched, "agree": p.agree })
}

/// [`parbreak_json`] of two PDFs.
pub fn parbreak_of_pdfs(rpdf: &Path, cpdf: &Path) -> Value {
    parbreak_json(&bbox_text(rpdf), &bbox_text(cpdf))
}

/// Lines for humans of a [`divergence_json`] value.
pub fn describe_divergence(v: &Value) -> Vec<String> {
    let q = |s: &Value| {
        s.as_str().map_or("-".into(), |t| {
            let t: String = t.chars().take(110).collect();
            format!("\"{t}\"")
        })
    };
    if v["kind"] == "none" {
        return vec!["first divergence: none (no page drift, no line more than a line off)".into()];
    }
    let mut out = vec![format!(
        "first divergence: ref p{} vs folio p{}: {}{}{}",
        v["ref_page"],
        v["folio_page"],
        v["kind"].as_str().unwrap_or("?"),
        v["dy"]
            .as_f64()
            .map_or(String::new(), |d| format!(" {d:+.1}pt")),
        v["drift_page"].as_u64().map_or(String::new(), |p| format!(
            " (page drift {:+} from ref p{p})",
            v["drift"].as_i64().unwrap_or(0)
        ))
    )];
    out.push(format!("  ref:    {}", q(&v["ref_line"])));
    out.push(format!("  folio:  {}", q(&v["folio_line"])));
    if let Some(s) = v["source"].as_str() {
        out.push(format!(
            "  source: {s} ({} words of the reference line)",
            v["source_words"]
        ));
    }
    out.push(format!(
        "  drift:  {}",
        v["pattern_text"].as_str().unwrap_or("-")
    ));
    out
}

/// `corpus compare REF CAND [--sbs DIR] [--json FILE]`: the metrics `run` records, for
/// two PDFs outside any set (the maintainer's private papers stay out of the cache and
/// the repo). Prints one summary line and the flagged pages.
fn compare(args: &[String]) -> Result<()> {
    let mut files = Vec::new();
    let (mut sbs, mut out, mut ref_log, mut src) = (None, None, None, None);
    let mut allow_errors = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--sbs" => sbs = Some(PathBuf::from(it.next().ok_or("--sbs needs a directory")?)),
            "--json" => out = Some(PathBuf::from(it.next().ok_or("--json needs a file")?)),
            "--ref-log" => {
                ref_log = Some(PathBuf::from(it.next().ok_or("--ref-log needs a file")?));
            }
            "--src" => src = Some(PathBuf::from(it.next().ok_or("--src needs a directory")?)),
            "--allow-ref-errors" => allow_errors = true,
            s if s.starts_with('-') => return Err(format!("compare: unknown option `{s}`")),
            s => files.push(PathBuf::from(s)),
        }
    }
    let [rpdf, cpdf] = files.as_slice() else {
        return Err(COMPARE_USAGE.into());
    };
    // A reference built with TeX errors shows TeX's error recovery (SPEC §9.2).
    let log = ref_log.unwrap_or_else(|| rpdf.with_extension("log"));
    let errs = if log.is_file() {
        let e = reflog::tex_errors(&file_text(&log));
        if !e.is_empty() {
            let first: Vec<String> = e.iter().take(3).map(reflog::TexError::display).collect();
            let msg = format!(
                "the reference has {} TeX error(s) in {}; its output shows TeX's error recovery, \
                 not the document:\n  {}",
                e.len(),
                log.display(),
                first.join("\n  ")
            );
            if !allow_errors {
                return Err(format!(
                    "{msg}\nfix the reference (or pass --allow-ref-errors to compare anyway)"
                ));
            }
            eprintln!("warning: {msg}");
        }
        Some(e.len())
    } else {
        eprintln!(
            "note: no reference log at {} (pass --ref-log FILE): its TeX errors are not checked",
            log.display()
        );
        None
    };
    let src = src.or_else(|| rpdf.parent().map(Path::to_path_buf));
    let mut j = compare_metrics(rpdf, cpdf, src.as_deref(), sbs.as_deref())?;
    let num = |v: &Value| v.as_u64().unwrap_or(0);
    println!(
        "pages {}/{}  words {}/{}  similarity {:.3}{}  blank {}/{}  flags {}",
        num(&j["pages"]["ref"]),
        num(&j["pages"]["folio"]),
        num(&j["words"]["ref"]),
        num(&j["words"]["folio"]),
        j["similarity"].as_f64().unwrap_or(0.0),
        j["similarity_cols"]
            .as_f64()
            .map_or(String::new(), |c| format!("  columns {c:.3}")),
        num(&j["blank_pages"]["ref"]),
        num(&j["blank_pages"]["folio"]),
        j["vdiff_cell"].as_str().unwrap_or("")
    );
    for page in j["vdiff"]["pages"].as_array().into_iter().flatten() {
        let f: Vec<String> = page["flags"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| {
                format!(
                    "{} {}",
                    f["kind"].as_str().unwrap_or(""),
                    f["detail"].as_str().unwrap_or("")
                )
            })
            .collect();
        println!("  p{}: {}", page["page"], f.join("; "));
    }
    let pb = &j["parbreak"];
    let (agree, matched) = (num(&pb["agree"]), num(&pb["matched"]));
    println!(
        "paragraph line breaks: {agree} of {matched} matched paragraphs agree ({:.1}%; {} paragraphs)",
        pb["percent"].as_f64().unwrap_or(0.0),
        num(&pb["paragraphs"])
    );
    for l in describe_divergence(&j["first_divergence"]) {
        println!("{l}");
    }
    if let Some(o) = out {
        j["ref_tex_errors"] = json!(errs);
        write_json(&o, &j)?;
    }
    Ok(())
}

/// The metrics of `corpus compare` for two PDFs, as JSON: the visual flags
/// ([`vdiff`]'s `to_json`, plus `vdiff_cell`), `pages`, `words`, `blank_pages`,
/// `similarity` (and `similarity_cols`), `parbreak` and `first_divergence` (source
/// lines under `src`). Side-by-sides of the worst pages go to `sbs` when given.
/// Shared by `corpus compare` and `cargo xtask goal` (the maintainer's papers).
pub fn compare_metrics(
    rpdf: &Path,
    cpdf: &Path,
    src: Option<&Path>,
    sbs: Option<&Path>,
) -> Result<Value> {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = std::env::temp_dir().join(format!(
        "folio-compare-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let rex = text_extract(rpdf, &tmp)?;
    let cex = text_extract(cpdf, &tmp)?;
    let (ow, cw) = (metrics::words(&rex.raw), metrics::words(&cex.raw));
    let total = (ow.len() + cw.len()).max(1) as f64;
    let floor = (1.0 - MAX_EDITS / total).max(0.30);
    let sim = metrics::text_ratio(&ow, &cw, floor).0;
    let cols = match (column_text(&rex.bbox), column_text(&cex.bbox)) {
        (Some(oc), Some(cc)) => {
            Some(metrics::text_ratio(&metrics::words(&oc), &metrics::words(&cc), floor).0)
        }
        _ => None,
    };
    let (rn, cn) = (pdf_pages(rpdf).unwrap_or(0), pdf_pages(cpdf).unwrap_or(0));
    let sbs_dir = sbs.map_or_else(|| tmp.join("sbs"), Path::to_path_buf);
    let v = visual_chunked(
        (rpdf, &rex, rn),
        (cpdf, &cex, cn),
        &tmp.join("render"),
        &sbs_dir,
    );
    let mut j = v.to_json();
    j["vdiff_cell"] = json!(v.cell());
    j["pages"] = json!({ "ref": rn, "folio": cn });
    j["words"] = json!({ "ref": ow.len(), "folio": cw.len() });
    j["blank_pages"] = json!({ "ref": blank_pages(&rex.raw), "folio": blank_pages(&cex.raw) });
    j["similarity"] = json!(sim);
    j["similarity_cols"] = json!(cols);
    let pb = parbreak::agreement(&rex.bbox, &cex.bbox);
    j["parbreak"] = json!({ "paragraphs": pb.paragraphs, "matched": pb.matched, "agree": pb.agree, "percent": pb.percent() });
    j["first_divergence"] = divergence_json(&rex.bbox, &cex.bbox, src);
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(j)
}

/// The number of TeX errors (`!` lines) in a pdflatex log (`reflog.rs`).
pub fn ref_log_errors(log: &str) -> usize {
    reflog::tex_errors(log).len()
}

/// Whether the reference of `set`/`key` was built with TeX errors (left out of every
/// metric): from the result's `ref_errors`, else from the reference's meta or log in
/// the set's cache (results written before `ref_errors` existed).
pub fn ref_invalid(set: &str, key: &str, r: &Value) -> bool {
    if r.get("ref_errors").is_some() {
        return reflog::of_result(r).is_some();
    }
    let rdir = cache_dir(set).join("ref").join(key);
    read_json(&rdir.join("meta.json"))
        .and_then(|m| reflog::ref_errors(&rdir, &m))
        .is_some_and(|(n, _)| n > 0)
}

/// One compile of corpus document `set`/`key` with `folio --fallback=auto` in a fresh
/// copy of its source under `wd` (SPEC §9.3: an unsupported document goes to
/// pdflatex). Used by `cargo xtask goal` (G4).
pub fn fallback_run(set: &str, key: &str, bin: &Path, wd: &Path) -> Result<FallbackRun> {
    let s = load_set(set, &[key.to_string()])?;
    let p = s
        .papers
        .iter()
        .find(|p| p.key() == key)
        .ok_or_else(|| format!("{set}/{key}: not in the manifest"))?;
    let refm = read_json(&s.cache.join("ref").join(key).join("meta.json"))
        .ok_or_else(|| format!("{set}/{key}: no reference build"))?;
    let main = refm["main"].as_str().ok_or("reference has no main")?;
    work_copy(&s.cache.join("src").join(key), wd)?;
    let main_path = wd.join(main);
    let main_dir = main_path.parent().unwrap_or(wd).to_path_buf();
    let main_file = main_path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pdf = main_dir.join(format!("{}.pdf", main_file.trim_end_matches(".tex")));
    let _ = std::fs::remove_file(&pdf);
    let mut cmd = Command::new(bin);
    cmd.args(["--color=never", "--fallback=auto"])
        .arg(&main_file);
    tex_env(&mut cmd, &main_dir, wd, p);
    cmd.env("FOLIO_PACKS", "never").env("FOLIO_OFFLINE", "1");
    let t = Instant::now();
    let log = wd.join("folio-fallback.out");
    let exit = util::run_with_timeout(&mut cmd, &log, REF_TIMEOUT);
    let secs = t.elapsed().as_secs_f64();
    Ok(FallbackRun {
        exit: exit.describe(),
        // the CLI's `note: compiling `x` with <engine> (SPEC §9.3) because ..`
        routed: file_text(&log)
            .lines()
            .any(|l| l.starts_with("note: compiling") && l.contains("SPEC §9.3")),
        pages: if pdf.is_file() { pdf_pages(&pdf) } else { None },
        ref_pages: refm["pages"].as_u64().and_then(|n| usize::try_from(n).ok()),
        secs,
    })
}

/// The outcome of [`fallback_run`].
pub struct FallbackRun {
    /// The exit status (`0`, `1`, `timeout`, ..).
    pub exit: String,
    /// folio said it handed the document to the fallback engine.
    pub routed: bool,
    pub pages: Option<usize>,
    pub ref_pages: Option<usize>,
    pub secs: f64,
}

fn run_one(p: &Paper, cache: &Path, o: &Opts, bin: &Path, meter: &perf::Meter) -> Result<Value> {
    let key = p.key();
    let rdir = cache.join("ref").join(&key);
    let dir = cache.join("run").join(&key);
    let res_path = dir.join("result.json");
    let refm = read_json(&rdir.join("meta.json")).ok_or_else(|| {
        format!(
            "no reference build (run `cargo xtask corpus {} build-ref`)",
            p.set
        )
    })?;
    if refm["status"] == "skipped" {
        let r = json!({ "id": key, "status": "skipped", "reason": refm["reason"] });
        write_json(&res_path, &r)?;
        return Ok(r);
    }
    if !o.force {
        if let Some(r) = read_json(&res_path) {
            if r["bin_mtime"] == json!(mtime(bin)) {
                return Ok(r);
            }
        }
    }
    let info = source::Info::from_json(&refm["info"]);
    let main = refm["main"]
        .as_str()
        .ok_or("reference has no main")?
        .to_string();
    let wd = dir.join("work");
    work_copy(&cache.join("src").join(&key), &wd)?;
    let main_path = wd.join(&main);
    let main_dir = main_path.parent().unwrap_or(&wd).to_path_buf();
    let main_file = main_path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = main_file.trim_end_matches(".tex").to_string();
    let folio_timeout = o.timeout.unwrap_or(if p.set == "arxiv" {
        FOLIO_TIMEOUT_ARXIV
    } else {
        FOLIO_TIMEOUT_OTHER
    });

    // folio (a PDF shipped with the source must not count as output)
    let _ = std::fs::remove_file(main_dir.join(format!("{stem}.pdf")));
    let mut cmd = Command::new(bin);
    cmd.args(["--color=never", "--fallback=never"])
        .arg(&main_file);
    tex_env(&mut cmd, &main_dir, &wd, p);
    // Hermetic measurement (AGENTS.md, ADR-0013): no data-pack downloads during a
    // timed compile.
    cmd.env("FOLIO_PACKS", "never").env("FOLIO_OFFLINE", "1");
    let log_path = dir.join("folio.out");
    let (exit, secs, rss) = timed_min(o.timing_runs, || {
        meter.run(&mut cmd, &log_path, folio_timeout)
    });
    let log = file_text(&log_path);
    let diags = diagnostics(&log);
    let panicked = diags.iter().any(|d| d.0 == "PANIC");
    let signal = matches!(&exit, Exit::Status(s) if s.code().is_none());
    let pdf = main_dir.join(format!("{stem}.pdf"));
    let has_pdf = pdf.is_file() && pdf_pages(&pdf).is_some_and(|n| n > 0);
    let status = if panicked || signal || exit.code() == Some(101) {
        "crash"
    } else if matches!(exit, Exit::Timeout) {
        "timeout"
    } else if !pdf.is_file() {
        "nopdf"
    } else if !has_pdf {
        // a PDF with no pages (pdfinfo rejects it): folio gave up on the document
        "emptypdf"
    } else {
        match exit.code() {
            Some(0) => "ok",
            Some(1) => "errors",
            _ => "fatal",
        }
    };

    // pdflatex, one steady-state run in the finished reference dir
    let ref_ok = refm["status"] == "ok";
    let previous = o
        .reuse_pdflatex
        .then(|| read_json(&res_path))
        .flatten()
        .and_then(|r| {
            let t = r["pdflatex"]["run_secs"].as_f64()?;
            Some((Some(t), r["pdflatex"]["run_rss_kb"].as_u64()))
        });
    let (ref_secs, ref_rss) = if let Some(prev) = previous.filter(|_| ref_ok) {
        prev
    } else if ref_ok {
        let rwd = rdir.join("work");
        let rmain = rwd.join(&main);
        let rmain_dir = rmain.parent().unwrap_or(&rwd).to_path_buf();
        let mut cmd = pdflatex_cmd(&rmain_dir, &rwd, &main_file, p);
        let (e, s, r) = timed_min(o.timing_runs, || {
            meter.run(
                &mut cmd,
                &dir.join("pdflatex-run.out"),
                o.timeout.unwrap_or(REF_TIMEOUT),
            )
        });
        if matches!(e, Exit::Timeout) {
            (None, None)
        } else {
            (Some(s), r)
        }
    } else {
        (None, None)
    };

    let ref_errors = reflog::ref_errors(&rdir, &refm);
    let fpages = if has_pdf { pdf_pages(&pdf) } else { None };
    let mut r = json!({
        "id": key,
        "set": p.set,
        "status": status,
        "exit": exit.describe(),
        "bin_mtime": mtime(bin),
        "folio": { "secs": secs, "rss_kb": rss },
        "pdflatex": { "run_secs": ref_secs, "run_rss_kb": ref_rss,
                      "build_secs": refm["build_secs"], "build_rss_kb": refm["build_rss_kb"],
                      "runs": refm["runs"], "tools": refm["tools"] },
        "ref_status": refm["status"],
        "class": info.class, "columns": info.columns, "packages": info.packages, "bib": info.bib,
        "diagnostics": diags.iter().map(|(c, m)| json!([c, m])).collect::<Vec<_>>(),
        "pages": { "ref": refm["pages"], "folio": fpages },
        "ref_errors": reflog::result_value(ref_errors.as_ref()),
    });
    if panicked {
        r["panic"] = json!(diags.iter().find(|d| d.0 == "PANIC").map(|d| d.1.clone()));
    }
    if has_pdf {
        let ex_dir = dir.join("ex");
        let _ = std::fs::remove_dir_all(&ex_dir);
        std::fs::create_dir_all(&ex_dir).map_err(|e| e.to_string())?;
        let cpdf = ex_dir.join("folio.pdf");
        std::fs::copy(&pdf, &cpdf).map_err(|e| e.to_string())?;
        let cex = text_extract(&cpdf, &ex_dir)?;
        r["blank_pages"]["folio"] = json!(blank_pages(&cex.raw));
        if ref_ok {
            let rex_dir = rdir.join("ex");
            // renders of the pre-corpus extraction (whole-document rasters)
            for d in ["rgb", "pages"] {
                let _ = std::fs::remove_dir_all(rex_dir.join(d));
            }
            let rpdf = rex_dir.join("ref.pdf");
            let rex = text_extract(&rpdf, &rex_dir)?;
            r["blank_pages"]["ref"] = json!(blank_pages(&rex.raw));
            let (ow, cw) = (metrics::words(&rex.raw), metrics::words(&cex.raw));
            let total = (ow.len() + cw.len()).max(1) as f64;
            let floor = (1.0 - MAX_EDITS / total).max(0.30);
            // |n - m| edits are unavoidable: skip the O(d²) search when they exceed the budget.
            let max_d = ((1.0 - floor) * total).ceil();
            let (ratio, exact) = if ow.len().abs_diff(cw.len()) as f64 > max_d {
                // 2·min(n, m)/(n + m) bounds the ratio from above
                let bound = 2.0 * ow.len().min(cw.len()) as f64 / total;
                (bound.min(floor), false)
            } else {
                metrics::text_ratio(&ow, &cw, floor)
            };
            r["similarity"] = json!(ratio);
            r["similarity_exact"] = json!(exact);
            // two-column documents: the same ratio on the text in column order
            if let (Some(oc), Some(cc)) = (column_text(&rex.bbox), column_text(&cex.bbox)) {
                let (ow, cw) = (metrics::words(&oc), metrics::words(&cc));
                if ow.len().abs_diff(cw.len()) as f64 <= max_d {
                    r["similarity_cols"] = json!(metrics::text_ratio(&ow, &cw, floor).0);
                }
            }
            r["words"] = json!({ "ref": ow.len(), "folio": cw.len() });
            let ol = metrics::page_line_counts(&rex.layout);
            let cl = metrics::page_line_counts(&cex.layout);
            r["layout_ok"] = json!(metrics::layout_check(&ol, &cl, 1).is_ok());
            let rn = pdf_pages(&rpdf).unwrap_or(0);
            let cn = fpages.unwrap_or(0);
            let v = visual_chunked(
                (&rpdf, &rex, rn),
                (&cpdf, &cex, cn),
                &dir.join("render"),
                &dir.join("sbs"),
            );
            r["vdiff"] = v.to_json();
            r["vdiff_cell"] = json!(v.cell());
            r["first_divergence"] =
                divergence_json(&rex.bbox, &cex.bbox, Some(&cache.join("src").join(&key)));
            r["parbreak"] = parbreak_json(&rex.bbox, &cex.bbox);
        }
    }
    // The build copy is large for books and no longer needed (the PDF is in ex/).
    let _ = std::fs::remove_dir_all(&wd);
    write_json(&res_path, &r)?;
    Ok(r)
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_parse_codes_and_panics() {
        let log = "warning[W0003]: unknown package `fooxyz`\n --> a.tex:2:12\n\
                   error[E0301]: image not found: `x.png`\n\
                   thread 'main' panicked at crates/x.rs:1:2:\nfatal: boom\n";
        let d = diagnostics(log);
        assert_eq!(d[0], ("W0003".into(), "unknown package `fooxyz`".into()));
        assert_eq!(d[1].0, "E0301");
        assert_eq!(d[2].0, "PANIC");
        assert_eq!(d[3], ("FATAL".into(), "boom".into()));
    }

    #[test]
    fn blank_pages_counts_empty_form_feed_pages() {
        assert_eq!(blank_pages("a\x0c\x0c  \n\x0cb\x0c"), 2);
        assert_eq!(blank_pages(""), 0);
    }

    #[test]
    fn every_set_manifest_parses() {
        for s in SETS {
            let path = manifest_path(s);
            let text = std::fs::read_to_string(&path).expect("manifest");
            let docs = manifest::parse(s, &text).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert!(!docs.is_empty(), "{s}");
            for d in &docs {
                assert!(!d.licence.is_empty(), "{s}/{}: no licence", d.id);
            }
        }
    }

    #[test]
    fn column_text_orders_spanning_left_right() {
        let line = |x0: f64, x1: f64, y: f64, w: &str| {
            format!(
                "<line xMin=\"{x0}\" yMin=\"{y}\" xMax=\"{x1}\" yMax=\"{}\"><word xMin=\"{x0}\">{w}</word></line>",
                y + 10.0
            )
        };
        let page = format!(
            "<page width=\"600\" height=\"800\">{}{}{}{}</page>",
            line(320.0, 560.0, 100.0, "right1"),
            line(40.0, 280.0, 100.0, "left1"),
            line(40.0, 560.0, 50.0, "title"),
            line(40.0, 280.0, 120.0, "left2"),
        );
        assert_eq!(
            super::column_text(&page).as_deref(),
            Some("title\nleft1\nleft2\nright1\n\x0c")
        );
        // one column: no reordering
        let one = format!(
            "<page width=\"600\" height=\"800\">{}</page>",
            line(40.0, 560.0, 50.0, "a")
        );
        assert_eq!(super::column_text(&one), None);
    }
}
