//! `cargo xtask throughput`: documents per minute when many compiles run in parallel,
//! folio against pdflatex (a build server's view; G6 times one run at a time).
//!
//! The documents are the G1 papers config ([`goal::papers_config`], private to the
//! machine) or the `--doc FILE`s given. For every parallelism in `--jobs`, each document
//! is compiled `--reps` times by that many worker threads pulling from one queue; the
//! table gives the wall time, documents per minute, the mean time of one job and the
//! peak RSS of one job (`conform::perf::Meter`, GNU `/usr/bin/time`). `jobs × max RSS`
//! bounds the memory in use, so the table answers "how many papers per minute with X GB".
//!
//! A folio job is one complete build: references, citations and the bibliography are
//! resolved in the one invocation (SPEC §7). With `--pdflatex`, pdflatex is timed the
//! same way, one run per job; for a papers-config document the run starts from the
//! reference's `.aux` and `.bbl` (a final run), for a `--doc` from nothing. A complete
//! pdflatex build is about three runs plus BibTeX, so its builds per minute are shown as
//! runs per minute divided by `--runs-per-build` (default 3; BibTeX's time not counted,
//! which favours pdflatex). Work files and `latest.json` go to
//! `$CARGO_TARGET_DIR/throughput/`; runs never fetch data packs (`FOLIO_PACKS=never`,
//! ADR-0013). Not owned here: one-run timing and RSS per document (`goal.rs` G6,
//! `conform/perf.rs`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::conform::perf::Meter;
use crate::goal;
use crate::util::{self, Exit, Result};

const USAGE: &str = "\
cargo xtask throughput [options]
  documents: the G1 papers config ($FOLIO_PAPERS or ~/.config/folio/papers.toml),
             or --doc FILE (repeatable)
  --jobs 1,2,4,8         folio parallelism levels (default: 1,2,4,8 up to the CPU count)
  --reps N               folio compiles per document and level (default 4)
  --pdflatex             also time pdflatex
  --pdflatex-jobs 1,6,12 pdflatex parallelism levels (default: 1, CPUs/2, CPUs)
  --pdflatex-reps N      pdflatex runs per document and level (default 1)
  --runs-per-build R     pdflatex runs in one complete build (default 3)
  --bin FILE | --no-build  the folio binary (default: build target/release/folio)
  --timeout SECS         per job (default 300)
";

/// One document to compile.
struct Doc {
    /// The directory the engines run from.
    root: PathBuf,
    /// The document's directory relative to `root` (on `TEXINPUTS`).
    dir: String,
    /// The main file, relative to `dir`.
    main: String,
    /// Where the reference's `.aux`/`.bbl` live (pdflatex's final run starts from them).
    aux_from: Option<PathBuf>,
}

impl Doc {
    fn stem(&self) -> String {
        Path::new(&self.main)
            .file_stem()
            .map_or_else(|| "main".into(), |s| s.to_string_lossy().into_owned())
    }

    fn tex_path(&self) -> String {
        format!(".:{}:", self.dir)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Engine {
    Folio,
    Pdflatex,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Engine::Folio => "folio",
            Engine::Pdflatex => "pdflatex",
        }
    }
}

struct Opts {
    jobs: Vec<usize>,
    reps: usize,
    pdflatex: bool,
    pdf_jobs: Vec<usize>,
    pdf_reps: usize,
    runs_per_build: f64,
    bin: Option<PathBuf>,
    build: bool,
    docs: Vec<PathBuf>,
    timeout: Duration,
}

/// One parallelism level of one engine.
struct Row {
    engine: Engine,
    jobs: usize,
    total: usize,
    ok: usize,
    wall: f64,
    mean_secs: f64,
    mean_rss_mb: Option<f64>,
    max_rss_mb: Option<f64>,
}

impl Row {
    /// Successful jobs per minute.
    fn per_min(&self) -> f64 {
        if self.wall > 0.0 {
            60.0 * self.ok as f64 / self.wall
        } else {
            0.0
        }
    }

    fn to_json(&self, runs_per_build: f64) -> Value {
        json!({
            "engine": self.engine.name(),
            "jobs": self.jobs,
            "total": self.total,
            "ok": self.ok,
            "wall_secs": self.wall,
            "per_min": self.per_min(),
            "builds_per_min": self.builds_per_min(runs_per_build),
            "mean_job_secs": self.mean_secs,
            "mean_rss_mb": self.mean_rss_mb,
            "max_rss_mb": self.max_rss_mb,
        })
    }

    /// Complete builds per minute: a folio job is one; pdflatex needs `runs_per_build`.
    fn builds_per_min(&self, runs_per_build: f64) -> f64 {
        match self.engine {
            Engine::Folio => self.per_min(),
            Engine::Pdflatex => self.per_min() / runs_per_build,
        }
    }
}

fn parse_list(v: &str) -> Result<Vec<usize>> {
    v.split(',')
        .map(|s| {
            s.trim()
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("throughput: bad job count `{s}`"))
        })
        .collect()
}

fn parse_opts(args: &[String]) -> Result<Opts> {
    let cpus = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let mut o = Opts {
        jobs: [1, 2, 4, 8].into_iter().filter(|j| *j <= cpus).collect(),
        reps: 4,
        pdflatex: false,
        pdf_jobs: {
            let mut v = vec![1, (cpus / 2).max(1), cpus];
            v.dedup();
            v
        },
        pdf_reps: 1,
        runs_per_build: 3.0,
        bin: None,
        build: true,
        docs: Vec::new(),
        timeout: Duration::from_secs(300),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("throughput: `{a}` needs a value\n{USAGE}"))
        };
        let num = |s: String| {
            s.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("throughput: bad number `{s}`"))
        };
        match a.as_str() {
            "--jobs" => o.jobs = parse_list(&val()?)?,
            "--reps" => o.reps = num(val()?)?,
            "--pdflatex" => o.pdflatex = true,
            "--pdflatex-jobs" => o.pdf_jobs = parse_list(&val()?)?,
            "--pdflatex-reps" => o.pdf_reps = num(val()?)?,
            "--runs-per-build" => {
                let v = val()?;
                o.runs_per_build = v
                    .parse::<f64>()
                    .ok()
                    .filter(|r| *r > 0.0)
                    .ok_or_else(|| format!("throughput: bad --runs-per-build `{v}`"))?;
            }
            "--bin" => o.bin = Some(PathBuf::from(val()?)),
            "--no-build" => o.build = false,
            "--doc" => o.docs.push(PathBuf::from(val()?)),
            "--timeout" => o.timeout = Duration::from_secs(num(val()?)? as u64),
            "-h" | "--help" => return Err(USAGE.into()),
            _ => return Err(format!("throughput: unknown option `{a}`\n{USAGE}")),
        }
    }
    Ok(o)
}

fn documents(o: &Opts) -> Result<Vec<Doc>> {
    if !o.docs.is_empty() {
        return o
            .docs
            .iter()
            .map(|p| {
                let p = std::fs::canonicalize(p)
                    .map_err(|e| format!("throughput: {}: {e}", p.display()))?;
                let main = p
                    .file_name()
                    .ok_or_else(|| format!("throughput: {} is not a file", p.display()))?;
                Ok(Doc {
                    root: p
                        .parent()
                        .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
                    dir: ".".into(),
                    main: main.to_string_lossy().into_owned(),
                    aux_from: None,
                })
            })
            .collect();
    }
    let cfg = goal::papers_config()
        .filter(|p| p.is_file())
        .ok_or_else(|| format!("throughput: no papers config and no --doc\n{USAGE}"))?;
    let text = std::fs::read_to_string(&cfg).map_err(|e| format!("{}: {e}", cfg.display()))?;
    Ok(goal::parse_papers(&text)?
        .into_iter()
        .map(|p| Doc {
            aux_from: p.reference.parent().map(Path::to_path_buf),
            root: p.root,
            dir: p.dir,
            main: p.main,
        })
        .collect())
}

/// One job: returns whether it produced a PDF, its wall seconds and peak RSS (KiB).
fn run_one(
    engine: Engine,
    doc: &Doc,
    folio: &Path,
    meter: &Meter,
    work: &Path,
    timeout: Duration,
) -> (bool, f64, Option<u64>) {
    let _ = std::fs::create_dir_all(work);
    let main = Path::new(&doc.dir).join(&doc.main);
    let (mut cmd, pdf) = match engine {
        Engine::Folio => {
            let pdf = work.join("out.pdf");
            let mut c = Command::new(folio);
            c.args(["--fallback=never", "--color=never"])
                .arg(&main)
                .arg("-o")
                .arg(&pdf)
                .env("FOLIO_PACKS", "never");
            (c, pdf)
        }
        Engine::Pdflatex => {
            let stem = doc.stem();
            if let Some(from) = &doc.aux_from {
                for ext in ["aux", "bbl"] {
                    let _ = std::fs::copy(
                        from.join(format!("{stem}.{ext}")),
                        work.join(format!("{stem}.{ext}")),
                    );
                }
            }
            let mut c = Command::new("pdflatex");
            c.arg("-interaction=batchmode")
                .arg(format!("-output-directory={}", work.display()))
                .arg(&main);
            (c, work.join(format!("{stem}.pdf")))
        }
    };
    cmd.current_dir(&doc.root);
    for k in ["TEXINPUTS", "BIBINPUTS", "BSTINPUTS"] {
        cmd.env(k, doc.tex_path());
    }
    let (exit, secs, rss) = meter.run(&mut cmd, &work.join("run.log"), timeout);
    let ok = !matches!(exit, Exit::Timeout | Exit::SpawnError(_)) && pdf.is_file();
    (ok, secs, rss)
}

/// Every document `reps` times on `jobs` worker threads.
#[allow(clippy::too_many_arguments)]
fn run_level(
    engine: Engine,
    docs: &[Doc],
    jobs: usize,
    reps: usize,
    folio: &Path,
    meter: &Meter,
    dir: &Path,
    timeout: Duration,
) -> Row {
    let _ = std::fs::remove_dir_all(dir);
    let list: Vec<&Doc> = (0..reps).flat_map(|_| docs.iter()).collect();
    let next = AtomicUsize::new(0);
    let samples = Mutex::new(Vec::new());
    let t = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(doc) = list.get(i) else { break };
                let r = run_one(
                    engine,
                    doc,
                    folio,
                    meter,
                    &dir.join(format!("j{i}")),
                    timeout,
                );
                samples
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(r);
            });
        }
    });
    let wall = t.elapsed().as_secs_f64();
    let samples = samples.into_inner().unwrap_or_else(PoisonError::into_inner);
    let good: Vec<_> = samples.iter().filter(|s| s.0).collect();
    let n = good.len().max(1) as f64;
    let rss: Vec<f64> = good
        .iter()
        .filter_map(|s| s.2)
        .map(|kb| kb as f64 / 1024.0)
        .collect();
    Row {
        engine,
        jobs,
        total: list.len(),
        ok: good.len(),
        wall,
        mean_secs: good.iter().map(|s| s.1).sum::<f64>() / n,
        mean_rss_mb: (!rss.is_empty()).then(|| rss.iter().sum::<f64>() / rss.len() as f64),
        max_rss_mb: rss.iter().copied().reduce(f64::max),
    }
}

fn mb(v: Option<f64>) -> String {
    v.map_or_else(|| "-".into(), |m| format!("{m:.0} MB"))
}

fn print_row(r: &Row, runs_per_build: f64) {
    let builds = match r.engine {
        Engine::Folio => "(same)".to_string(),
        Engine::Pdflatex => format!("{:.1}", r.builds_per_min(runs_per_build)),
    };
    println!(
        "{:<9} {:>4} {:>7} {:>7.1}s {:>8.1} {:>11} {:>8.2}s {:>9} {:>9} {:>10}",
        r.engine.name(),
        r.jobs,
        format!("{}/{}", r.ok, r.total),
        r.wall,
        r.per_min(),
        builds,
        r.mean_secs,
        mb(r.mean_rss_mb),
        mb(r.max_rss_mb),
        mb(r.max_rss_mb.map(|m| m * r.jobs as f64)),
    );
}

pub fn main(args: &[String]) -> Result<()> {
    let o = parse_opts(args)?;
    let docs = documents(&o)?;
    if docs.is_empty() {
        return Err("throughput: no documents".into());
    }
    let folio = if let Some(b) = &o.bin {
        b.clone()
    } else {
        if o.build {
            util::run(util::cargo().args(["build", "--release", "-p", "folio-cli"]))?;
        }
        util::target_dir().join("release/folio")
    };
    if !folio.is_file() {
        return Err(format!(
            "throughput: no folio binary at {}",
            folio.display()
        ));
    }
    let folio = std::fs::canonicalize(&folio).unwrap_or(folio);
    if o.pdflatex && util::which("pdflatex").is_none() {
        return Err("throughput: --pdflatex, but no pdflatex on PATH".into());
    }
    let out = util::target_dir().join("throughput");
    let meter = Meter::probe(&out);
    let cpus = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    println!(
        "throughput: {} document(s), folio {} ({} CPUs)",
        docs.len(),
        folio.display(),
        cpus
    );
    println!(
        "{:<9} {:>4} {:>7} {:>8} {:>8} {:>11} {:>9} {:>9} {:>9} {:>10}",
        "engine",
        "jobs",
        "done",
        "wall",
        "runs/min",
        "builds/min",
        "job mean",
        "RSS mean",
        "RSS max",
        "jobs x max"
    );
    let mut rows = Vec::new();
    let mut levels: Vec<(Engine, usize, usize)> =
        o.jobs.iter().map(|j| (Engine::Folio, *j, o.reps)).collect();
    if o.pdflatex {
        levels.extend(
            o.pdf_jobs
                .iter()
                .map(|j| (Engine::Pdflatex, *j, o.pdf_reps)),
        );
    }
    for (engine, jobs, reps) in levels {
        let dir = out.join(format!("{}-{jobs}", engine.name()));
        let row = run_level(engine, &docs, jobs, reps, &folio, &meter, &dir, o.timeout);
        print_row(&row, o.runs_per_build);
        rows.push(row);
    }
    let best = |e: Engine| {
        rows.iter()
            .filter(|r| r.engine == e)
            .map(|r| r.builds_per_min(o.runs_per_build))
            .reduce(f64::max)
    };
    if let (Some(f), Some(p)) = (best(Engine::Folio), best(Engine::Pdflatex)) {
        println!(
            "best: folio {f:.0} complete builds/min, pdflatex {p:.1} ({} runs each, BibTeX \
             not counted): {:.1}x",
            o.runs_per_build,
            f / p.max(f64::MIN_POSITIVE)
        );
    }
    let report = json!({
        "date": util::iso8601(util::unix_now()),
        "rev": util::git_rev(),
        "cpus": cpus,
        "folio": folio.display().to_string(),
        "documents": docs.len(),
        "runs_per_build": o.runs_per_build,
        "rows": rows.iter().map(|r| r.to_json(o.runs_per_build)).collect::<Vec<_>>(),
    });
    let path = out.join("latest.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_lists_parse_and_reject_zero() {
        assert_eq!(parse_list("1, 4,8").expect("valid list"), vec![1, 4, 8]);
        assert!(parse_list("0").is_err());
        assert!(parse_list("x").is_err());
    }

    #[test]
    fn pdflatex_builds_divide_runs() {
        let r = Row {
            engine: Engine::Pdflatex,
            jobs: 1,
            total: 6,
            ok: 6,
            wall: 60.0,
            mean_secs: 10.0,
            mean_rss_mb: None,
            max_rss_mb: None,
        };
        assert!((r.per_min() - 6.0).abs() < 1e-9);
        assert!((r.builds_per_min(3.0) - 2.0).abs() < 1e-9);
    }
}
