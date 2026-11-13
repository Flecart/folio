//! Speed and memory comparison against pdflatex (`cargo xtask conform`, perf phase).
//!
//! For every document the reference (real TeX Live `pdflatex`, or `pdftex` for
//! `fmt=pdftex` docs) and the candidate are
//! each built `--perf-runs` times (default 3) in fresh work dirs, one document at a time
//! (no parallel jobs, so runs don't compete for cores). A reference "build" is the full
//! sequence the document needs (all engine runs plus bibtex/biber/makeindex); the
//! candidate is a single invocation, since folio converges internally (SPEC §7).
//!
//! * **time:** wall-clock seconds of the whole build; median over the runs.
//! * **peak RSS:** `ru_maxrss` of each process (via GNU `/usr/bin/time -f %M`, which
//!   reads it with `wait4`); the build's peak is the max over its processes, and the
//!   median over runs is reported. Linux keeps `ru_maxrss` across `execve`, so measuring
//!   directly from a fork of xtask could report xtask's own RSS. `/usr/bin/time` is a
//!   ~1 MB process that forks and execs the engine, so the inherited floor is tiny; it is
//!   measured on `/bin/true` at startup and printed as `rss floor`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::{self, Exit};

/// Runs commands under `/usr/bin/time` to get peak RSS.
#[derive(Debug, Clone)]
pub struct Meter {
    time_bin: Option<PathBuf>,
    /// Peak RSS (KiB) reported for `/bin/true`: the measurement floor.
    pub floor_kb: Option<u64>,
    /// The CPUs the runs are pinned to (`taskset -c`), see [`Meter::pinned`].
    pin: Option<String>,
}

/// The performance cores of a hybrid CPU (Linux's `/sys/devices/cpu_core/cpus`, e.g.
/// `0-11`) when `taskset` can pin a process to them; `None` on other machines.
pub fn performance_cores() -> Option<String> {
    let cpus = std::fs::read_to_string("/sys/devices/cpu_core/cpus").ok()?;
    let cpus = cpus.trim();
    let ok = !cpus.is_empty()
        && Command::new("taskset")
            .args(["-c", cpus, "true"])
            .status()
            .is_ok_and(|s| s.success());
    ok.then(|| cpus.to_string())
}

fn parse_rss(file: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().rev().find_map(|l| l.trim().parse().ok())
}

impl Meter {
    /// A meter that only measures time (no RSS).
    pub fn time_only() -> Meter {
        Meter {
            time_bin: None,
            floor_kb: None,
            pin: None,
        }
    }

    pub fn probe(scratch: &Path) -> Meter {
        let bin = PathBuf::from("/usr/bin/time");
        let out = scratch.join("rss-probe.txt");
        let _ = std::fs::create_dir_all(scratch);
        let ok = bin.is_file()
            && Command::new(&bin)
                .args(["-f", "%M", "-o"])
                .arg(&out)
                .arg("true")
                .status()
                .is_ok_and(|s| s.success());
        if let Some(floor) = ok.then(|| parse_rss(&out)).flatten() {
            Meter {
                time_bin: Some(bin),
                floor_kb: Some(floor),
                pin: None,
            }
        } else {
            eprintln!(
                "conform: warning: GNU /usr/bin/time not usable; peak RSS not measured \
                 (apt install time)"
            );
            Meter::time_only()
        }
    }

    /// This meter, its runs pinned to the performance cores of a hybrid CPU
    /// ([`performance_cores`]): a run the scheduler puts on an efficiency core takes
    /// about 1.6 times as long (docs/GOAL.md, G6).
    #[must_use]
    pub fn pinned(mut self) -> Meter {
        self.pin = performance_cores();
        self
    }

    /// Run `cmd` (stdout+stderr to `log`); returns exit, wall seconds and peak RSS (KiB).
    pub fn run(
        &self,
        cmd: &mut Command,
        log: &Path,
        timeout: Duration,
    ) -> (Exit, f64, Option<u64>) {
        let rss_file = log.with_extension("rss");
        let _ = std::fs::remove_file(&rss_file);
        // [taskset -c CPUS] [/usr/bin/time -f %M -o RSS] program args
        let mut argv: Vec<std::ffi::OsString> = Vec::new();
        if let Some(cpus) = &self.pin {
            argv.extend(["taskset".into(), "-c".into(), cpus.into()]);
        }
        if let Some(time_bin) = &self.time_bin {
            argv.extend([time_bin.into(), "-f".into(), "%M".into(), "-o".into()]);
            argv.push(rss_file.clone().into());
        }
        argv.push(cmd.get_program().into());
        argv.extend(cmd.get_args().map(Into::into));
        let mut w = Command::new(&argv[0]);
        w.args(&argv[1..]);
        if let Some(d) = cmd.get_current_dir() {
            w.current_dir(d);
        }
        for (k, v) in cmd.get_envs() {
            match v {
                Some(v) => w.env(k, v),
                None => w.env_remove(k),
            };
        }
        let t = Instant::now();
        let exit = util::run_with_timeout(&mut w, log, timeout);
        let secs = t.elapsed().as_secs_f64();
        // GNU time exits 127 if it could not exec the program.
        let exit = match exit {
            Exit::Status(s) if s.code() == Some(127) && parse_rss(&rss_file).is_none() => {
                Exit::SpawnError(format!(
                    "cannot run {}",
                    cmd.get_program().to_string_lossy()
                ))
            }
            e => e,
        };
        (exit, secs, parse_rss(&rss_file))
    }
}

/// One build's measurement.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub secs: f64,
    pub rss_kb: Option<u64>,
}

/// Median of the samples (time and RSS independently).
pub fn median(samples: &[Sample]) -> Option<Sample> {
    fn med(v: &mut [f64]) -> Option<f64> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(f64::total_cmp);
        let n = v.len();
        Some(if n % 2 == 1 {
            v[n / 2]
        } else {
            (v[n / 2 - 1] + v[n / 2]) / 2.0
        })
    }
    let mut t: Vec<f64> = samples.iter().map(|s| s.secs).collect();
    let mut r: Vec<f64> = samples
        .iter()
        .filter_map(|s| s.rss_kb)
        .map(|k| k as f64)
        .collect();
    Some(Sample {
        secs: med(&mut t)?,
        rss_kb: med(&mut r).map(|k| k.round() as u64),
    })
}

/// Perf result for one document.
#[derive(Debug, Clone)]
pub struct PerfRow {
    pub name: String,
    pub reference: Option<Sample>,
    pub cand: Option<Sample>,
    /// The candidate exited 0 and wrote a PDF on every run. Only valid rows enter the
    /// speedup/ratio aggregates: timing a binary that does nothing is meaningless.
    pub cand_valid: bool,
    pub note: Option<String>,
}

impl PerfRow {
    pub fn speedup(&self) -> Option<f64> {
        let (r, c) = (self.reference?, self.cand?);
        (self.cand_valid && c.secs > 0.0).then(|| r.secs / c.secs)
    }
    pub fn rss_ratio(&self) -> Option<f64> {
        let (r, c) = (self.reference?.rss_kb?, self.cand?.rss_kb?);
        (self.cand_valid && r > 0).then(|| c as f64 / r as f64)
    }
}

pub fn geomean(v: &[f64]) -> Option<f64> {
    if v.is_empty() || v.iter().any(|x| *x <= 0.0) {
        return None;
    }
    Some((v.iter().map(|x| x.ln()).sum::<f64>() / v.len() as f64).exp())
}

fn mb(kb: Option<u64>) -> String {
    kb.map_or_else(|| "-".into(), |k| format!("{:.1}", k as f64 / 1024.0))
}

fn secs(s: Option<Sample>) -> String {
    s.map_or_else(|| "-".into(), |s| format!("{:.3}", s.secs))
}

/// Aggregates over the rows.
#[derive(Debug, Clone)]
pub struct Totals {
    pub ref_secs: f64,
    pub ref_peak_kb: Option<u64>,
    pub valid: usize,
    pub valid_ref_secs: f64,
    pub valid_cand_secs: f64,
    pub cand_peak_kb: Option<u64>,
    pub geomean_speedup: Option<f64>,
    pub geomean_rss_ratio: Option<f64>,
}

pub fn totals(rows: &[PerfRow]) -> Totals {
    let valid: Vec<&PerfRow> = rows.iter().filter(|r| r.speedup().is_some()).collect();
    Totals {
        ref_secs: rows
            .iter()
            .filter_map(|r| r.reference)
            .map(|s| s.secs)
            .sum(),
        ref_peak_kb: rows.iter().filter_map(|r| r.reference?.rss_kb).max(),
        valid: valid.len(),
        valid_ref_secs: valid
            .iter()
            .filter_map(|r| r.reference)
            .map(|s| s.secs)
            .sum(),
        valid_cand_secs: valid.iter().filter_map(|r| r.cand).map(|s| s.secs).sum(),
        cand_peak_kb: valid.iter().filter_map(|r| r.cand?.rss_kb).max(),
        geomean_speedup: geomean(&valid.iter().filter_map(|r| r.speedup()).collect::<Vec<_>>()),
        geomean_rss_ratio: geomean(
            &valid
                .iter()
                .filter_map(|r| r.rss_ratio())
                .collect::<Vec<_>>(),
        ),
    }
}

pub fn print_table(rows: &[PerfRow], runs: usize, meter: &Meter, ref_desc: &str) {
    let w = rows.iter().map(|r| r.name.len()).max().unwrap_or(3).max(3);
    println!(
        "\nperf: ref={ref_desc}, median of {runs} run(s), one doc at a time; rss floor {} MB",
        mb(meter.floor_kb)
    );
    println!(
        "{:<w$}  {:>8} {:>8} {:>8}  {:>7} {:>7} {:>6}",
        "doc", "ref s", "cand s", "speedup", "ref MB", "cand MB", "ratio"
    );
    println!("{}", "-".repeat(w + 52));
    for r in rows {
        let cand_mark = if r.cand.is_some() && !r.cand_valid {
            "*"
        } else {
            " "
        };
        println!(
            "{:<w$}  {:>8} {:>7}{cand_mark} {:>8}  {:>7} {:>7} {:>6}{}",
            r.name,
            secs(r.reference),
            secs(r.cand),
            r.speedup()
                .map_or_else(|| "-".into(), |s| format!("{s:.2}x")),
            mb(r.reference.and_then(|s| s.rss_kb)),
            mb(r.cand.and_then(|s| s.rss_kb)),
            r.rss_ratio()
                .map_or_else(|| "-".into(), |s| format!("{s:.2}")),
            r.note
                .as_ref()
                .map_or(String::new(), |n| format!("  ({n})")),
        );
    }
    let t = totals(rows);
    println!(
        "totals: ref {:.2}s over {} docs (peak {} MB)",
        t.ref_secs,
        rows.len(),
        mb(t.ref_peak_kb)
    );
    if t.valid == 0 {
        println!("        candidate: no doc built a PDF with exit 0 (marked *), so no speedup yet");
    } else {
        println!(
            "        on the {} docs the candidate builds: ref {:.2}s vs cand {:.2}s ({:.2}x total), \
             geomean speedup {}, cand peak {} MB, geomean RSS ratio {}",
            t.valid,
            t.valid_ref_secs,
            t.valid_cand_secs,
            t.valid_ref_secs / t.valid_cand_secs.max(1e-9),
            t.geomean_speedup.map_or_else(|| "-".into(), |g| format!("{g:.2}x")),
            mb(t.cand_peak_kb),
            t.geomean_rss_ratio.map_or_else(|| "-".into(), |g| format!("{g:.2}")),
        );
    }
}

/// JSON for history.jsonl / report.json.
pub fn to_json(rows: &[PerfRow], runs: usize, meter: &Meter, ref_desc: &str) -> Value {
    let t = totals(rows);
    // `+ 0.0` turns the -0.0 of an empty f64 sum into 0.0.
    let r3 = |x: f64| (x * 1000.0).round() / 1000.0 + 0.0;
    json!({
        "reference": ref_desc,
        "runs": runs,
        "rss_floor_kb": meter.floor_kb,
        "totals": {
            "ref_secs": r3(t.ref_secs),
            "ref_peak_kb": t.ref_peak_kb,
            "cand_valid_docs": t.valid,
            "valid_ref_secs": r3(t.valid_ref_secs),
            "valid_cand_secs": r3(t.valid_cand_secs),
            "cand_peak_kb": t.cand_peak_kb,
            "geomean_speedup": t.geomean_speedup.map(r3),
            "geomean_rss_ratio": t.geomean_rss_ratio.map(r3),
        },
        "docs": rows.iter().map(|r| (r.name.clone(), json!({
            "ref_s": r.reference.map(|s| r3(s.secs)),
            "ref_rss_kb": r.reference.and_then(|s| s.rss_kb),
            "cand_s": r.cand.map(|s| r3(s.secs)),
            "cand_rss_kb": r.cand.and_then(|s| s.rss_kb),
            "cand_valid": r.cand_valid,
        }))).collect::<serde_json::Map<_, _>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: f64, rss: u64) -> Sample {
        Sample {
            secs,
            rss_kb: Some(rss),
        }
    }

    #[test]
    fn median_odd_even() {
        let m = median(&[s(3.0, 30), s(1.0, 10), s(2.0, 20)]).expect("non-empty");
        assert!((m.secs - 2.0).abs() < 1e-12);
        assert_eq!(m.rss_kb, Some(20));
        let m = median(&[s(1.0, 10), s(2.0, 21)]).expect("non-empty");
        assert!((m.secs - 1.5).abs() < 1e-12);
        assert_eq!(m.rss_kb, Some(16));
        assert!(median(&[]).is_none());
    }

    #[test]
    fn aggregates_only_use_valid_rows() {
        let rows = vec![
            PerfRow {
                name: "a".into(),
                reference: Some(s(2.0, 100)),
                cand: Some(s(1.0, 50)),
                cand_valid: true,
                note: None,
            },
            PerfRow {
                name: "b".into(),
                reference: Some(s(8.0, 400)),
                cand: Some(s(1.0, 100)),
                cand_valid: true,
                note: None,
            },
            PerfRow {
                name: "c".into(),
                reference: Some(s(1.0, 100)),
                cand: Some(s(0.01, 1)),
                cand_valid: false,
                note: None,
            },
        ];
        let t = totals(&rows);
        assert_eq!(t.valid, 2);
        assert!((t.geomean_speedup.expect("valid rows") - 4.0).abs() < 1e-9);
        assert!((t.geomean_rss_ratio.expect("valid rows") - (0.5f64 * 0.25).sqrt()).abs() < 1e-9);
        assert!((t.ref_secs - 11.0).abs() < 1e-9);
        assert_eq!(t.ref_peak_kb, Some(400));
    }
}
