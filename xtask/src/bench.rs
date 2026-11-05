//! `cargo xtask bench`: run the criterion benches and store a summary.
//!
//! After `cargo bench --workspace`, every `target/criterion/**/new/estimates.json` is
//! read and its mean/median point estimates collected into
//! `target/xtask/bench/latest.json` (the previous one is kept as `previous.json`), and
//! the change against the previous run is printed. Bench numbers depend on the machine,
//! so they stay under `target/` rather than in git.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::util::{self, cargo, Result};

fn collect(criterion: &Path) -> Map<String, Value> {
    let mut out = Map::new();
    let files = util::walk(criterion, &|p| {
        p.file_name().is_some_and(|n| n == "estimates.json")
            && p.parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "new")
    });
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        // .../criterion/<group>/<bench..>/new/estimates.json → "<group>/<bench..>"
        let Some(dir) = f.parent().and_then(Path::parent) else {
            continue;
        };
        let Ok(id) = dir.strip_prefix(criterion) else {
            continue;
        };
        let mean = v.pointer("/mean/point_estimate").and_then(Value::as_f64);
        let median = v.pointer("/median/point_estimate").and_then(Value::as_f64);
        out.insert(
            id.display().to_string(),
            json!({ "mean_ns": mean, "median_ns": median }),
        );
    }
    out
}

fn fmt_ns(ns: f64) -> String {
    if ns >= 1e9 {
        format!("{:.3} s", ns / 1e9)
    } else if ns >= 1e6 {
        format!("{:.3} ms", ns / 1e6)
    } else if ns >= 1e3 {
        format!("{:.3} µs", ns / 1e3)
    } else {
        format!("{ns:.1} ns")
    }
}

pub fn main(args: &[String]) -> Result<()> {
    let root = util::root();
    let mut cmd = cargo();
    cmd.args(["bench", "--workspace"]);
    if !args.is_empty() {
        cmd.arg("--").args(args);
    }
    util::run(&mut cmd)?;

    let benches = collect(&root.join("target/criterion"));
    if benches.is_empty() {
        println!("no criterion results found under target/criterion (no benches yet?)");
        return Ok(());
    }
    let dir = root.join("target/xtask/bench");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let latest = dir.join("latest.json");
    let previous: Option<Value> = std::fs::read_to_string(&latest)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if latest.exists() {
        std::fs::rename(&latest, dir.join("previous.json")).map_err(|e| e.to_string())?;
    }
    let summary = json!({
        "ts": util::iso8601(util::unix_now()),
        "git": util::git_rev(),
        "benches": benches,
    });
    let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
    std::fs::write(&latest, text).map_err(|e| e.to_string())?;

    println!("{:<50} {:>14} {:>9}", "bench", "mean", "Δ prev");
    for (id, v) in &benches {
        let mean = v["mean_ns"].as_f64().unwrap_or(f64::NAN);
        let prev = previous
            .as_ref()
            .and_then(|p| {
                p.pointer(&format!(
                    "/benches/{}/mean_ns",
                    id.replace('~', "~0").replace('/', "~1")
                ))
            })
            .and_then(Value::as_f64);
        let delta = prev.map_or_else(
            || "new".to_string(),
            |p| format!("{:+.1}%", (mean / p - 1.0) * 100.0),
        );
        println!("{id:<50} {:>14} {delta:>9}", fmt_ns(mean));
    }
    println!("\nsummary: {}", util::rel(&latest));
    Ok(())
}
