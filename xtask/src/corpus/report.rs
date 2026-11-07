//! `cargo xtask corpus <set> report`: `target/corpus/report.md`, `results.json` and the
//! side-by-sides of flagged pages (`target/corpus/sbs/<set>/`), from the cached results
//! of every set: an overview across sets, the references with TeX errors (left out of
//! every metric, `reflog.rs`), the long-document scaling, then per set its composition,
//! aggregates, crashes, ranked gaps, worst documents, first divergence ranked by page
//! (`conform/diverge.rs`) and per-document table. Results written before a field existed
//! get it here (`enrich`: reference errors from the log, the divergence from the PDFs).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{json, Value};

use super::{reflog, Paper, Set};
use crate::conform::{perf, vdiff};
use crate::util::{self, Result};

/// (kind, cause) of a gap, and the documents it affects plus its occurrences.
type GapKey = (String, String);
type GapCount = (BTreeSet<String>, usize);
type Gaps = BTreeMap<GapKey, GapCount>;

/// Documents of at least this many reference pages enter the scaling table.
const LONG_PAGES: u64 = 100;
/// Worst documents listed per set.
const WORST_PER_SET: usize = 3;

/// The gap key of one diagnostic, or `None` for diagnostics that are not gaps
/// (undefined references, overfull boxes, …).
pub fn gap_key(code: &str, msg: &str) -> Option<(String, String)> {
    let first_tick = || {
        let s = msg.find('`')? + 1;
        let e = msg[s..].find('`')? + s;
        Some(msg[s..e].to_string())
    };
    let generic = || {
        // `…` spans and numbers vary per occurrence; keep the shape of the message.
        let mut out = String::new();
        let mut in_tick = false;
        for c in msg.chars() {
            if c == '`' {
                in_tick = !in_tick;
                if in_tick {
                    out.push_str("`…`");
                }
            } else if !in_tick {
                out.push(if c.is_ascii_digit() { 'N' } else { c });
            }
        }
        let out = out
            .split(" (SPEC")
            .next()
            .unwrap_or(&out)
            .trim()
            .to_string();
        out.split("; ").next().unwrap_or(&out).to_string()
    };
    let k = match code {
        "W0003" => ("package", format!("unknown package `{}`", first_tick()?)),
        "W0001" => ("command", format!("unknown command `{}`", first_tick()?)),
        "W0002" => (
            "environment",
            format!("unknown environment `{}`", first_tick()?),
        ),
        "W0302" => ("class", format!("unknown class `{}`", first_tick()?)),
        "W0301" if msg.contains("not supported") => (
            "unsupported",
            format!("`{}` not supported (W0301)", first_tick()?),
        ),
        "W0301" => ("unsupported", format!("{} (W0301)", generic())),
        "W0113" => {
            let pkg = msg.split("package `").nth(1)?.split('`').next()?;
            (
                "package-code",
                format!("package `{pkg}` code outside the class-author subset (W0113)"),
            )
        }
        "W0114" => (
            "class",
            format!("unsupported document class `{}` (W0114)", first_tick()?),
        ),
        c if c.starts_with("W01") => (
            "fallback",
            format!(
                "`{}` would need the §9.3 fallback ({c})",
                first_tick().unwrap_or_default()
            ),
        ),
        "W0310" => (
            "font",
            format!(
                "font shape `{}` substituted (W0310)",
                msg.strip_prefix("font shape ")?.split(' ').next()?
            ),
        ),
        "W0307" => ("font", "missing character (W0307)".to_string()),
        "W0311" => ("input", "input file not found (W0311)".to_string()),
        "W0801" => ("data", format!("{msg} (W0801)")),
        "PANIC" => (
            "crash",
            format!(
                "panic: {}",
                msg.split("panicked at").nth(1).unwrap_or(msg).trim()
            ),
        ),
        "FATAL" => ("fatal", format!("fatal: {}", generic())),
        c if c.starts_with('E') => ("error", format!("{} ({c})", generic())),
        _ => return None,
    };
    Some((k.0.to_string(), k.1))
}

fn median(mut v: Vec<f64>) -> Option<f64> {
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

fn mb(kb: &Value) -> String {
    kb.as_f64()
        .map_or("-".into(), |k| format!("{:.0}", k / 1024.0))
}

fn secs(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |s| format!("{s:.2}"))
}

fn sim(r: &Value) -> String {
    match (r["similarity"].as_f64(), r["similarity_exact"].as_bool()) {
        (Some(s), Some(false)) => format!("≤{s:.3}"),
        (Some(s), _) => format!("{s:.3}"),
        _ => "-".into(),
    }
}

/// How bad a compared document looks, for picking the worst ones: low similarity, many
/// flagged pages, a page-count difference, blank pages (`-1` when there is nothing to
/// compare; those documents are listed with the crashes).
fn badness(r: &Value) -> f64 {
    match r["status"].as_str() {
        Some("ok" | "errors") => {}
        _ => return -1.0,
    }
    if r["ref_status"] != "ok" || ref_invalid(r) {
        return -1.0;
    }
    let sim = r["similarity"].as_f64().unwrap_or(0.0);
    let compared = r["vdiff"]["compared"].as_f64().unwrap_or(1.0).max(1.0);
    let flagged = r["vdiff"]["pages"].as_array().map_or(0, Vec::len) as f64;
    let (rp, fp) = (
        r["pages"]["ref"].as_f64().unwrap_or(0.0),
        r["pages"]["folio"].as_f64().unwrap_or(0.0),
    );
    let blank = r["blank_pages"]["folio"].as_f64().unwrap_or(0.0)
        - r["blank_pages"]["ref"].as_f64().unwrap_or(0.0);
    (1.0 - sim) * 2.0
        + flagged / compared
        + ((rp - fp).abs() / rp.max(1.0)).min(1.0)
        + (blank.max(0.0) / fp.max(1.0)).min(1.0)
}

/// Least-squares `y = a + b·x`; returns (a, b, R²).
fn linfit(pts: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = pts.len() as f64;
    if pts.len() < 3 {
        return None;
    }
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
    let (mx, my) = (sx / n, sy / n);
    let sxx: f64 = pts.iter().map(|(x, _)| (x - mx) * (x - mx)).sum();
    let sxy: f64 = pts.iter().map(|(x, y)| (x - mx) * (y - my)).sum();
    let syy: f64 = pts.iter().map(|(_, y)| (y - my) * (y - my)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let b = sxy / sxx;
    let a = my - b * mx;
    let r2 = if syy > 0.0 {
        (sxy * sxy) / (sxx * syy)
    } else {
        1.0
    };
    Some((a, b, r2))
}

struct Row {
    set: String,
    paper: Paper,
    r: Value,
    src: Value,
    sbs: Vec<String>,
}

fn is_crash(r: &Value) -> bool {
    matches!(
        r["status"].as_str(),
        Some("crash" | "timeout" | "nopdf" | "emptypdf" | "fatal")
    )
}

fn compiled(r: &Value) -> bool {
    matches!(r["status"].as_str(), Some("ok" | "errors"))
}

/// The reference was built with TeX errors: it shows TeX's error recovery, so the
/// document is left out of every comparison metric (SPEC §9.2, `reflog.rs`).
fn ref_invalid(r: &Value) -> bool {
    reflog::of_result(r).is_some()
}

/// The gaps of one document, added to `gaps`.
fn doc_gaps(gaps: &mut Gaps, key: &str, r: &Value) {
    let mut add = |kind: &str, what: String, n: usize| {
        let e = gaps.entry((kind.to_string(), what)).or_default();
        e.0.insert(key.to_string());
        e.1 += n;
    };
    if let Some(s) = r["status"].as_str().filter(|_| is_crash(r)) {
        add("crash", format!("folio {s}"), 1);
    }
    if let Some(ds) = r["diagnostics"].as_array() {
        let mut fallback = 0;
        for d in ds {
            let (Some(c), Some(m)) = (d[0].as_str(), d[1].as_str()) else {
                continue;
            };
            if c.starts_with("W01") && c != "W0113" {
                fallback += 1;
            }
            if let Some((k, w)) = gap_key(c, m) {
                add(&k, w, 1);
            }
        }
        if fallback > 0 {
            add(
                "fallback",
                "needs the §9.3 pdflatex fallback under --fallback=auto (any W0101–W0112, W0114)"
                    .into(),
                fallback,
            );
        }
    }
    if ref_invalid(r) {
        return;
    }
    if let Some(t) = r["vdiff"]["totals"].as_object() {
        for (k, v) in t {
            let n = usize::try_from(v.as_u64().unwrap_or(0)).unwrap_or(0);
            if n > 0 {
                add("visual", format!("{k} flag on ≥1 page"), n);
            }
        }
    }
    let (a, b) = (r["pages"]["ref"].as_i64(), r["pages"]["folio"].as_i64());
    if let (Some(a), Some(b)) = (a, b) {
        if (a - b).abs() > 1 {
            add("layout", "page count differs by more than 1".into(), 1);
        }
    }
    let blank = r["blank_pages"]["folio"].as_i64().unwrap_or(0)
        - r["blank_pages"]["ref"].as_i64().unwrap_or(0);
    if blank > 0 {
        add(
            "layout",
            "more blank (textless) pages than the reference".into(),
            usize::try_from(blank).unwrap_or(0),
        );
    }
    if r["similarity"].as_f64().is_some_and(|s| s < 0.90) {
        add("text", "word similarity below 0.90".into(), 1);
    }
}

fn ranked(gaps: Gaps) -> Vec<(GapKey, GapCount)> {
    let mut v: Vec<(GapKey, GapCount)> = gaps.into_iter().collect();
    v.sort_by(|a, b| {
        b.1 .0
            .len()
            .cmp(&a.1 .0.len())
            .then(b.1 .1.cmp(&a.1 .1))
            .then(a.0.cmp(&b.0))
    });
    v
}

/// Aggregate numbers of a group of rows.
struct Agg {
    docs: usize,
    status: BTreeMap<String, usize>,
    compared: usize,
    median_sim: Option<f64>,
    /// The median with two-column documents compared in column order
    /// (`similarity_cols`).
    median_sim_cols: Option<f64>,
    exact_pages: usize,
    within1: usize,
    speed: Option<f64>,
    speed_build: Option<f64>,
    rss: Option<f64>,
    timed: usize,
    pages_ref: u64,
    /// Paragraph line breaks summed over the compared documents: (paragraphs,
    /// matched, agree).
    parbreak: (u64, u64, u64),
}

fn aggregate(rows: &[&Row]) -> Agg {
    let compared: Vec<&&Row> = rows
        .iter()
        .filter(|x| x.r["similarity"].is_number() && !ref_invalid(&x.r))
        .collect();
    let mut status = BTreeMap::new();
    for x in rows {
        *status
            .entry(x.r["status"].as_str().unwrap_or("?").to_string())
            .or_default() += 1;
    }
    let pages_eq = |d: i64| {
        compared
            .iter()
            .filter(|x| {
                let (a, b) = (x.r["pages"]["ref"].as_i64(), x.r["pages"]["folio"].as_i64());
                matches!((a, b), (Some(a), Some(b)) if (a - b).abs() <= d)
            })
            .count()
    };
    let (mut speed, mut speed_build, mut rss) = (Vec::new(), Vec::new(), Vec::new());
    for x in rows.iter().filter(|x| compiled(&x.r) && !ref_invalid(&x.r)) {
        let f = x.r["folio"]["secs"].as_f64();
        if let (Some(f), Some(p)) = (f, x.r["pdflatex"]["run_secs"].as_f64()) {
            speed.push(p / f);
        }
        if let (Some(f), Some(p)) = (f, x.r["pdflatex"]["build_secs"].as_f64()) {
            speed_build.push(p / f);
        }
        if let (Some(f), Some(p)) = (
            x.r["folio"]["rss_kb"].as_f64(),
            x.r["pdflatex"]["run_rss_kb"].as_f64(),
        ) {
            rss.push(f / p);
        }
    }
    Agg {
        docs: rows.len(),
        status,
        compared: compared.len(),
        median_sim: median(
            compared
                .iter()
                .filter_map(|x| x.r["similarity"].as_f64())
                .collect(),
        ),
        median_sim_cols: median(
            compared
                .iter()
                .filter_map(|x| {
                    x.r["similarity_cols"]
                        .as_f64()
                        .or(x.r["similarity"].as_f64())
                })
                .collect(),
        ),
        exact_pages: pages_eq(0),
        within1: pages_eq(1),
        timed: speed.len(),
        speed: perf::geomean(&speed),
        speed_build: perf::geomean(&speed_build),
        rss: perf::geomean(&rss),
        pages_ref: rows
            .iter()
            .filter_map(|x| x.r["pages"]["ref"].as_u64())
            .sum(),
        parbreak: compared.iter().fold((0, 0, 0), |(p, m, a), x| {
            let pb = &x.r["parbreak"];
            let n = |k: &str| pb[k].as_u64().unwrap_or(0);
            (p + n("paragraphs"), m + n("matched"), a + n("agree"))
        }),
    }
}

/// `agree of matched (pct)` of a result's or a set's paragraph line breaks.
fn parbreak_cell((p, m, a): (u64, u64, u64)) -> String {
    if m == 0 {
        return "-".into();
    }
    format!(
        "{a}/{m} ({:.1}%, {p} paragraphs)",
        100.0 * a as f64 / m as f64
    )
}

fn fmt_status(m: &BTreeMap<String, usize>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn opt(v: Option<f64>, prec: usize) -> String {
    v.map_or("-".into(), |x| format!("{x:.prec$}"))
}

fn count_by<'a>(rows: &[&'a Row], f: impl Fn(&'a Row) -> String) -> String {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for x in rows {
        *m.entry(f(x)).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn class_of(x: &Row) -> String {
    x.r["class"]
        .as_str()
        .or_else(|| x.src["info"]["class"].as_str())
        .or(x.paper.class.as_deref())
        .unwrap_or("?")
        .to_string()
}

fn top_codes(r: &Value, n: usize) -> String {
    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(ds) = r["diagnostics"].as_array() {
        for d in ds {
            if let Some(c) = d[0].as_str() {
                *codes.entry(c.to_string()).or_default() += 1;
            }
        }
    }
    let mut top: Vec<(String, usize)> = codes.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top.iter()
        .take(n)
        .map(|(c, k)| format!("{c}×{k}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn write_set(md: &mut String, name: &str, rows: &[&Row], cache: &std::path::Path) -> Value {
    let a = aggregate(rows);
    let _ = writeln!(md, "\n## Set `{name}`\n");
    let _ = writeln!(
        md,
        "Manifest `tests/corpus-sets/{name}.toml`, cache `{}`.\n",
        cache.display()
    );
    // ---- composition
    let _ = writeln!(md, "### Composition\n");
    let _ = writeln!(md, "- documents: {}", a.docs);
    let _ = writeln!(
        md,
        "- sources: {}",
        count_by(rows, |x| x.paper.source.kind().to_string())
    );
    let _ = writeln!(md, "- classes: {}", count_by(rows, class_of));
    let _ = writeln!(
        md,
        "- licences: {}",
        count_by(rows, |x| x.paper.licence.clone())
    );
    let _ = writeln!(
        md,
        "- reference tools: {}",
        count_by(rows, |x| {
            let tools = if x.r["pdflatex"]["tools"].is_array() {
                x.r["pdflatex"]["tools"].clone()
            } else {
                // pre-corpus reference builds recorded only the bibliography tool
                json!(x.r["bib"]
                    .as_str()
                    .filter(|b| *b != "none")
                    .into_iter()
                    .collect::<Vec<_>>())
            };
            let t: Vec<String> = tools
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|t| t.as_str()?.split_whitespace().next().map(str::to_string))
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default();
            if t.is_empty() {
                "pdflatex only".into()
            } else {
                t.join("+")
            }
        })
    );
    let pages: Vec<u64> = rows
        .iter()
        .filter_map(|x| x.r["pages"]["ref"].as_u64())
        .collect();
    let _ = writeln!(
        md,
        "- reference pages: {} in total, {}–{} per document",
        a.pages_ref,
        pages.iter().min().copied().unwrap_or(0),
        pages.iter().max().copied().unwrap_or(0)
    );
    let skipped: Vec<String> = rows
        .iter()
        .filter(|x| x.r["status"] == "skipped")
        .map(|x| {
            format!(
                "`{}` ({})",
                x.paper.key(),
                x.r["reason"].as_str().unwrap_or("?")
            )
        })
        .collect();
    if !skipped.is_empty() {
        let _ = writeln!(md, "- skipped: {}", skipped.join("; "));
    }

    // ---- aggregates
    let _ = writeln!(md, "\n### Aggregates\n");
    let _ = writeln!(md, "- folio status: {}", fmt_status(&a.status));
    let _ = writeln!(md, "- compared (both PDFs): {}", a.compared);
    let invalid: Vec<String> = rows
        .iter()
        .filter(|x| ref_invalid(&x.r))
        .map(|x| format!("`{}`", x.paper.key()))
        .collect();
    if !invalid.is_empty() {
        let _ = writeln!(
            md,
            "- excluded from the metrics (reference has TeX errors, see \"References with TeX errors\"): {}",
            invalid.join(", ")
        );
    }
    let _ = writeln!(
        md,
        "- median word similarity: {} (two-column documents in column order: {})",
        opt(a.median_sim, 3),
        opt(a.median_sim_cols, 3)
    );
    let _ = writeln!(
        md,
        "- page count: equal {}, within ±1 {} (of {})",
        a.exact_pages, a.within1, a.compared
    );
    let _ = writeln!(
        md,
        "- paragraph line breaks equal to the reference's (of the matched paragraphs): {}",
        parbreak_cell(a.parbreak)
    );
    let (bf, br): (i64, i64) = rows.iter().fold((0, 0), |(f, r), x| {
        (
            f + x.r["blank_pages"]["folio"].as_i64().unwrap_or(0),
            r + x.r["blank_pages"]["ref"].as_i64().unwrap_or(0),
        )
    });
    let _ = writeln!(md, "- blank (textless) pages: folio {bf}, reference {br}");
    let _ = writeln!(
        md,
        "- speed (pdflatex ÷ folio, geomean over {} documents that compiled): {}× per pdflatex run, {}× per full reference build",
        a.timed,
        opt(a.speed, 1),
        opt(a.speed_build, 1)
    );
    let _ = writeln!(
        md,
        "- peak RSS (folio ÷ pdflatex run, geomean): {}",
        opt(a.rss, 2)
    );
    let _ = writeln!(
        md,
        "\n| flag | documents with no flagged page | pages flagged |\n|---|---|---|"
    );
    for k in vdiff::Kind::ALL {
        let (mut pass, mut n, mut pages, mut total) = (0, 0, 0, 0);
        for x in rows {
            let v = &x.r["vdiff"];
            if !v.is_object() || (k == vdiff::Kind::Links && v["links_checked"] != true) {
                continue;
            }
            n += 1;
            let f = v["totals"][k.name()].as_u64().unwrap_or(0);
            pass += usize::from(f == 0);
            pages += f;
            total += v["compared"].as_u64().unwrap_or(0);
        }
        let _ = writeln!(md, "| {} | {pass}/{n} | {pages}/{total} |", k.name());
    }

    // ---- crashes
    let _ = writeln!(md, "\n### Crashes, timeouts and missing PDFs\n");
    let crashes: Vec<&&Row> = rows.iter().filter(|x| is_crash(&x.r)).collect();
    if crashes.is_empty() {
        let _ = writeln!(md, "None.");
    }
    for x in &crashes {
        let key = x.paper.key();
        let main = super::read_json(&cache.join("ref").join(&key).join("meta.json"))
            .and_then(|m| m["main"].as_str().map(str::to_string))
            .unwrap_or_else(|| "?".into());
        let _ = writeln!(
            md,
            "- **{key}** ({}): status `{}`, exit {}{}; top diagnostics {}. Repro: `cargo xtask corpus {name} fetch {} && cd {}/src/{key} && <folio> --fallback=never {main}`",
            class_of(x),
            x.r["status"].as_str().unwrap_or("?"),
            x.r["exit"].as_str().unwrap_or("?"),
            x.r["panic"].as_str().map_or(String::new(), |m| format!(", `{m}`")),
            top_codes(&x.r, 4),
            x.paper.id,
            cache.display(),
        );
    }

    // ---- ranked gaps
    let mut gaps = Gaps::new();
    for x in rows {
        doc_gaps(&mut gaps, &x.paper.key(), &x.r);
    }
    let ranked = ranked(gaps);
    let _ = writeln!(md, "\n### Ranked gaps (by documents affected)\n");
    let _ = writeln!(
        md,
        "| # | kind | cause | docs | occurrences | e.g. |\n|---|---|---|---|---|---|"
    );
    for (i, ((kind, what), (ps, n))) in ranked.iter().take(40).enumerate() {
        let eg: Vec<&str> = ps.iter().take(3).map(String::as_str).collect();
        let _ = writeln!(
            md,
            "| {} | {kind} | {} | {} | {n} | {} |",
            i + 1,
            what.replace('|', "\\|"),
            ps.len(),
            eg.join(", ")
        );
    }

    // ---- worst documents
    let mut worst: Vec<(&&Row, f64)> = rows
        .iter()
        .map(|x| (x, badness(&x.r)))
        .filter(|x| x.1 >= 0.0)
        .collect();
    worst.sort_by(|a, b| b.1.total_cmp(&a.1));
    let _ = writeln!(
        md,
        "\n### Worst documents (side-by-sides: reference left, folio right)\n"
    );
    for (x, b) in worst.iter().take(WORST_PER_SET) {
        let key = x.paper.key();
        let mut g = Gaps::new();
        doc_gaps(&mut g, &key, &x.r);
        let causes: Vec<String> = ranked_by_occ(g)
            .into_iter()
            .filter(|((k, _), _)| k != "visual")
            .take(6)
            .map(|((_, w), n)| format!("{w} ×{n}"))
            .collect();
        let flags = x.r["vdiff"]["totals"]
            .as_object()
            .map(|t| {
                t.iter()
                    .filter(|(_, v)| v.as_u64().unwrap_or(0) > 0)
                    .map(|(k, v)| format!("{k} {v}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let _ = writeln!(
            md,
            "- **{key}** ({}{}): badness {b:.2}; similarity {}; pages folio {} / ref {}; blank pages folio {} / ref {}; flagged pages: {} of {} ({}); folio {} s / {} MB vs pdflatex {} s / {} MB.\n  - causes: {}\n  - side-by-sides: {}",
            class_of(x),
            x.paper.venue.as_deref().map_or(String::new(), |v| format!(", {v}")),
            sim(&x.r),
            x.r["pages"]["folio"],
            x.r["pages"]["ref"],
            x.r["blank_pages"]["folio"],
            x.r["blank_pages"]["ref"],
            x.r["vdiff"]["pages"].as_array().map_or(0, Vec::len),
            x.r["vdiff"]["compared"],
            if flags.is_empty() { "none".into() } else { flags },
            secs(&x.r["folio"]["secs"]),
            mb(&x.r["folio"]["rss_kb"]),
            secs(&x.r["pdflatex"]["run_secs"]),
            mb(&x.r["pdflatex"]["run_rss_kb"]),
            if causes.is_empty() { "-".into() } else { causes.join("; ") },
            if x.sbs.is_empty() { "none".into() } else { x.sbs.join(", ") }
        );
    }

    write_divergence(md, rows);

    // ---- per-document table
    let _ = writeln!(md, "\n### Documents\n");
    let _ = writeln!(
        md,
        "| doc | source | class | licence | status | pages ref/folio | blank f/r | similarity | par. breaks | first divergence | G S C H L (pages) | folio s / MB | pdflatex run s / MB | build s (runs) | top warnings |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"
    );
    for x in rows {
        let r = &x.r;
        let mut status = match r["status"].as_str() {
            Some("skipped") => format!("skipped: {}", r["reason"].as_str().unwrap_or("?")),
            Some(s) => s.to_string(),
            None => "?".into(),
        };
        if let Some((n, _)) = reflog::of_result(r) {
            let _ = write!(status, " (reference: {n} TeX errors, excluded)");
        }
        let _ = writeln!(
            md,
            "| {} | {} {} | {} | {} | {status} | {}/{} | {}/{} | {} | {} | {} | {} | {} / {} | {} / {} | {} ({}) | {} |",
            x.paper.key(),
            x.paper.source.kind(),
            x.paper.source.pin(),
            class_of(x),
            x.paper.licence,
            r["pages"]["ref"],
            r["pages"]["folio"],
            r["blank_pages"]["folio"],
            r["blank_pages"]["ref"],
            sim(r),
            {
                let n = |k: &str| r["parbreak"][k].as_u64().unwrap_or(0);
                let (m, a) = (n("matched"), n("agree"));
                if m == 0 {
                    "-".to_string()
                } else {
                    format!("{:.0}%", 100.0 * a as f64 / m as f64)
                }
            },
            divergence_cell(r),
            r["vdiff_cell"].as_str().unwrap_or("-"),
            secs(&r["folio"]["secs"]),
            mb(&r["folio"]["rss_kb"]),
            secs(&r["pdflatex"]["run_secs"]),
            mb(&r["pdflatex"]["run_rss_kb"]),
            secs(&r["pdflatex"]["build_secs"]),
            r["pdflatex"]["runs"],
            top_codes(r, 4)
        );
    }
    json!({
        "set": name,
        "docs": a.docs, "status": a.status, "compared": a.compared,
        "median_similarity": a.median_sim, "median_similarity_cols": a.median_sim_cols, "pages_equal": a.exact_pages, "pages_within1": a.within1,
        "parbreak": { "paragraphs": a.parbreak.0, "matched": a.parbreak.1, "agree": a.parbreak.2 },
        "speed_run_geomean": a.speed, "speed_build_geomean": a.speed_build, "rss_ratio_geomean": a.rss,
        "ranked_gaps": ranked.iter().map(|((k, w), (ps, n))| json!({"kind": k, "cause": w, "docs": ps.len(), "occurrences": n, "ids": ps})).collect::<Vec<_>>(),
    })
}

/// The first-divergence cell of a result: `p<ref page> <kind>`, `none`, or `-`.
fn divergence_cell(r: &Value) -> String {
    let d = &r["first_divergence"];
    if ref_invalid(r) || !d.is_object() {
        return "-".into();
    }
    if d["kind"] == "none" {
        return "none".into();
    }
    let mut s = format!("p{} {}", d["ref_page"], d["kind"].as_str().unwrap_or("?"));
    if let Some(p) = pattern_short(&d["pattern"]) {
        let _ = write!(s, ", {p}");
    }
    s
}

/// Short form of a `diverge::Pattern` JSON value.
fn pattern_short(p: &Value) -> Option<String> {
    match p["kind"].as_str()? {
        "jump" => Some(format!(
            "jump p{} {:+.1}",
            p["page"],
            p["by"].as_f64().unwrap_or(0.0)
        )),
        "creep" => Some(format!("creep {:+.1}", p["by"].as_f64().unwrap_or(0.0))),
        _ => None,
    }
}

/// The documents ranked by their first divergence (earliest reference page first):
/// where folio first departs from the reference, the line texts and their source.
pub fn divergence_ranking<'a>(rows: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let mut v: Vec<&Value> = rows
        .filter(|r| !ref_invalid(r) && r["first_divergence"]["ref_page"].is_u64())
        .collect();
    v.sort_by_key(|r| {
        (
            r["first_divergence"]["ref_page"]
                .as_u64()
                .unwrap_or(u64::MAX),
            r["id"].as_str().unwrap_or("").to_string(),
        )
    });
    v
}

fn write_divergence(md: &mut String, rows: &[&Row]) {
    let _ = writeln!(md, "\n### First divergence (by page)\n");
    let _ = writeln!(
        md,
        "Where folio first departs from the reference (`xtask/src/conform/diverge.rs`): the first page whose \
         first/last words land on another folio page (persistently), and on it the first line that is not on the \
         folio page (`moved`) or more than a line off (`baseline`, folio − reference). Source: the file:line \
         with the longest run of the reference line's words. Drift: `jump` = a cause on that page, `creep` = \
         spacing.\n"
    );
    let ranked = divergence_ranking(rows.iter().map(|x| &x.r));
    let none: Vec<String> = rows
        .iter()
        .filter(|x| !ref_invalid(&x.r) && x.r["first_divergence"]["kind"] == "none")
        .map(|x| format!("`{}`", x.paper.key()))
        .collect();
    if ranked.is_empty() {
        let _ = writeln!(md, "No document diverges.");
    } else {
        let _ = writeln!(
            md,
            "| doc | ref p → folio p | kind | page drift | drift pattern | reference line | folio line | source |\n|---|---|---|---|---|---|---|---|"
        );
    }
    let cell = |v: &Value| {
        v.as_str().map_or("-".into(), |t| {
            let t: String = t.chars().take(70).collect();
            format!("`{}`", t.replace('|', "\\|").replace('`', "'"))
        })
    };
    for r in &ranked {
        let d = &r["first_divergence"];
        let _ = writeln!(
            md,
            "| {} | {} → {} | {}{} | {} | {} | {} | {} | {} |",
            r["id"].as_str().unwrap_or("?"),
            d["ref_page"],
            d["folio_page"],
            d["kind"].as_str().unwrap_or("?"),
            d["dy"]
                .as_f64()
                .map_or(String::new(), |y| format!(" {y:+.0}pt")),
            d["drift_page"].as_u64().map_or("-".into(), |p| format!(
                "{:+} from p{p}",
                d["drift"].as_i64().unwrap_or(0)
            )),
            d["pattern_text"].as_str().unwrap_or("-"),
            cell(&d["ref_line"]),
            cell(&d["folio_line"]),
            d["source"].as_str().unwrap_or("-"),
        );
    }
    if !none.is_empty() {
        let _ = writeln!(md, "\nNo divergence: {}.", none.join(", "));
    }
}

fn ranked_by_occ(g: Gaps) -> Vec<(GapKey, usize)> {
    let mut v: Vec<(GapKey, usize)> = g.into_iter().map(|(k, (_, n))| (k, n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// The long-document scaling section: folio and pdflatex time and RSS against pages.
fn write_scaling(md: &mut String, rows: &[Row]) -> Value {
    let mut long: Vec<&Row> = rows
        .iter()
        .filter(|x| {
            compiled(&x.r)
                && (x.r["pages"]["ref"].as_u64().unwrap_or(0) >= LONG_PAGES || x.set == "books")
        })
        .collect();
    long.sort_by_key(|x| x.r["pages"]["ref"].as_u64().unwrap_or(0));
    let _ = writeln!(md, "\n## Long-document scaling\n");
    let _ = writeln!(
        md,
        "Every compiled document of the `books` set and every other document of at least {LONG_PAGES} reference pages. \
         Times are one folio compile (`--fallback=never`, a single invocation) against one steady-state pdflatex run \
         in the finished reference directory (the full reference build needs several runs plus the tools). \
         Peak RSS is `/usr/bin/time %M`. Wall times are single measurements on a shared machine \
         (other jobs may run): read them as indicative, the RSS figures are stable.\n"
    );
    let _ = writeln!(
        md,
        "| doc | set | pages ref/folio | folio s | folio MB | folio ms/page | pdflatex s/run | pdflatex MB | pdflatex ms/page | speed× | RSS ratio |\n|---|---|---|---|---|---|---|---|---|---|---|"
    );
    let mut fpts = Vec::new();
    let mut ppts = Vec::new();
    let mut ftime = Vec::new();
    let mut ptime = Vec::new();
    for x in &long {
        let r = &x.r;
        let rp = r["pages"]["ref"].as_f64().unwrap_or(0.0);
        let fp = r["pages"]["folio"].as_f64().unwrap_or(0.0);
        let (fs, fk) = (r["folio"]["secs"].as_f64(), r["folio"]["rss_kb"].as_f64());
        let (ps, pk) = (
            r["pdflatex"]["run_secs"].as_f64(),
            r["pdflatex"]["run_rss_kb"].as_f64(),
        );
        // A document folio typesets only partly (under half the pages) says nothing about
        // scaling: it stays in the table, out of the fits.
        let degraded = fp < 0.5 * rp;
        if !degraded {
            if let Some(k) = fk {
                fpts.push((fp, k / 1024.0));
            }
            if let Some(s) = fs {
                ftime.push((fp, s));
            }
        }
        if let Some(k) = pk {
            ppts.push((rp, k / 1024.0));
        }
        if let Some(s) = ps {
            ptime.push((rp, s));
        }
        let per = |s: Option<f64>, p: f64| s.filter(|_| p > 0.0).map(|s| s * 1000.0 / p);
        let _ = writeln!(
            md,
            "| {}{} | {} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} |",
            x.paper.key(),
            if degraded {
                " (degraded, not fitted)"
            } else {
                ""
            },
            x.set,
            r["pages"]["ref"],
            r["pages"]["folio"],
            opt(fs, 2),
            mb(&r["folio"]["rss_kb"]),
            opt(per(fs, fp), 1),
            opt(ps, 2),
            mb(&r["pdflatex"]["run_rss_kb"]),
            opt(per(ps, rp), 1),
            opt(fs.zip(ps).map(|(f, p)| p / f), 1),
            opt(fk.zip(pk).map(|(f, p)| f / p), 2),
        );
    }
    let fit = |name: &str, unit: &str, pts: &[(f64, f64)], md: &mut String| -> Value {
        if let Some((a, b, r2)) = linfit(pts) {
            let _ = writeln!(
                md,
                "- {name}: {a:.1} {unit} + {:.3} {unit} per 100 pages (R² {r2:.2}, {} documents)",
                b * 100.0,
                pts.len()
            );
            json!({"intercept": a, "per_page": b, "r2": r2, "n": pts.len()})
        } else {
            let _ = writeln!(md, "- {name}: not enough documents for a fit");
            Value::Null
        }
    };
    let _ = writeln!(
        md,
        "\nLeast-squares fits against the page count (folio: its own page count; documents it typesets only partly are left out):\n"
    );
    let v = json!({
        "folio_rss_mb": fit("folio peak RSS", "MB", &fpts, md),
        "pdflatex_rss_mb": fit("pdflatex peak RSS", "MB", &ppts, md),
        "folio_secs": fit("folio time", "s", &ftime, md),
        "pdflatex_secs": fit("pdflatex time per run", "s", &ptime, md),
        "docs": long.iter().map(|x| x.paper.key()).collect::<Vec<_>>(),
    });
    // outliers: more than twice the fitted RSS
    if let Some((a, b, _)) = linfit(&fpts) {
        let out: Vec<String> = long
            .iter()
            .filter_map(|x| {
                let p = x.r["pages"]["folio"].as_f64()?;
                let m = x.r["folio"]["rss_kb"].as_f64()? / 1024.0;
                let pred = a + b * p;
                (pred > 0.0 && m > 2.0 * pred)
                    .then(|| format!("{} ({m:.0} MB, fit {pred:.0})", x.paper.key()))
            })
            .collect();
        let _ = writeln!(
            md,
            "- folio RSS outliers (> 2× the fit): {}",
            if out.is_empty() {
                "none".into()
            } else {
                out.join(", ")
            }
        );
    }
    v
}

/// Results written before these fields existed get them now: the reference's TeX
/// errors (from its meta or log) and the first divergence (from the two PDFs).
fn enrich(r: &mut Value, cache: &std::path::Path, key: &str) {
    let rdir = cache.join("ref").join(key);
    if r.get("ref_errors").is_none() {
        if let Some(m) = super::read_json(&rdir.join("meta.json")) {
            r["ref_errors"] = reflog::result_value(reflog::ref_errors(&rdir, &m).as_ref());
        }
    }
    let current =
        r["first_divergence"]["version"].as_u64() == Some(crate::conform::diverge::VERSION);
    if !current && r["similarity"].is_number() && !ref_invalid(r) {
        let rpdf = rdir.join("ex/ref.pdf");
        let cpdf = cache.join("run").join(key).join("ex/folio.pdf");
        if rpdf.is_file() && cpdf.is_file() {
            r["first_divergence"] =
                super::divergence_of_pdfs(&rpdf, &cpdf, Some(&cache.join("src").join(key)));
        }
    }
    if !r["parbreak"].is_object() && r["similarity"].is_number() && !ref_invalid(r) {
        let rpdf = rdir.join("ex/ref.pdf");
        let cpdf = cache.join("run").join(key).join("ex/folio.pdf");
        if rpdf.is_file() && cpdf.is_file() {
            r["parbreak"] = super::parbreak_of_pdfs(&rpdf, &cpdf);
        }
    }
}

fn write_invalid_refs(md: &mut String, rows: &[Row]) {
    let bad: Vec<&Row> = rows.iter().filter(|x| ref_invalid(&x.r)).collect();
    let _ = writeln!(md, "\n## References with TeX errors\n");
    if bad.is_empty() {
        let _ = writeln!(md, "None: every reference log is free of `!` errors.");
        return;
    }
    let _ = writeln!(
        md,
        "A reference whose pdflatex log has errors shows TeX's error recovery, not the document: these \
         documents are left out of every comparison metric above and below. Fix the reference build (or the \
         manifest) to bring them back.\n"
    );
    let _ = writeln!(
        md,
        "| set | doc | errors | first error | at |\n|---|---|---|---|---|"
    );
    for x in bad {
        let Some((n, first)) = reflog::of_result(&x.r) else {
            continue;
        };
        let (msg, at) = first.map_or(("?".into(), "-".into()), |e| {
            let at = match (&e.file, e.line) {
                (Some(f), Some(l)) => format!("{f}:{l}"),
                (None, Some(l)) => format!("l.{l}"),
                _ => "-".into(),
            };
            (e.msg, at)
        });
        let _ = writeln!(
            md,
            "| {} | {} | {n} | `{}` | {at} |",
            x.set,
            x.paper.key(),
            msg.replace('|', "\\|").replace('`', "'")
        );
    }
}

pub fn write(sets: &[Set]) -> Result<()> {
    let out_dir = util::root().join("target/corpus");
    let sbs_root = out_dir.join("sbs");
    let _ = std::fs::remove_dir_all(&sbs_root);
    std::fs::create_dir_all(&sbs_root).map_err(|e| e.to_string())?;

    let mut rows: Vec<Row> = Vec::new();
    for s in sets {
        for p in &s.papers {
            let key = p.key();
            let r = super::read_json(&s.cache.join("run").join(&key).join("result.json"))
                .or_else(|| {
                    let m = super::read_json(&s.cache.join("ref").join(&key).join("meta.json"))?;
                    Some(json!({ "id": key, "status": if m["status"] == "skipped" { "skipped" } else { "not run" }, "reason": m["reason"], "ref_status": m["status"], "pages": {"ref": m["pages"]} }))
                })
                .unwrap_or_else(|| json!({ "id": key, "status": "not fetched" }));
            let mut r = r;
            enrich(&mut r, &s.cache, &key);
            let src = super::read_json(&s.cache.join("src").join(&key).join(".folio-source.json"))
                .unwrap_or(Value::Null);
            // side-by-sides written by `run`
            let mut sbs = Vec::new();
            let from = s.cache.join("run").join(&key).join("sbs");
            for f in util::walk(&from, &|p| p.extension().is_some_and(|e| e == "png")) {
                let dst_dir = sbs_root.join(&s.name);
                let _ = std::fs::create_dir_all(&dst_dir);
                let name = format!(
                    "{key}-{}",
                    f.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
                let dst = dst_dir.join(&name);
                if std::fs::copy(&f, &dst).is_ok() {
                    sbs.push(util::rel(&dst));
                }
            }
            rows.push(Row {
                set: s.name.clone(),
                paper: p.clone(),
                r,
                src,
                sbs,
            });
        }
    }

    let mut md = String::new();
    let _ = writeln!(md, "# folio on the real-document corpus\n");
    let _ = writeln!(
        md,
        "Generated by `cargo xtask corpus all report` on {} from the set caches (sources are not in the repo). \
         folio is `target/release/folio --fallback=never`; the reference is TeX Live pdflatex \
         (+ bibtex/biber, makeindex, makeglossaries; reruns until the labels settle). Visual flags are \
         informational (see `xtask/src/conform/vdiff.rs`): G = GAP (vertical spacing), S = SHIFT (horizontal), \
         C = COLOR, H = SHAPE (ink), L = LINKS. Similarity `≤x` is an upper bound (the exact word diff was beyond the edit budget).\n",
        util::iso8601(util::unix_now()),
    );
    let _ = writeln!(md, "## Overview\n");
    let _ = writeln!(
        md,
        "| set | docs | compared | folio status | median similarity (columns) | pages equal / ±1 | ref pages | speed× (run / build) | RSS ratio |\n|---|---|---|---|---|---|---|---|---|"
    );
    let mut per_set = Vec::new();
    let names: Vec<String> = sets.iter().map(|s| s.name.clone()).collect();
    let all_refs: Vec<&Row> = rows.iter().collect();
    for n in names
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("all"))
    {
        let rs: Vec<&Row> = all_refs
            .iter()
            .copied()
            .filter(|x| n == "all" || x.set == n)
            .collect();
        let a = aggregate(&rs);
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} ({}) | {} / {} | {} | {} / {} | {} |",
            if n == "all" {
                "**all**".to_string()
            } else {
                format!("`{n}`")
            },
            a.docs,
            a.compared,
            fmt_status(&a.status),
            opt(a.median_sim, 3),
            opt(a.median_sim_cols, 3),
            a.exact_pages,
            a.within1,
            a.pages_ref,
            opt(a.speed, 1),
            opt(a.speed_build, 1),
            opt(a.rss, 2)
        );
    }

    write_invalid_refs(&mut md, &rows);

    // gaps across sets
    let mut by_set: BTreeMap<GapKey, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    let mut gaps = Gaps::new();
    for x in &rows {
        let mut g = Gaps::new();
        doc_gaps(&mut g, &x.paper.key(), &x.r);
        for (k, (ids, n)) in g {
            let e = gaps.entry(k.clone()).or_default();
            e.0.insert(format!("{}/{}", x.set, x.paper.key()));
            e.1 += n;
            by_set
                .entry(k)
                .or_default()
                .entry(x.set.clone())
                .or_default()
                .extend(ids);
        }
    }
    let ranked_all = ranked(gaps);
    let _ = writeln!(md, "\n## Ranked gaps across sets (by documents affected)\n");
    let _ = writeln!(
        md,
        "| # | kind | cause | docs | {} | occurrences |\n|---|---|---|---|{}---|",
        names.join(" | "),
        "---|".repeat(names.len())
    );
    for (i, (k, (ps, n))) in ranked_all.iter().take(40).enumerate() {
        let cols: Vec<String> = names
            .iter()
            .map(|s| {
                by_set
                    .get(k)
                    .and_then(|m| m.get(s))
                    .map_or(0, BTreeSet::len)
                    .to_string()
            })
            .collect();
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {n} |",
            i + 1,
            k.0,
            k.1.replace('|', "\\|"),
            ps.len(),
            cols.join(" | ")
        );
    }

    let scaling = write_scaling(&mut md, &rows);

    for s in sets {
        let rs: Vec<&Row> = rows.iter().filter(|x| x.set == s.name).collect();
        per_set.push(write_set(&mut md, &s.name, &rs, &s.cache));
    }

    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let md_path = out_dir.join("report.md");
    std::fs::write(&md_path, &md).map_err(|e| e.to_string())?;
    let results = json!({
        "ts": util::iso8601(util::unix_now()),
        "sets": per_set,
        "scaling": scaling,
        "docs": rows.iter().map(|x| json!({
            "set": x.set, "id": x.paper.key(), "source": x.paper.source.kind(), "pin": x.paper.source.pin(),
            "licence": x.paper.licence, "category": x.paper.category, "venue": x.paper.venue,
            "tags": x.paper.tags, "scan": x.src, "result": x.r, "sbs": x.sbs,
        })).collect::<Vec<_>>(),
        "ranked_gaps": ranked_all.iter().map(|((k, w), (ps, n))| json!({"kind": k, "cause": w, "docs": ps.len(), "occurrences": n, "ids": ps})).collect::<Vec<_>>(),
    });
    super::write_json(&out_dir.join("results.json"), &results)?;
    println!("report: {}", util::rel(&md_path));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_keys_group_by_name() {
        let k = |c, m| gap_key(c, m).map(|x| x.1);
        assert_eq!(
            k("W0003", "unknown package `fooxyz`").as_deref(),
            Some("unknown package `fooxyz`")
        );
        assert_eq!(
            k(
                "W0301",
                "`tikzpicture` is not supported yet (SPEC §9.1 phase 3); it is left out"
            )
            .as_deref(),
            Some("`tikzpicture` not supported (W0301)")
        );
        assert_eq!(
            k(
                "W0301",
                "cannot evaluate the length `2\\lineskip`; using 0pt"
            )
            .as_deref(),
            Some("cannot evaluate the length `…` (W0301)")
        );
        assert_eq!(
            k("W0113", "25 more constructs in package `ifoddpage` are outside the class-author subset; skipped").as_deref(),
            Some("package `ifoddpage` code outside the class-author subset (W0113)")
        );
        assert_eq!(
            gap_key("W0102", "`\\expandafter` is not supported (\\expandafter)")
                .map(|x| x.0)
                .as_deref(),
            Some("fallback")
        );
        assert!(gap_key("W0304", "undefined reference `x`").is_none());
        assert!(gap_key("W0309", "overfull box").is_none());
    }

    #[test]
    fn median_badness_and_fit() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![1.0, 2.0]), Some(1.5));
        assert_eq!(median(vec![]), None);
        assert!(badness(&json!({"status": "crash"})) < 0.0);
        let ok = json!({"status": "ok", "ref_status": "ok", "similarity": 1.0, "pages": {"ref": 4, "folio": 4}, "vdiff": {"compared": 4, "pages": []}});
        assert!(badness(&ok).abs() < 1e-9);
        let (a, b, r2) = linfit(&[(1.0, 3.0), (2.0, 5.0), (3.0, 7.0)]).expect("fit");
        assert!((a - 1.0).abs() < 1e-9 && (b - 2.0).abs() < 1e-9 && (r2 - 1.0).abs() < 1e-9);
        assert!(linfit(&[(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]).is_none());
    }
}
