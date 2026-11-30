//! `cargo xtask goal [--refresh] [--corpus] [--json]`: the project goal as gates G1–G6
//! (`docs/GOAL.md`, the definition of done), each computed from the existing tools and
//! printed as PASS / FAIL / BLOCKED / not measured with the distance to passing.
//!
//! * G1 the maintainer's papers (private: a per-machine config outside the repo,
//!   [`papers_config`]): folio vs the pdflatex reference with [`corpus::compare_metrics`].
//! * G2 `difftest` per area at fixed seeds ([`difftest::area_summary`]).
//! * G3 the supported corpus (`target/corpus/results.json`): pages within ±1, visual
//!   outlier pages ([`outliers`]).
//! * G4 unsupported documents (W0114) under `--fallback=auto` ([`corpus::fallback_run`]).
//! * G5 package management: registry tests, the `new-package` scaffold in a scratch
//!   copy, `ci-deps`, the data-pack tests; HUMAN.md publishing items are *blocked*.
//! * G6 engineering: the latest GitHub Actions run on main, speed and peak RSS.
//!
//! The thresholds are the table in `docs/GOAL.md` (between `<!-- goal:thresholds -->`
//! markers), so the maintainer changes them there. Measurements that cost minutes are
//! cached in `$CARGO_TARGET_DIR/goal/cache.json`, keyed by the folio binary and
//! [`MEASURE_VERSION`] (G5: the source tree); `--refresh` recomputes them, `--corpus` also reruns the corpus
//! (`corpus all run` + `report`, about an hour). Paper names appear only in the output
//! and the cache, never paper text.
//!
//! Does not own: the measurements themselves (`corpus/`, `conform/`, `difftest/`,
//! `cideps.rs`, `package.rs`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::conform::perf;
use crate::corpus;
use crate::difftest;
use crate::util::{self, Result};

const USAGE: &str = "\
cargo xtask goal [--refresh] [--corpus] [--json] [--only G1,G3..] [--results FILE]
                 [--bin FOLIO | --no-build] [-j N]
  the project goal (docs/GOAL.md): gates G1-G6, each PASS/FAIL/BLOCKED/not measured with
  what is failing. --refresh recomputes the cached measurements (difftest, papers,
  fallback, package checks); --corpus also reruns the corpus (slow); --results reads
  another corpus results.json; papers config: $FOLIO_PAPERS or ~/.config/folio/papers.toml";

/// Part of every cache key: bump it when a measurement here (or in the tools it
/// calls: `compare_metrics`, `area_summary`, `fallback_run`, the difftest generators)
/// changes, so cached results are recomputed.
const MEASURE_VERSION: u32 = 3;

/// Where the thresholds table starts and ends in docs/GOAL.md.
const T_BEGIN: &str = "<!-- goal:thresholds -->";
const T_END: &str = "<!-- /goal:thresholds -->";
const B_BEGIN: &str = "<!-- goal:g3-blocked -->";
const B_END: &str = "<!-- /goal:g3-blocked -->";

/// docs/GOAL.md's G3 blocked list: `| set/id | what blocks it |` rows between
/// `<!-- goal:g3-blocked -->` and `<!-- /goal:g3-blocked -->` (documents whose
/// offence waits on a maintainer decision in HUMAN.md or is an explicit deviation).
pub fn g3_blocked(md: &str) -> BTreeMap<String, String> {
    let body = md
        .split_once(B_BEGIN)
        .and_then(|(_, r)| r.split_once(B_END))
        .map_or("", |(b, _)| b);
    body.lines()
        .filter_map(|l| {
            let cells: Vec<&str> = l
                .trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().trim_matches('`'))
                .collect();
            let (doc, why) = (cells.first()?, cells.get(1)?);
            (doc.contains('/') && !doc.starts_with('-'))
                .then(|| ((*doc).to_string(), (*why).to_string()))
        })
        .collect()
}

struct Opts {
    refresh: bool,
    corpus: bool,
    json: bool,
    only: Vec<String>,
    results: Option<PathBuf>,
    bin: Option<PathBuf>,
    build: bool,
    jobs: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Pass,
    Fail,
    Blocked,
    NotMeasured,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Blocked => "BLOCKED",
            Status::NotMeasured => "not measured",
        }
    }
}

struct Gate {
    id: &'static str,
    name: &'static str,
    criterion: String,
    value: String,
    status: Status,
    /// What keeps it from passing, worst first (or what it is blocked on).
    failing: Vec<String>,
    details: Value,
}

// ------------------------------------------------------------------ thresholds

/// The thresholds table of docs/GOAL.md: `| key | value | meaning |` rows.
pub struct Thresholds(BTreeMap<String, String>);

impl Thresholds {
    pub fn parse(md: &str) -> Thresholds {
        let mut m = BTreeMap::new();
        let body = md
            .split_once(T_BEGIN)
            .and_then(|(_, r)| r.split_once(T_END))
            .map_or("", |(b, _)| b);
        for l in body.lines() {
            let cells: Vec<&str> = l
                .trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().trim_matches('`'))
                .collect();
            if cells.len() < 2 || cells[0].is_empty() || cells[0] == "key" {
                continue;
            }
            if cells[0].starts_with('-') {
                continue;
            }
            m.insert(cells[0].to_string(), cells[1].to_string());
        }
        Thresholds(m)
    }

    fn f(&self, k: &str, default: f64) -> f64 {
        self.0
            .get(k)
            .and_then(|v| v.trim_end_matches('%').parse().ok())
            .unwrap_or(default)
    }

    fn s(&self, k: &str, default: &str) -> String {
        self.0.get(k).cloned().unwrap_or_else(|| default.into())
    }
}

// ------------------------------------------------------------------ cache

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| util::root().join("target"), PathBuf::from)
}

fn goal_dir() -> PathBuf {
    target_dir().join("goal")
}

struct Cache {
    path: PathBuf,
    map: serde_json::Map<String, Value>,
    refresh: bool,
}

impl Cache {
    fn load(refresh: bool) -> Cache {
        let path = goal_dir().join("cache.json");
        Cache {
            map: Cache::read(&path),
            path,
            refresh,
        }
    }

    fn read(path: &Path) -> serde_json::Map<String, Value> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    /// The cached value of `name` when its key is `key` (and not `--refresh`), else
    /// `f()`, stored. Errors are not cached.
    fn get(&mut self, name: &str, key: &str, f: impl FnOnce() -> Result<Value>) -> Result<Value> {
        if !self.refresh {
            if let Some(e) = self.map.get(name) {
                if e["key"] == key {
                    return Ok(e["value"].clone());
                }
            }
        }
        let v = f()?;
        let entry = json!({ "key": key, "value": v.clone() });
        self.map.insert(name.into(), entry.clone());
        // merge into what is on disk now: another `goal` (e.g. `--only G2`) may have
        // written since this one started
        let mut disk = Cache::read(&self.path);
        disk.insert(name.into(), entry);
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&Value::Object(disk)).unwrap_or_default(),
        );
        Ok(v)
    }
}

/// `path:size:mtime` of a file: changes when it is rebuilt.
fn file_key(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let mt = m
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}:{}:{mt}", p.display(), m.map_or(0, |m| m.len()))
}

/// The source tree's state: HEAD plus a hash of the uncommitted changes.
fn tree_key() -> String {
    let git = |args: &[&str]| {
        util::capture(Command::new("git").current_dir(util::root()).args(args)).unwrap_or_default()
    };
    let head = git(&["rev-parse", "HEAD"]);
    let mut h = util::Fnv::default();
    h.update(git(&["diff", "HEAD"]).as_bytes());
    h.update(git(&["status", "--porcelain"]).as_bytes());
    format!("{}+{}", head.trim(), h.hex())
}

// ------------------------------------------------------------------ main

pub fn main(args: &[String]) -> Result<()> {
    let mut o = Opts {
        refresh: false,
        corpus: false,
        json: false,
        only: Vec::new(),
        results: None,
        bin: None,
        build: true,
        jobs: std::thread::available_parallelism().map_or(4, std::num::NonZero::get),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--refresh" => o.refresh = true,
            "--corpus" => o.corpus = true,
            "--json" => o.json = true,
            "--only" => {
                o.only = it
                    .next()
                    .ok_or(USAGE)?
                    .split(',')
                    .map(|s| s.trim().to_ascii_uppercase())
                    .collect();
            }
            "--results" => o.results = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--bin" => {
                o.bin = Some(PathBuf::from(it.next().ok_or(USAGE)?));
                o.build = false;
            }
            "--no-build" => o.build = false,
            "-j" => {
                o.jobs = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("-j needs a number")?;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s => return Err(format!("goal: unknown argument `{s}`\n{USAGE}")),
        }
    }
    let t0 = Instant::now();
    let goal_md = util::root().join("docs/GOAL.md");
    let goal_text = std::fs::read_to_string(&goal_md).unwrap_or_default();
    let th = Thresholds::parse(&goal_text);
    let blocked3 = g3_blocked(&goal_text);
    if th.0.is_empty() {
        eprintln!(
            "goal: warning: no thresholds table in {} (defaults used)",
            goal_md.display()
        );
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
    let folio = std::fs::canonicalize(&folio).unwrap_or(folio);
    let bin_key = format!("{} v{MEASURE_VERSION}", file_key(&folio));
    let mut cache = Cache::load(o.refresh);
    let results_path = o
        .results
        .clone()
        .unwrap_or_else(|| util::root().join("target/corpus/results.json"));
    if o.corpus {
        eprintln!("goal: rerunning the corpus (corpus all run + report)..");
        let fb = folio.to_string_lossy().into_owned();
        run_self(&["corpus", "all", "run", "--bin", &fb])?;
        run_self(&["corpus", "all", "report"])?;
    }
    let results: Option<Value> = std::fs::read_to_string(&results_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let want = |id: &str| o.only.is_empty() || o.only.iter().any(|g| g == id);

    let mut gates = Vec::new();
    let mut papers: Vec<Value> = Vec::new();
    if want("G1") || want("G6") {
        let (g, p) = g1_papers(&th, &folio, &bin_key, &mut cache);
        papers = p;
        if want("G1") {
            gates.push(g);
        }
    }
    if want("G2") {
        gates.push(g2_difftest(&th, &folio, &bin_key, o.jobs, &mut cache));
    }
    if want("G3") {
        gates.push(g3_corpus(&th, &blocked3, results.as_ref(), &results_path));
    }
    if want("G4") {
        gates.push(g4_fallback(
            results.as_ref(),
            &folio,
            &bin_key,
            o.jobs,
            &mut cache,
        ));
    }
    if want("G5") {
        let key = format!("{} v{MEASURE_VERSION}", tree_key());
        gates.push(g5_packages(&key, &mut cache));
    }
    if want("G6") {
        gates.push(g6_engineering(&th, results.as_ref(), &papers));
    }
    let secs = t0.elapsed().as_secs_f64();
    let (overall, line) = overall(&gates);
    if o.json {
        let j = json!({
            "ts": util::iso8601(util::unix_now()),
            "rev": util::git_rev(),
            "folio": folio,
            "overall": overall,
            "summary": line,
            "secs": secs,
            "gates": gates.iter().map(|g| json!({
                "id": g.id, "name": g.name, "criterion": g.criterion, "value": g.value,
                "status": g.status.name(), "failing": g.failing, "details": g.details,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&j).map_err(|e| e.to_string())?
        );
    } else {
        print!("{}", render(&gates));
        println!("\n{line}  ({secs:.0}s)");
    }
    Ok(())
}

/// This xtask binary, or `cargo run -p xtask --` when it was rebuilt (replaced on disk)
/// since it started.
fn xtask_cmd() -> Command {
    match std::env::current_exe() {
        Ok(e) if e.is_file() => Command::new(e),
        _ => {
            let mut c = util::cargo();
            c.args(["run", "-q", "-p", "xtask", "--"]);
            c
        }
    }
}

/// Run this xtask binary with `args` (its output goes to stderr, keeping stdout for
/// the table or the JSON).
fn run_self(args: &[&str]) -> Result<()> {
    let st = xtask_cmd()
        .args(args)
        .stdout(std::process::Stdio::from(
            std::io::stderr()
                .as_fd()
                .try_clone_to_owned()
                .map_err(|e| e.to_string())?,
        ))
        .status()
        .map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("xtask {}: {st}", args.join(" ")))
    }
}

use std::os::fd::AsFd as _;

fn overall(gates: &[Gate]) -> (&'static str, String) {
    let count = |s: Status| gates.iter().filter(|g| g.status == s).count();
    let ids = |s: Status| {
        gates
            .iter()
            .filter(|g| g.status == s)
            .map(|g| g.id)
            .collect::<Vec<_>>()
            .join(",")
    };
    let fail = count(Status::Fail);
    let verdict = if fail > 0 {
        "FAIL"
    } else if count(Status::Blocked) > 0 || count(Status::NotMeasured) > 0 {
        "PASS (incomplete)"
    } else {
        "PASS"
    };
    let mut line = format!(
        "overall: {verdict}: {} of {} gates pass",
        count(Status::Pass),
        gates.len()
    );
    for (s, what) in [
        (Status::Fail, "failing"),
        (Status::Blocked, "blocked on the maintainer"),
        (Status::NotMeasured, "not measured"),
    ] {
        if count(s) > 0 {
            let _ = write!(line, "; {what}: {}", ids(s));
        }
    }
    (verdict, line)
}

fn render(gates: &[Gate]) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "| gate | criterion | value | status | what's failing (top) |\n|---|---|---|---|---|"
    );
    for g in gates {
        let top: Vec<&str> = g.failing.iter().take(3).map(String::as_str).collect();
        let more = g.failing.len().saturating_sub(3);
        let _ = writeln!(
            s,
            "| {} {} | {} | {} | {} | {}{} |",
            g.id,
            g.name,
            g.criterion.replace('|', "\\|"),
            g.value.replace('|', "\\|"),
            g.status.name(),
            top.join("; ").replace('|', "\\|"),
            if more > 0 {
                format!("; +{more} more")
            } else {
                String::new()
            }
        );
    }
    for g in gates.iter().filter(|g| g.failing.len() > 3) {
        let _ = writeln!(s, "\n{} {}: all {}", g.id, g.name, g.failing.len());
        for f in &g.failing {
            let _ = writeln!(s, "  {f}");
        }
    }
    s
}

fn pct(a: usize, b: usize) -> f64 {
    if b == 0 {
        0.0
    } else {
        100.0 * a as f64 / b as f64
    }
}

// ------------------------------------------------------------------ G1 papers

/// One private paper of the per-machine config.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperCfg {
    pub name: String,
    /// The directory folio and pdflatex run from (the project root).
    pub root: PathBuf,
    /// The document's directory relative to `root` (on TEXINPUTS/BIBINPUTS/BSTINPUTS).
    pub dir: String,
    /// The main file, relative to `dir`.
    pub main: String,
    /// The reference PDF (its `.log` next to it is checked for TeX errors).
    pub reference: PathBuf,
    /// One pdflatex run in seconds, if known (else measured once and cached).
    pub pdflatex_secs: Option<f64>,
}

/// `$FOLIO_PAPERS`, else `$XDG_CONFIG_HOME/folio/papers.toml` or
/// `~/.config/folio/papers.toml`.
pub fn papers_config() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FOLIO_PAPERS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("folio/papers.toml"))
}

/// The config: top-level `root = ".."`, then `[[paper]]` tables with `name`, `dir`,
/// `main`, `ref` (absolute, or relative to `root`), optional `root` and
/// `pdflatex_secs`. Only `key = "string"` / `key = number` lines and `#` comments.
pub fn parse_papers(text: &str) -> Result<Vec<PaperCfg>> {
    let mut top: BTreeMap<String, String> = BTreeMap::new();
    let mut tables: Vec<BTreeMap<String, String>> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l.starts_with("[[") {
            if l != "[[paper]]" {
                return Err(format!("papers config:{}: unknown table `{l}`", n + 1));
            }
            tables.push(BTreeMap::new());
            continue;
        }
        let (k, v) = l
            .split_once('=')
            .ok_or_else(|| format!("papers config:{}: expected `key = value`", n + 1))?;
        let v = v.trim();
        let v = if let Some(r) = v.strip_prefix('"') {
            r.split_once('"').map_or(r, |(s, _)| s).to_string()
        } else {
            v.split('#').next().unwrap_or("").trim().to_string()
        };
        tables
            .last_mut()
            .unwrap_or(&mut top)
            .insert(k.trim().into(), v);
    }
    let mut out = Vec::new();
    for t in tables {
        let get = |k: &str| t.get(k).or_else(|| top.get(k)).cloned();
        let name = get("name").ok_or("papers config: a [[paper]] without `name`")?;
        let need = |k: &str| get(k).ok_or_else(|| format!("paper `{name}`: missing `{k}`"));
        let root = PathBuf::from(need("root")?);
        let r = PathBuf::from(need("ref")?);
        out.push(PaperCfg {
            reference: if r.is_absolute() { r } else { root.join(r) },
            dir: get("dir").unwrap_or_else(|| ".".into()),
            main: need("main")?,
            pdflatex_secs: get("pdflatex_secs").and_then(|s| s.parse().ok()),
            root,
            name,
        });
    }
    Ok(out)
}

fn tex_path(p: &PaperCfg) -> String {
    format!(".:{}:", p.dir)
}

/// folio on one paper and the comparison with its reference (numbers only).
fn measure_paper(p: &PaperCfg, folio: &Path, meter: &perf::Meter) -> Result<Value> {
    let out = goal_dir().join("papers").join(&p.name);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let log = p.reference.with_extension("log");
    let ref_errors = std::fs::read_to_string(&log)
        .ok()
        .map(|t| corpus::ref_log_errors(&t));
    let pdf = out.join("folio.pdf");
    let mut cmd = Command::new(folio);
    cmd.current_dir(&p.root)
        .args(["--fallback=never", "--color=never"])
        .arg(Path::new(&p.dir).join(&p.main))
        .arg("-o")
        .arg(&pdf)
        .env("FOLIO_PACKS", "never");
    for k in ["TEXINPUTS", "BIBINPUTS", "BSTINPUTS"] {
        cmd.env(k, tex_path(p));
    }
    // the minimum of `corpus::TIMING_RUNS` runs, as the corpus times (docs/GOAL.md G6)
    let (exit, secs, rss) = corpus::timed_min(corpus::TIMING_RUNS, || {
        meter.run(&mut cmd, &out.join("folio.out"), Duration::from_secs(300))
    });
    if !pdf.is_file() {
        return Ok(
            json!({ "name": p.name, "error": format!("folio wrote no PDF (exit {})", exit.describe()) }),
        );
    }
    let m = corpus::compare_metrics(&p.reference, &pdf, Some(&p.root), None)?;
    let pb = &m["parbreak"];
    Ok(json!({
        "name": p.name,
        "exit": exit.describe(),
        "pages": m["pages"],
        "similarity": m["similarity"],
        "parbreak_pct": pb["percent"],
        "parbreak": pb,
        "flags": m["vdiff_cell"],
        // the pattern only: the divergence's line texts are the paper's text
        "divergence": { "kind": m["first_divergence"]["kind"], "ref_page": m["first_divergence"]["ref_page"], "pattern": m["first_divergence"]["pattern"] },
        "ref_errors": ref_errors,
        "folio_secs": secs,
        "folio_rss_kb": rss,
    }))
}

/// pdflatex on a paper (the fastest of `corpus::TIMING_RUNS` runs), in a scratch copy of its reference directory (so the
/// `.aux`/`.bbl` are the finished ones).
fn pdflatex_once(p: &PaperCfg, meter: &perf::Meter) -> Result<Value> {
    let refdir = p.reference.parent().ok_or("reference has no directory")?;
    let work = goal_dir()
        .join("papers")
        .join(format!("{}-pdflatex", p.name));
    let _ = std::fs::remove_dir_all(&work);
    crate::conform::copy_dir(refdir, &work).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("pdflatex");
    cmd.current_dir(&p.root)
        .arg("-interaction=nonstopmode")
        .arg(format!("-output-directory={}", work.display()))
        .arg(Path::new(&p.dir).join(&p.main))
        .stdin(std::process::Stdio::null());
    for k in ["TEXINPUTS", "BIBINPUTS", "BSTINPUTS"] {
        cmd.env(k, tex_path(p));
    }
    let (_, secs, rss) = corpus::timed_min(corpus::TIMING_RUNS, || {
        meter.run(&mut cmd, &work.join("run.out"), Duration::from_secs(600))
    });
    let _ = std::fs::remove_dir_all(&work);
    Ok(json!({ "secs": secs, "rss_kb": rss }))
}

fn g1_papers(
    th: &Thresholds,
    folio: &Path,
    bin_key: &str,
    cache: &mut Cache,
) -> (Gate, Vec<Value>) {
    let min_pb = th.f("g1_parbreak_min", 97.0);
    let mut g = Gate {
        id: "G1",
        name: "maintainer papers",
        criterion: format!("each paper: pages = pdflatex, paragraph-break agreement ≥ {min_pb}%"),
        value: String::new(),
        status: Status::NotMeasured,
        failing: Vec::new(),
        details: Value::Null,
    };
    let Some(cfg) = papers_config() else {
        g.value = "no config location ($HOME unset)".into();
        return (g, Vec::new());
    };
    let papers = match std::fs::read_to_string(&cfg) {
        Err(_) => {
            g.value = format!("no papers config ({})", cfg.display());
            return (g, Vec::new());
        }
        Ok(t) => match parse_papers(&t) {
            Ok(p) if !p.is_empty() => p,
            Ok(_) => {
                g.value = format!("no [[paper]] in {}", cfg.display());
                return (g, Vec::new());
            }
            Err(e) => {
                g.status = Status::Fail;
                g.value = e;
                return (g, Vec::new());
            }
        },
    };
    let meter = perf::Meter::probe(&goal_dir()).pinned();
    let mut rows = Vec::new();
    let mut pass = 0;
    for p in &papers {
        if !p.reference.is_file() {
            g.failing.push(format!(
                "{}: no reference PDF ({})",
                p.name,
                p.reference.display()
            ));
            continue;
        }
        let rkey = file_key(&p.reference);
        let r = cache.get(
            &format!("g1/{}", p.name),
            &format!("{bin_key} {rkey} {}/{}", p.dir, p.main),
            || {
                eprintln!("goal: G1 {}..", p.name);
                measure_paper(p, folio, &meter)
            },
        );
        let mut r = match r {
            Ok(r) => r,
            Err(e) => {
                g.failing.push(format!("{}: {e}", p.name));
                continue;
            }
        };
        let pdl = match p.pdflatex_secs {
            Some(s) => Ok(json!({ "secs": s })),
            None => cache.get(
                &format!("g1/{}/pdflatex", p.name),
                &format!("{rkey} v{MEASURE_VERSION}"),
                || {
                    eprintln!("goal: G1 {} (one pdflatex run)..", p.name);
                    pdflatex_once(p, &meter)
                },
            ),
        };
        if let Ok(v) = pdl {
            r["pdflatex_secs"] = v["secs"].clone();
            r["pdflatex_rss_kb"] = v["rss_kb"].clone();
        }
        if let Some(e) = r["error"].as_str() {
            g.failing.push(format!("{}: {e}", p.name));
        } else if r["ref_errors"].as_u64().unwrap_or(0) > 0 {
            g.failing.push(format!(
                "{}: the reference log has {} TeX error(s) (fix the reference)",
                p.name, r["ref_errors"]
            ));
        } else {
            let (rp, fp) = (&r["pages"]["ref"], &r["pages"]["folio"]);
            let pb = r["parbreak_pct"].as_f64().unwrap_or(0.0);
            let mut why = Vec::new();
            if rp != fp {
                why.push(format!("pages {fp} vs {rp}"));
            }
            if pb < min_pb {
                why.push(format!("par. breaks {pb:.1}%"));
            }
            if why.is_empty() {
                pass += 1;
            } else {
                let mut s = format!("{}: {}", p.name, why.join(", "));
                if let Some(k) = r["divergence"]["pattern"]["kind"].as_str() {
                    let _ = write!(
                        s,
                        " (first divergence ref p{}, {k})",
                        r["divergence"]["ref_page"]
                    );
                }
                g.failing.push(s);
            }
        }
        rows.push(r);
    }
    let n = papers.len();
    let pbs: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            Some(format!(
                "{} {}/{} {:.1}%",
                r["name"].as_str()?,
                r["pages"]["folio"],
                r["pages"]["ref"],
                r["parbreak_pct"].as_f64()?
            ))
        })
        .collect();
    g.value = format!("{pass}/{n} pass ({})", pbs.join("; "));
    g.status = if pass == n {
        Status::Pass
    } else {
        Status::Fail
    };
    g.details = json!(rows);
    (g, rows)
}

// ------------------------------------------------------------------ G2 difftest

fn g2_difftest(
    th: &Thresholds,
    folio: &Path,
    bin_key: &str,
    jobs: usize,
    cache: &mut Cache,
) -> Gate {
    let n = th.f("g2_n", 300.0) as u64;
    let seed = th.f("g2_seed", 0.0) as u64;
    let max = th.f("g2_max_mismatch_pct", 2.0);
    let areas_s = th.s("g2_areas", "all");
    let areas: Vec<String> = if areas_s == "all" {
        difftest::gen::AREAS
            .iter()
            .map(|a| a.0.to_string())
            .collect()
    } else {
        areas_s.split(',').map(|s| s.trim().to_string()).collect()
    };
    let mut g = Gate {
        id: "G2",
        name: "features (difftest)",
        criterion: format!(
            "per area, seeds {seed}..{}: ≤ {max}% mismatching documents",
            seed + n - 1
        ),
        value: String::new(),
        status: Status::Pass,
        failing: Vec::new(),
        details: Value::Null,
    };
    if util::which("pdflatex").is_none() || util::which("pdftotext").is_none() {
        g.status = Status::NotMeasured;
        g.value = "needs pdflatex and pdftotext".into();
        return g;
    }
    let mut cells = Vec::new();
    let mut det = Vec::new();
    for a in &areas {
        let r = cache.get(
            &format!("g2/{a}"),
            &format!("{bin_key} n={n} seed={seed}"),
            || {
                eprintln!("goal: G2 difftest {a} --n {n}..");
                let s = difftest::area_summary(a, n, seed, jobs, folio)?;
                Ok(json!({
                    "valid": s.valid, "mismatching": s.mismatching, "secs": s.secs,
                    "classes": s.classes.iter().map(|(c, k, eg)| json!({"class": c, "docs": k, "eg": eg})).collect::<Vec<_>>(),
                }))
            },
        );
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                g.status = Status::Fail;
                g.failing.push(format!("{a}: {e}"));
                continue;
            }
        };
        let (bad, valid) = (
            r["mismatching"].as_u64().unwrap_or(0) as usize,
            r["valid"].as_u64().unwrap_or(0) as usize,
        );
        let p = pct(bad, valid);
        cells.push(format!("{a} {p:.1}%"));
        if p > max {
            g.status = Status::Fail;
            let top: Vec<String> = r["classes"]
                .as_array()
                .into_iter()
                .flatten()
                .take(2)
                .map(|c| {
                    format!(
                        "`{}` ×{} (e.g. {})",
                        c["class"].as_str().unwrap_or(""),
                        c["docs"],
                        c["eg"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                })
                .collect();
            g.failing.push(format!(
                "{a} {bad}/{valid} ({p:.1}%, {} to fix): {}",
                bad.saturating_sub((max / 100.0 * valid as f64).floor() as usize),
                top.join(", ")
            ));
        }
        det.push(json!({ "area": a, "result": r }));
    }
    g.value = cells.join(", ");
    g.details = json!(det);
    g
}

// ------------------------------------------------------------------ G3 corpus

fn has_code(r: &Value, code: &str) -> bool {
    r["diagnostics"]
        .as_array()
        .is_some_and(|d| d.iter().any(|x| x[0] == code))
}

fn doc_key(d: &Value) -> String {
    format!(
        "{}/{}",
        d["set"].as_str().unwrap_or("?"),
        d["id"].as_str().unwrap_or("?")
    )
}

/// The documents of the supported corpus: a reference that built without TeX errors
/// and no W0114 (folio claims the class).
fn supported(results: &Value) -> Vec<&Value> {
    results["docs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| {
            let r = &d["result"];
            r["ref_status"] == "ok"
                && !has_code(r, "W0114")
                && !corpus::ref_invalid(
                    d["set"].as_str().unwrap_or(""),
                    d["id"].as_str().unwrap_or(""),
                    r,
                )
        })
        .collect()
}

/// The visual outliers of one result (docs/GOAL.md "Visual outlier"): pages with a
/// SHAPE flag of at least `cells` differing blocks, pages whose coloured area on one
/// side is below `ratio` of the other's (the larger at least `color_px` pixels), and
/// a first-divergence jump of at least `jump` pages.
pub fn outliers(r: &Value, cells: u64, color_px: u64, ratio: f64, jump: f64) -> Vec<String> {
    let mut out = Vec::new();
    // (page, ref px, folio px) of every COLOR area flag
    let mut colors: Vec<(u64, u64, u64)> = Vec::new();
    for p in r["vdiff"]["pages"].as_array().into_iter().flatten() {
        let page = p["page"].as_u64().unwrap_or(0);
        for f in p["flags"].as_array().into_iter().flatten() {
            let d = f["detail"].as_str().unwrap_or("");
            let nums: Vec<u64> = d
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|w| w.parse().ok())
                .collect();
            match f["kind"].as_str() {
                Some("SHAPE") if d.contains("cells differ") => {
                    if nums.first().is_some_and(|&n| n >= cells) {
                        out.push(format!("p{page} SHAPE {} cells", nums[0]));
                    }
                }
                Some("COLOR") if d.starts_with("coloured px") => {
                    if let [a, b, ..] = nums[..] {
                        colors.push((page, a, b));
                    }
                }
                _ => {}
            }
        }
    }
    for &(page, a, b) in &colors {
        let (lo, hi) = (a.min(b), a.max(b));
        if hi < color_px || lo as f64 >= ratio * hi as f64 {
            continue;
        }
        // the coloured block only moved: within two pages the other side has it
        let moved = colors.iter().any(|&(q, qa, qb)| {
            q != page
                && q.abs_diff(page) <= 2
                && if a > b {
                    qb as f64 >= 0.5 * a as f64 && qb > qa
                } else {
                    qa as f64 >= 0.5 * b as f64 && qa > qb
                }
        });
        if !moved {
            out.push(format!("p{page} COLOR {a}/{b} px"));
        }
    }
    let pat = &r["first_divergence"]["pattern"];
    if pat["kind"] == "jump" {
        let by = pat["by"].as_f64().unwrap_or(0.0);
        if by.abs() >= jump {
            out.push(format!("jump at p{} ({by:+.1} pages)", pat["page"]));
        }
    }
    out
}

fn g3_corpus(
    th: &Thresholds,
    blocked: &BTreeMap<String, String>,
    results: Option<&Value>,
    path: &Path,
) -> Gate {
    let min = th.f("g3_within1_min_pct", 90.0);
    let max_out = th.f("g3_max_outlier_docs", 0.0) as usize;
    let mut g = Gate {
        id: "G3",
        name: "supported corpus",
        criterion: format!(
            "valid ref, no W0114: ≥ {min}% pages within ±1, ≤ {max_out} docs with a visual outlier page"
        ),
        value: String::new(),
        status: Status::NotMeasured,
        failing: Vec::new(),
        details: Value::Null,
    };
    let Some(res) = results else {
        g.value = format!(
            "no corpus results at {} (cargo xtask corpus all run + report, or goal --corpus)",
            path.display()
        );
        return g;
    };
    let docs = supported(res);
    let (mut within, mut out_docs) = (0, Vec::new());
    let mut off = Vec::new();
    // offenders whose offence is documented as blocked (GOAL.md's list)
    let (mut blocked_off, mut blocked_out) = (0usize, 0usize);
    let mut blocked_lines = Vec::new();
    for d in &docs {
        let r = &d["result"];
        let key = doc_key(d);
        let why = blocked.get(&key);
        let (rp, fp) = (r["pages"]["ref"].as_i64(), r["pages"]["folio"].as_i64());
        match (rp, fp) {
            (Some(a), Some(b)) if (a - b).abs() <= 1 => within += 1,
            (Some(a), Some(b)) if why.is_some() => {
                blocked_off += 1;
                blocked_lines.push(format!(
                    "blocked: {key}: {b} vs {a} pages ({})",
                    why.map_or("", String::as_str)
                ));
            }
            (Some(a), Some(b)) => {
                off.push(((a - b).abs(), format!("{key}: {b} vs {a} pages")));
            }
            _ => off.push((
                i64::MAX,
                format!(
                    "{}: folio {}",
                    doc_key(d),
                    r["status"].as_str().unwrap_or("no result")
                ),
            )),
        }
        let o = outliers(
            r,
            th.f("g3_shape_cells", 100.0) as u64,
            th.f("g3_color_px", 2000.0) as u64,
            th.f("g3_color_ratio", 0.1),
            th.f("g3_jump_pages", 1.0),
        );
        if !o.is_empty() {
            if let Some(w) = why {
                blocked_out += 1;
                blocked_lines.push(format!("blocked: {key}: outlier {} ({w})", o.join(", ")));
            } else {
                out_docs.push(format!("{key}: outlier {}", o.join(", ")));
            }
        }
    }
    off.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let n = docs.len();
    let p = pct(within, n);
    g.value = format!(
        "{within}/{n} within ±1 ({p:.1}%), {} outlier docs (results {})",
        out_docs.len(),
        res["ts"].as_str().unwrap_or("?")
    );
    if blocked_off + blocked_out > 0 {
        g.value = format!(
            "{within}/{n} within ±1 ({p:.1}%), {} outlier docs, blocked: {blocked_off} outside ±1, {blocked_out} outlier docs (results {})",
            out_docs.len(),
            res["ts"].as_str().unwrap_or("?")
        );
    }
    let need = ((min / 100.0) * n as f64).ceil() as usize;
    // the blocked offenders counted as passing: BLOCKED (waiting on the maintainer)
    // when that is what keeps the gate from passing
    let p_unblocked = pct(within + blocked_off, n);
    g.status = if p >= min && out_docs.len() + blocked_out <= max_out {
        Status::Pass
    } else if p_unblocked >= min && out_docs.len() <= max_out {
        Status::Blocked
    } else {
        Status::Fail
    };
    if p_unblocked < min {
        g.failing.push(format!(
            "{} more doc(s) within ±1 needed",
            need.saturating_sub(within + blocked_off)
        ));
    }
    g.failing.extend(off.into_iter().map(|x| x.1));
    g.failing.extend(out_docs);
    g.failing.extend(blocked_lines);
    g.details = json!({ "docs": n, "within1": within, "blocked_within1": blocked_off, "blocked_outliers": blocked_out });
    g
}

// ------------------------------------------------------------------ G4 fallback

fn g4_fallback(
    results: Option<&Value>,
    folio: &Path,
    bin_key: &str,
    jobs: usize,
    cache: &mut Cache,
) -> Gate {
    let mut g = Gate {
        id: "G4",
        name: "unsupported documents",
        criterion: "W0114 docs: --fallback=auto routes to pdflatex, exit 0, pages = pdflatex"
            .into(),
        value: String::new(),
        status: Status::NotMeasured,
        failing: Vec::new(),
        details: Value::Null,
    };
    let Some(res) = results else {
        g.value = "no corpus results".into();
        return g;
    };
    if util::which("pdflatex").is_none() {
        g.value = "needs pdflatex".into();
        return g;
    }
    let docs: Vec<(String, String)> = res["docs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| has_code(&d["result"], "W0114"))
        .filter_map(|d| {
            Some((
                d["set"].as_str()?.to_string(),
                d["id"].as_str()?.to_string(),
            ))
        })
        .collect();
    // cached ones first, the rest in parallel
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    let mut todo = Vec::new();
    for (s, k) in &docs {
        let name = format!("g4/{s}/{k}");
        match cache.get(&name, bin_key, || Err("not cached".into())) {
            Ok(v) => {
                out.insert(name, v);
            }
            Err(_) => todo.push((s.clone(), k.clone())),
        }
    }
    if !todo.is_empty() {
        eprintln!(
            "goal: G4 {} document(s) under --fallback=auto..",
            todo.len()
        );
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<Vec<(String, Value)>> = std::sync::Mutex::default();
    std::thread::scope(|sc| {
        for _ in 0..jobs.clamp(1, 4).min(todo.len().max(1)) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((s, k)) = todo.get(i) else { break };
                let wd = goal_dir().join("fallback").join(format!("{s}-{k}"));
                let v = match corpus::fallback_run(s, k, folio, &wd) {
                    Ok(f) => json!({ "exit": f.exit, "routed": f.routed, "pages": f.pages, "ref_pages": f.ref_pages, "secs": f.secs }),
                    Err(e) => json!({ "error": e }),
                };
                let _ = std::fs::remove_dir_all(&wd);
                if let Ok(mut d) = done.lock() {
                    d.push((format!("g4/{s}/{k}"), v));
                }
            });
        }
    });
    for (name, v) in done.into_inner().unwrap_or_default() {
        if v.get("error").is_none() {
            let _ = cache.get(&name, bin_key, || Ok(v.clone()));
        }
        out.insert(name, v);
    }
    let mut ok = 0;
    for (name, v) in &out {
        let id = name.trim_start_matches("g4/");
        let why = if let Some(e) = v["error"].as_str() {
            Some(e.to_string())
        } else if v["routed"] != true {
            Some(format!("not routed to pdflatex (exit {})", v["exit"]))
        } else if v["exit"] != "0" {
            Some(format!("exit {}", v["exit"].as_str().unwrap_or("?")))
        } else if v["pages"].is_null() || v["pages"] != v["ref_pages"] {
            Some(format!("{} vs {} pages", v["pages"], v["ref_pages"]))
        } else {
            None
        };
        match why {
            None => ok += 1,
            Some(w) => g.failing.push(format!("{id}: {w}")),
        }
    }
    g.value = format!("{ok}/{} routed and equal", out.len());
    g.status = if ok == out.len() {
        Status::Pass
    } else {
        Status::Fail
    };
    g.details = json!(out);
    g
}

// ------------------------------------------------------------------ G5 packages

/// Run `cmd` quietly (output to `log`); success or the last lines of the log.
fn quiet(cmd: &mut Command, log: &Path) -> std::result::Result<(), String> {
    let exit = util::run_with_timeout(cmd, log, Duration::from_secs(3600));
    if exit.code() == Some(0) {
        return Ok(());
    }
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let tail: Vec<&str> = text
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(3)
        .collect();
    Err(format!(
        "exit {} ({}; log {})",
        exit.describe(),
        tail.into_iter().rev().collect::<Vec<_>>().join(" / "),
        log.display()
    ))
}

/// `cargo xtask new-package` in a scratch copy of the tree, then build folio-doc and
/// run the registry tests there.
fn scaffold_check(logs: &Path) -> std::result::Result<(), String> {
    let root = util::root();
    let dir = goal_dir().join("scaffold");
    let src = dir.join("src");
    let _ = std::fs::remove_dir_all(&src);
    let files = util::capture(Command::new("git").current_dir(&root).args([
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
    ]))
    .ok_or("git ls-files failed")?;
    for f in files.lines() {
        let from = root.join(f);
        if !from.is_file() {
            continue;
        }
        let to = src.join(f);
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&from, &to).map_err(|e| format!("{f}: {e}"))?;
    }
    let cargo = || {
        let mut c = util::cargo();
        c.current_dir(&src)
            .env("CARGO_TARGET_DIR", dir.join("target"));
        c
    };
    quiet(
        cargo().args([
            "run",
            "-q",
            "-p",
            "xtask",
            "--",
            "new-package",
            "goal-probe",
        ]),
        &logs.join("scaffold-new-package.log"),
    )?;
    quiet(
        cargo().args(["test", "-p", "folio-doc", "--lib", "packages::"]),
        &logs.join("scaffold-test.log"),
    )
}

/// The unchecked items of HUMAN.md's "Publishing and keys" section. HUMAN.md is the
/// maintainer's private queue in the gitignored `private/` directory (a top-level
/// `HUMAN.md` is read when that is missing); without either, nothing is blocked.
fn publishing_items() -> Vec<String> {
    let root = util::root();
    let text = std::fs::read_to_string(root.join("private/HUMAN.md"))
        .or_else(|_| std::fs::read_to_string(root.join("HUMAN.md")))
        .unwrap_or_default();
    let mut on = false;
    let mut out = Vec::new();
    for l in text.lines() {
        if l.starts_with("## ") {
            on = l.contains("Publishing");
            continue;
        }
        if let Some(r) = l.strip_prefix("- [ ] ").filter(|_| on) {
            let t = r
                .strip_prefix("**")
                .and_then(|r| r.split_once("**"))
                .map_or(r, |(t, _)| t);
            out.push(t.trim_end_matches('.').to_string());
        }
    }
    out
}

/// One computed check of G5: `Ok`, or why it failed (`skipped: ..` is not a failure).
type CheckFn<'a> = Box<dyn FnOnce() -> std::result::Result<(), String> + 'a>;

fn g5_packages(tree_key: &str, cache: &mut Cache) -> Gate {
    let logs = goal_dir().join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let mut checks: Vec<(&str, &str, CheckFn)> = vec![
        (
            "registry",
            "every native package is a registry module (packages::tests)",
            Box::new(|| {
                quiet(
                    util::cargo().args(["test", "-p", "folio-doc", "--lib", "packages::tests"]),
                    &logs.join("registry.log"),
                )
            }),
        ),
        (
            "scaffold",
            "new-package scaffold builds and passes the registry tests",
            Box::new(|| scaffold_check(&logs)),
        ),
        (
            "ci-deps",
            "cargo xtask ci-deps",
            Box::new(|| {
                if !Path::new("/var/lib/dpkg/info").is_dir() || util::which("dpkg-query").is_none()
                {
                    return Err("skipped: no dpkg".into());
                }
                quiet(xtask_cmd().arg("ci-deps"), &logs.join("ci-deps.log"))
            }),
        ),
        (
            "packs",
            "data-pack builder and client tests",
            Box::new(|| {
                quiet(
                    util::cargo().args(["test", "-p", "xtask", "--", "dist::packs"]),
                    &logs.join("packs-xtask.log"),
                )?;
                quiet(
                    util::cargo().args(["test", "-p", "folio-packs"]),
                    &logs.join("packs-folio-packs.log"),
                )?;
                quiet(
                    util::cargo().args(["test", "-p", "folio-cli", "--test", "packs"]),
                    &logs.join("packs-cli.log"),
                )
            }),
        ),
    ];
    let mut g = Gate {
        id: "G5",
        name: "package management",
        criterion: "registry, new-package scaffold, ci-deps, data-pack tests pass; publishing is the maintainer's".into(),
        value: String::new(),
        status: Status::Pass,
        failing: Vec::new(),
        details: Value::Null,
    };
    let (mut ok, mut n) = (0, 0);
    let mut det = Vec::new();
    for (name, what, f) in checks.drain(..) {
        let v = cache.get(&format!("g5/{name}"), tree_key, || {
            eprintln!("goal: G5 {what}..");
            Ok(match f() {
                Ok(()) => json!({ "ok": true }),
                Err(e) if e.starts_with("skipped") => json!({ "skipped": e }),
                Err(e) => json!({ "ok": false, "error": e }),
            })
        });
        let v = v.unwrap_or_else(|e| json!({ "ok": false, "error": e }));
        if v.get("skipped").is_none() {
            n += 1;
            if v["ok"] == true {
                ok += 1;
            } else {
                g.status = Status::Fail;
                g.failing.push(format!(
                    "{name}: {}",
                    v["error"].as_str().unwrap_or("failed")
                ));
            }
        }
        det.push(json!({ "check": name, "result": v }));
    }
    let blocked = publishing_items();
    g.value = format!(
        "{ok}/{n} checks pass, {} publishing item(s) open",
        blocked.len()
    );
    if g.status == Status::Pass && !blocked.is_empty() {
        g.status = Status::Blocked;
    }
    g.failing.extend(
        blocked
            .iter()
            .map(|b| format!("blocked on maintainer: {b}")),
    );
    g.details = json!(det);
    g
}

// ------------------------------------------------------------------ G6 engineering

fn latest_ci() -> std::result::Result<Value, String> {
    if util::which("gh").is_none() {
        return Err("skipped: no gh".into());
    }
    let out = util::capture(Command::new("gh").current_dir(util::root()).args([
        "run",
        "list",
        "--workflow",
        "ci.yml",
        "--branch",
        "main",
        "--limit",
        "5",
        "--json",
        "status,conclusion,headSha,createdAt,url",
    ]))
    .ok_or("skipped: gh run list failed (auth or network)")?;
    let v: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    let runs = v.as_array().cloned().unwrap_or_default();
    runs.iter()
        .find(|r| r["status"] == "completed")
        .cloned()
        .map(|mut r| {
            r["in_progress"] = json!(runs.first().is_some_and(|f| f["status"] != "completed"));
            r
        })
        .ok_or_else(|| "skipped: no completed run on main".into())
}

/// A document's speed row: name, folio and pdflatex seconds, their peak RSS (KiB).
type SpeedRow = (String, f64, f64, (Option<f64>, Option<f64>));

fn geomean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| (v.iter().map(|x| x.ln()).sum::<f64>() / v.len() as f64).exp())
}

fn g6_engineering(th: &Thresholds, results: Option<&Value>, papers: &[Value]) -> Gate {
    let min = th.f("g6_speedup_min", 5.0);
    let mut g = Gate {
        id: "G6",
        name: "engineering",
        criterion: format!(
            "latest CI on main green; folio ≥ {min}× faster than one pdflatex run on every compared doc and paper"
        ),
        value: String::new(),
        status: Status::Pass,
        failing: Vec::new(),
        details: Value::Null,
    };
    let mut parts = Vec::new();
    match latest_ci() {
        Ok(r) => {
            let c = r["conclusion"].as_str().unwrap_or("?").to_string();
            let sha: String = r["headSha"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(7)
                .collect();
            parts.push(format!("CI {c} @{sha}"));
            if c != "success" {
                g.status = Status::Fail;
                g.failing.push(format!(
                    "CI on main: {c} ({})",
                    r["url"].as_str().unwrap_or("")
                ));
            }
        }
        Err(e) => parts.push(format!("CI {e}")),
    }
    // (name, folio secs, pdflatex secs, (folio rss, pdflatex rss))
    let mut rows: Vec<SpeedRow> = Vec::new();
    if let Some(res) = results {
        for d in res["docs"].as_array().into_iter().flatten() {
            let r = &d["result"];
            if !r["similarity"].is_number()
                || corpus::ref_invalid(
                    d["set"].as_str().unwrap_or(""),
                    d["id"].as_str().unwrap_or(""),
                    r,
                )
            {
                continue;
            }
            if let (Some(f), Some(p)) = (
                r["folio"]["secs"].as_f64(),
                r["pdflatex"]["run_secs"].as_f64(),
            ) {
                rows.push((
                    doc_key(d),
                    f,
                    p,
                    (
                        r["folio"]["rss_kb"].as_f64(),
                        r["pdflatex"]["run_rss_kb"].as_f64(),
                    ),
                ));
            }
        }
    }
    for p in papers {
        if let (Some(f), Some(s)) = (p["folio_secs"].as_f64(), p["pdflatex_secs"].as_f64()) {
            rows.push((
                format!("paper {}", p["name"].as_str().unwrap_or("?")),
                f,
                s,
                (p["folio_rss_kb"].as_f64(), p["pdflatex_rss_kb"].as_f64()),
            ));
        }
    }
    let mut slow: Vec<(f64, String)> = rows
        .iter()
        .filter(|r| r.2 / r.1.max(1e-3) < min)
        .map(|r| {
            (
                r.2 / r.1.max(1e-3),
                format!(
                    "{}: {:.1}× ({:.2}s vs {:.2}s)",
                    r.0,
                    r.2 / r.1.max(1e-3),
                    r.1,
                    r.2
                ),
            )
        })
        .collect();
    slow.sort_by(|a, b| a.0.total_cmp(&b.0));
    let speed: Vec<f64> = rows.iter().map(|r| r.2 / r.1.max(1e-3)).collect();
    let rss: Vec<f64> = rows
        .iter()
        .filter_map(|r| Some(r.3 .0? / r.3 .1?))
        .collect();
    let max_rss = rows
        .iter()
        .filter_map(|r| r.3 .0.map(|k| (k, &r.0)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    parts.push(format!(
        "{}/{} docs ≥ {min}× (geomean {:.1}×)",
        rows.len() - slow.len(),
        rows.len(),
        geomean(&speed).unwrap_or(0.0)
    ));
    if let Some(r) = geomean(&rss) {
        parts.push(format!(
            "peak RSS geomean {r:.2}× pdflatex, max {:.0} MB ({})",
            max_rss.map_or(0.0, |m| m.0 / 1024.0),
            max_rss.map_or("-", |m| m.1.as_str())
        ));
    }
    if !slow.is_empty() {
        g.status = Status::Fail;
    }
    if rows.is_empty() {
        g.status = Status::NotMeasured;
    }
    g.failing.extend(slow.into_iter().map(|s| s.1));
    g.value = parts.join("; ");
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §9.2: the goal's thresholds are read from docs/GOAL.md's table.
    #[test]
    fn s9_2_goal_thresholds_parse_and_repo_table_is_complete() {
        let t = Thresholds::parse(
            "x\n<!-- goal:thresholds -->\n| key | value | meaning |\n|---|---|---|\n| `g2_n` | 300 | n |\n| g1_parbreak_min | 97% | p |\n<!-- /goal:thresholds -->\n| g9 | 1 | outside |\n",
        );
        assert!((t.f("g2_n", 0.0) - 300.0).abs() < 1e-9);
        assert!((t.f("g1_parbreak_min", 0.0) - 97.0).abs() < 1e-9);
        assert!((t.f("g9", 5.0) - 5.0).abs() < 1e-9);
        let md = std::fs::read_to_string(util::root().join("docs/GOAL.md")).expect("docs/GOAL.md");
        let t = Thresholds::parse(&md);
        for k in [
            "g1_parbreak_min",
            "g2_n",
            "g2_seed",
            "g2_areas",
            "g2_max_mismatch_pct",
            "g3_within1_min_pct",
            "g3_max_outlier_docs",
            "g3_shape_cells",
            "g3_color_px",
            "g3_color_ratio",
            "g3_jump_pages",
            "g6_speedup_min",
        ] {
            assert!(t.0.contains_key(k), "docs/GOAL.md lacks threshold `{k}`");
        }
        let b = g3_blocked(
            "<!-- goal:g3-blocked -->\n| document | blocked by |\n|---|---|\n| `books/x` | HUMAN.md D-038 |\n<!-- /goal:g3-blocked -->\n| `arxiv/y` | outside |\n",
        );
        assert_eq!(b.len(), 1);
        assert_eq!(b.get("books/x").map(String::as_str), Some("HUMAN.md D-038"));
    }

    // SPEC §9.2: the private papers config (outside the repo).
    #[test]
    fn s9_2_goal_papers_config() {
        let p = parse_papers(
            "root = \"/r\" # papers\n[[paper]]\nname = \"a\"\ndir = \"x\"\nmain = \"m.tex\"\nref = \"/refs/a/m.pdf\"\n[[paper]]\nname = \"b\"\nmain = \"b.tex\"\nref = \"ref/b.pdf\"\nroot = \"/s\"\npdflatex_secs = 2.5\n",
        )
        .expect("parses");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].root, PathBuf::from("/r"));
        assert_eq!(p[0].dir, "x");
        assert_eq!(p[1].reference, PathBuf::from("/s/ref/b.pdf"));
        assert_eq!(p[1].dir, ".");
        assert_eq!(p[1].pdflatex_secs, Some(2.5));
        assert!(parse_papers("[[paper]]\nname = \"c\"\n").is_err());
    }

    // SPEC §9.2: a visual outlier page (docs/GOAL.md).
    #[test]
    fn s9_2_goal_visual_outliers() {
        let r = json!({
            "vdiff": {"pages": [
                {"page": 3, "flags": [{"kind": "SHAPE", "detail": "140 cells differ, around y=300pt"}]},
                {"page": 4, "flags": [{"kind": "SHAPE", "detail": "12 cells differ, around y=300pt"},
                                      {"kind": "COLOR", "detail": "coloured px ref 3770 folio 0"},
                                      {"kind": "COLOR", "detail": "coloured px ref 900 folio 0"}]},
                {"page": 10, "flags": [{"kind": "COLOR", "detail": "coloured px ref 7226 folio 0"}]},
                {"page": 11, "flags": [{"kind": "COLOR", "detail": "coloured px ref 0 folio 7226"}]},
            ]},
            "first_divergence": {"pattern": {"kind": "jump", "page": 9, "by": -1.4}},
        });
        let o = outliers(&r, 100, 2000, 0.1, 1.0);
        assert_eq!(
            o,
            vec![
                "p3 SHAPE 140 cells",
                "p4 COLOR 3770/0 px",
                "jump at p9 (-1.4 pages)"
            ]
        );
        assert!(outliers(&json!({}), 100, 2000, 0.1, 1.0).is_empty());
    }
}
