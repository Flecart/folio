//! `cargo xtask conform`: the SPEC §9.2 conformance suite.
//!
//! For every `tests/corpus/*.tex` the oracle (TeX Live's `pdflatex`, or `pdftex` for
//! plain-TeX documents) and the candidate (`target/release/folio`) are run in separate work
//! dirs; their PDFs are reduced with `pdftotext` and `mutool draw`, and the five checks
//! in [`metrics`] grade the document A/B/C/F. Design notes: tests/conformance/README.md.

pub(crate) mod diverge;
pub(crate) mod metrics;
pub(crate) mod parbreak;
pub(crate) mod perf;
pub(crate) mod vdiff;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::{self, Exit, Fnv, Result};

/// Bump when the cached oracle artefacts change shape or the extraction changes.
const CACHE_VERSION: &str = "conform-cache-v3";
const DPI: u32 = 72;
/// SPEC §9.2: per-page line counts within ±1.
const LINE_TOLERANCE: usize = 1;
/// Text ratios below this are reported as "<floor" instead of computed exactly.
const TEXT_FLOOR: f64 = 0.80;

// ------------------------------------------------------------------- configuration

#[derive(Debug, Clone)]
struct Options {
    filters: Vec<String>,
    oracle: Option<PathBuf>,
    cand: PathBuf,
    build: bool,
    jobs: usize,
    stress: bool,
    visual: bool,
    text_threshold: f64,
    ssim_threshold: f64,
    timeout: Duration,
    refresh_oracle: bool,
    record: Option<bool>,
    /// Allow recording from a dirty tree; the history line gets `"dirty": true`.
    allow_dirty: bool,
    deny_regressions: bool,
    /// Run the oracle as the candidate too: validates the harness (expect all A).
    self_test: bool,
    /// Speed/memory runs per engine per doc (0 = no perf phase).
    perf_runs: usize,
    /// Only the perf phase: no quality checks, no grades.
    perf_only: bool,
    verbose: bool,
    /// `--visual`: print the per-page visual-difference flags ([`vdiff`]).
    print_flags: bool,
    /// `--sbs DIR`: write side-by-side PNGs of flagged pages there.
    sbs: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Options> {
    let root = util::root();
    let mut o = Options {
        filters: Vec::new(),
        oracle: None,
        cand: root.join("target/release/folio"),
        build: true,
        jobs: std::thread::available_parallelism().map_or(4, |n| n.get().min(8)),
        stress: true,
        visual: true,
        text_threshold: 0.98,
        ssim_threshold: 0.95,
        timeout: Duration::from_secs(300),
        refresh_oracle: false,
        record: None,
        allow_dirty: false,
        deny_regressions: false,
        self_test: false,
        perf_runs: 3,
        perf_only: false,
        verbose: false,
        print_flags: false,
        sbs: None,
    };
    let mut it = args.iter();
    let val = |name: &str, it: &mut std::slice::Iter<String>| -> Result<String> {
        it.next()
            .cloned()
            .ok_or_else(|| format!("{name} needs a value"))
    };
    let num = |s: String| s.parse::<f64>().map_err(|_| format!("bad number `{s}`"));
    while let Some(a) = it.next() {
        match a.as_str() {
            "--oracle" => o.oracle = Some(PathBuf::from(val(a, &mut it)?)),
            "--cand" => o.cand = PathBuf::from(val(a, &mut it)?),
            "--no-build" => o.build = false,
            "-j" | "--jobs" => {
                o.jobs = val(a, &mut it)?.parse().map_err(|_| "bad -j value")?;
                o.jobs = o.jobs.max(1);
            }
            "--no-stress" => o.stress = false,
            "--no-visual" => o.visual = false,
            "--text-threshold" => o.text_threshold = num(val(a, &mut it)?)?,
            "--ssim" => o.ssim_threshold = num(val(a, &mut it)?)?,
            "--timeout" => o.timeout = Duration::from_secs_f64(num(val(a, &mut it)?)?),
            "--refresh-oracle" => o.refresh_oracle = true,
            "--record" => o.record = Some(true),
            "--no-record" => o.record = Some(false),
            "--allow-dirty" => o.allow_dirty = true,
            "--deny-regressions" => o.deny_regressions = true,
            "--self-test" => o.self_test = true,
            "--perf-runs" => {
                o.perf_runs = val(a, &mut it)?
                    .parse()
                    .map_err(|_| "bad --perf-runs value")?;
            }
            "--perf-only" => o.perf_only = true,
            "-v" | "--verbose" => o.verbose = true,
            "--visual" => o.print_flags = true,
            "--sbs" => o.sbs = Some(PathBuf::from(val(a, &mut it)?)),
            s if s.starts_with('-') => return Err(format!("conform: unknown option `{s}`")),
            s => o.filters.push(s.to_string()),
        }
    }
    if o.perf_only && o.perf_runs == 0 {
        return Err("--perf-only needs --perf-runs ≥ 1".into());
    }
    if o.cand.is_relative() {
        o.cand = root.join(&o.cand);
    }
    if let Some(d) = &o.sbs {
        if d.is_relative() {
            o.sbs = Some(std::env::current_dir().map_or_else(|_| d.clone(), |c| c.join(d)));
        }
    }
    if !o.visual && (o.print_flags || o.sbs.is_some()) {
        return Err("--visual/--sbs need the page renders (drop --no-visual)".into());
    }
    Ok(o)
}

/// The `%! key=value ...` header on the first line of a corpus document
/// (`%! fmt=pdftex runs=3 bib=bibtex expect_fail=1`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocCfg {
    fmt: String,
    runs: u32,
    bib: Option<String>,
    index: Option<String>,
    expect_fail: bool,
    stress: bool,
}

fn parse_header(src: &str) -> DocCfg {
    let mut c = DocCfg {
        fmt: "pdflatex".into(),
        runs: 1,
        bib: None,
        index: None,
        expect_fail: false,
        stress: false,
    };
    if let Some(h) = src.lines().next().and_then(|l| l.strip_prefix("%!")) {
        for kv in h.split_whitespace() {
            let (k, v) = kv.split_once('=').unwrap_or((kv, "1"));
            let flag = !matches!(v, "0" | "");
            match k {
                "fmt" => c.fmt = v.into(),
                "runs" => c.runs = v.parse().unwrap_or(1).max(1),
                "bib" => c.bib = Some(v.into()),
                "index" => c.index = Some(v.into()),
                "expect_fail" => c.expect_fail = flag,
                "stress" => c.stress = flag,
                _ => {}
            }
        }
    }
    c
}

#[derive(Debug, Clone)]
struct Doc {
    name: String,
    path: PathBuf,
    cfg: DocCfg,
}

fn list_docs(corpus: &Path, o: &Options) -> Result<Vec<Doc>> {
    let mut docs = Vec::new();
    let rd = std::fs::read_dir(corpus).map_err(|e| format!("{}: {e}", corpus.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "tex") {
            let name = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let src = std::fs::read(&p).map_err(|e| e.to_string())?;
            let cfg = parse_header(&String::from_utf8_lossy(&src));
            docs.push(Doc { name, path: p, cfg });
        }
    }
    docs.sort_by(|a, b| a.name.cmp(&b.name));
    if !o.filters.is_empty() {
        let sel: Vec<Doc> = docs
            .iter()
            .filter(|d| {
                o.filters
                    .iter()
                    .any(|f| d.name.starts_with(f.trim_end_matches(".tex")))
            })
            .cloned()
            .collect();
        if sel.is_empty() {
            return Err(format!("no corpus document matches {:?}", o.filters));
        }
        return Ok(sel);
    }
    if !o.stress {
        docs.retain(|d| !d.cfg.stress);
    }
    Ok(docs)
}

// ------------------------------------------------------------------------- engines

/// The oracle: TeX Live's `pdflatex` (`pdftex` for `fmt=pdftex` documents), from the
/// directory of an explicit `--oracle` binary or else the system (ADR-0011).
#[derive(Debug, Clone)]
struct Oracle {
    /// The directory holding `pdflatex` and `pdftex`; `None`: the system's.
    dir: Option<PathBuf>,
}

impl Oracle {
    fn resolve(explicit: Option<&Path>) -> Result<Oracle> {
        if let Some(p) = explicit {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !(name.starts_with("pdflatex") || name.starts_with("pdftex")) {
                return Err(format!(
                    "--oracle must be a TeX Live `pdflatex` (or `pdftex`), not `{name}`"
                ));
            }
            return Ok(Oracle {
                dir: p.parent().map(Path::to_path_buf),
            });
        }
        if util::which("pdflatex").is_some() || Path::new("/usr/bin/pdflatex").is_file() {
            return Ok(Oracle { dir: None });
        }
        Err("no oracle: install TeX Live (pdflatex)".into())
    }

    fn bin(&self, name: &str) -> PathBuf {
        match &self.dir {
            Some(d) => d.join(name),
            None => texlive_bin(name),
        }
    }

    fn describe(&self) -> String {
        format!("{} (pdftex for fmt=pdftex)", self.bin("pdflatex").display())
    }

    /// The engine's version line (`pdfTeX 3.141592653-2.6-1.40.25 (TeX Live 2023/Debian)`).
    fn version(&self) -> String {
        util::capture(Command::new(self.bin("pdftex")).arg("--version"))
            .and_then(|s| s.lines().next().map(str::to_string))
            .unwrap_or_default()
    }

    /// Identity for the cache key: path, size and mtime of the binary.
    fn identity(&self) -> String {
        let bin = self.bin("pdflatex");
        let meta = std::fs::metadata(&bin).ok();
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        format!("{}:{}:{mtime}", bin.display(), meta.map_or(0, |m| m.len()))
    }

    fn command(&self, cfg: &DocCfg) -> Command {
        let mut cmd = Command::new(self.bin(if cfg.fmt == "pdftex" {
            "pdftex"
        } else {
            "pdflatex"
        }));
        cmd.arg(format!("-fmt={}", cfg.fmt))
            .arg(format!("-progname={}", cfg.fmt))
            .arg("-interaction=nonstopmode");
        cmd
    }
}

/// The real TeX Live engine: `/usr/bin/<name>` if present, else `<name>` from `PATH`.
fn texlive_bin(name: &str) -> PathBuf {
    let sys = Path::new("/usr/bin").join(name);
    if sys.is_file() {
        sys
    } else {
        util::which(name).unwrap_or_else(|| PathBuf::from(name))
    }
}

/// Deterministic environment for every engine run.
pub(crate) fn det_env(cmd: &mut Command, wd: &Path) {
    cmd.current_dir(wd)
        .env("SOURCE_DATE_EPOCH", "0")
        .env("FORCE_SOURCE_DATE", "1")
        .env("TZ", "UTC")
        .env("LC_ALL", "C.UTF-8")
        .env("LANG", "C.UTF-8");
    for k in [
        "TEXINPUTS",
        "BIBINPUTS",
        "BSTINPUTS",
        "TEXMFOUTPUT",
        "openout_any",
    ] {
        cmd.env_remove(k);
    }
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dst = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &dst)?;
        } else {
            std::fs::copy(e.path(), dst)?;
        }
    }
    Ok(())
}

fn prepare_workdir(wd: &Path, doc: &Doc, corpus: &Path) -> Result<()> {
    if wd.exists() {
        std::fs::remove_dir_all(wd).map_err(|e| format!("{}: {e}", wd.display()))?;
    }
    std::fs::create_dir_all(wd).map_err(|e| e.to_string())?;
    std::fs::copy(&doc.path, wd.join(format!("{}.tex", doc.name))).map_err(|e| e.to_string())?;
    let fixtures = corpus.join("fixtures");
    if fixtures.is_dir() {
        copy_dir(&fixtures, &wd.join("fixtures")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Run the oracle's full build (runs + bibtex/biber/makeindex after the first run).
/// Returns the last engine run's exit, the build's wall time and its peak RSS (KiB, max
/// over every process of the build).
fn run_oracle(
    oracle: &Oracle,
    doc: &Doc,
    wd: &Path,
    timeout: Duration,
    meter: &perf::Meter,
) -> (Exit, f64, Option<u64>) {
    let t = Instant::now();
    let mut peak: Option<u64> = None;
    let tex = format!("{}.tex", doc.name);
    let mut exit = Exit::SpawnError("not run".into());
    for i in 0..doc.cfg.runs {
        let mut cmd = oracle.command(&doc.cfg);
        cmd.arg(&tex);
        det_env(&mut cmd, wd);
        let (e, _, rss) = meter.run(
            &mut cmd,
            &wd.join(format!("oracle-run{}.out", i + 1)),
            timeout,
        );
        exit = e;
        peak = peak.max(rss);
        if matches!(exit, Exit::Timeout | Exit::SpawnError(_)) {
            break;
        }
        if i == 0 && doc.cfg.runs > 1 {
            let mut aux: Vec<(Vec<&str>, String)> = Vec::new();
            match doc.cfg.bib.as_deref() {
                Some("bibtex") => aux.push((vec!["bibtex", &doc.name], ".aux".into())),
                Some("biber") => aux.push((vec!["biber", "--quiet", &doc.name], ".bcf".into())),
                _ => {}
            }
            if doc.cfg.index.as_deref() == Some("makeindex") {
                aux.push((vec!["makeindex", "-q", &doc.name], ".idx".into()));
            }
            for (argv, needs) in aux {
                if wd.join(format!("{}{needs}", doc.name)).exists() {
                    let mut cmd = Command::new(argv[0]);
                    cmd.args(&argv[1..]);
                    det_env(&mut cmd, wd);
                    let (_, _, rss) =
                        meter.run(&mut cmd, &wd.join(format!("{}.out", argv[0])), timeout);
                    peak = peak.max(rss);
                }
            }
        }
    }
    (exit, t.elapsed().as_secs_f64(), peak)
}

/// Diagnostics counted from the candidate's stderr/stdout: rustc-style lines
/// `error[E0001]: …`, `error: …`, `warning…`, `fatal…` (SPEC §10).
pub(crate) fn count_diagnostics(log: &str) -> (usize, usize) {
    let mut errors = 0;
    let mut warnings = 0;
    for l in log.lines() {
        let l = l.trim_start().to_ascii_lowercase();
        let is = |w: &str| l.strip_prefix(w).is_some_and(|r| r.starts_with([':', '[']));
        if is("error") || is("fatal") {
            errors += 1;
        } else if is("warning") {
            warnings += 1;
        }
    }
    (errors, warnings)
}

// ---------------------------------------------------------------------- extraction

/// What the metrics need from one PDF.
#[derive(Debug, Default)]
pub(crate) struct Extract {
    pub raw: String,
    pub layout: String,
    /// Grayscale pages at [`DPI`] (SSIM).
    pub pages: Vec<PathBuf>,
    /// RGB pages at [`vdiff::VDIFF_DPI`] (visual-difference flags, side-by-sides).
    pub rgb: Vec<PathBuf>,
    /// `pdftotext -bbox-layout` output (text lines with positions, for `SHIFT`).
    pub bbox: String,
    /// The link annotations: one `page<TAB>target<TAB>target page` line each
    /// (`links.js`, run with `mutool run`).
    pub links: String,
    /// Whether `links` could be extracted (`mutool run` worked); `LINKS` is skipped if not.
    pub links_ok: bool,
}

/// Lists every link of a PDF (mupdf's JavaScript API): its page, its URI (`#nameddest=`
/// or `#page=` for internal links) and the page an internal link goes to.
const LINKS_JS: &str = r#"var doc = Document.openDocument(scriptArgs[0]);
for (var i = 0; i < doc.countPages(); i++) {
  var links = doc.loadPage(i).getLinks();
  for (var j = 0; j < links.length; j++) {
    var u = links[j].getURI(), p = "-";
    if (u.charAt(0) == '#') { try { p = doc.resolveLinkDestination(u).page + 1; } catch (e) {} }
    print((i + 1) + "	" + u + "	" + p);
  }
}
"#;

/// The links of `pdf`, or `None` when `mutool run` is unavailable or fails.
pub(crate) fn links_of(pdf: &Path, dir: &Path) -> Option<String> {
    let js = dir.join("links.js");
    std::fs::write(&js, LINKS_JS).ok()?;
    util::capture(Command::new("mutool").arg("run").arg(&js).arg(pdf))
}

/// The link metric (informational, not graded): link counts, and for the named
/// destinations both PDFs link to, whether the links land on the same page.
fn link_metric(oracle: &str, cand: &str) -> Value {
    let parse = |t: &str| -> Vec<(String, String, String)> {
        t.lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                Some((
                    f.next()?.to_string(),
                    f.next()?.to_string(),
                    f.next()?.to_string(),
                ))
            })
            .collect()
    };
    let (o, c) = (parse(oracle), parse(cand));
    let named = |v: &[(String, String, String)]| -> BTreeMap<String, String> {
        v.iter()
            .filter_map(|(_, u, p)| Some((u.strip_prefix("#nameddest=")?.to_string(), p.clone())))
            .collect()
    };
    let (on, cn) = (named(&o), named(&c));
    let common: Vec<&String> = on.keys().filter(|k| cn.contains_key(*k)).collect();
    let same = common.iter().filter(|k| on[**k] == cn[**k]).count();
    json!({
        "oracle": o.len(),
        "candidate": c.len(),
        "named_common": common.len(),
        "named_same_page": same,
        "wrong_page": common.iter().filter(|k| on[**k] != cn[**k]).take(10).collect::<Vec<_>>(),
    })
}

pub(crate) fn pdftotext(pdf: &Path, layout: bool) -> Result<String> {
    pdftotext_mode(pdf, if layout { Some("-layout") } else { None })
}

fn pdftotext_mode(pdf: &Path, mode: Option<&str>) -> Result<String> {
    let mut cmd = Command::new("pdftotext");
    if let Some(m) = mode {
        cmd.arg(m);
    }
    cmd.args(["-enc", "UTF-8"]).arg(pdf).arg("-");
    util::capture(&mut cmd).ok_or_else(|| format!("pdftotext failed on {}", pdf.display()))
}

pub(crate) fn extract(pdf: &Path, dir: &Path, visual: bool) -> Result<Extract> {
    let raw = pdftotext(pdf, false)?;
    let layout = pdftotext(pdf, true)?;
    let mut pages = Vec::new();
    let mut rgb = Vec::new();
    let mut bbox = String::new();
    if visual {
        let draw = |sub: &str, dpi: u32, cs: &str, ext: &str| -> Result<Vec<PathBuf>> {
            let pdir = dir.join(sub);
            let _ = std::fs::remove_dir_all(&pdir);
            std::fs::create_dir_all(&pdir).map_err(|e| e.to_string())?;
            let ok = Command::new("mutool")
                .args(["draw", "-q", "-r", &dpi.to_string(), "-c", cs, "-o"])
                .arg(pdir.join(format!("p%04d.{ext}")))
                .arg(pdf)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                return Err(format!("mutool draw failed on {}", pdf.display()));
            }
            Ok(util::walk(&pdir, &|p| {
                p.extension().is_some_and(|e| e == ext)
            }))
        };
        pages = draw("pages", DPI, "gray", "pgm")?;
        rgb = draw("rgb", vdiff::VDIFF_DPI, "rgb", "ppm")?;
        bbox = pdftotext_mode(pdf, Some("-bbox-layout"))?;
    }
    let links = links_of(pdf, dir);
    Ok(Extract {
        raw,
        layout,
        pages,
        rgb,
        bbox,
        links_ok: links.is_some(),
        links: links.unwrap_or_default(),
    })
}

/// The [`vdiff`] flags of a document pair, from extractions made with `visual`.
/// `None` when either side has no renders.
pub(crate) fn visual_flags(oex: &Extract, cex: &Extract) -> Option<vdiff::DocVisual> {
    if oex.rgb.is_empty() || cex.rgb.is_empty() {
        return None;
    }
    let (ol, cl) = (
        vdiff::parse_bbox_layout(&oex.bbox),
        vdiff::parse_bbox_layout(&cex.bbox),
    );
    let (on, cn) = (oex.rgb.len(), cex.rgb.len());
    let links_checked = oex.links_ok && cex.links_ok;
    let (oli, cli) = (
        vdiff::page_links(&oex.links, on),
        vdiff::page_links(&cex.links, cn),
    );
    let load = |p: &Path| std::fs::read(p).ok().and_then(|d| vdiff::parse_ppm(&d));
    let mut out = vdiff::DocVisual {
        ref_pages: on,
        cand_pages: cn,
        compared: on.min(cn),
        links_checked,
        pages: Vec::new(),
    };
    for i in 0..on.min(cn) {
        let (Some(a), Some(b)) = (load(&oex.rgb[i]), load(&cex.rgb[i])) else {
            continue;
        };
        let r = vdiff::Page {
            img: &a,
            lines: ol.get(i).map_or(&[][..], Vec::as_slice),
            links: oli.get(i).map(Vec::as_slice).filter(|_| links_checked),
        };
        let c = vdiff::Page {
            img: &b,
            lines: cl.get(i).map_or(&[][..], Vec::as_slice),
            links: cli.get(i).map(Vec::as_slice).filter(|_| links_checked),
        };
        let flags = vdiff::page_flags(&r, &c);
        if !flags.is_empty() {
            out.pages.push((i + 1, flags));
        }
    }
    Some(out)
}

/// Write `<dir>/<name>-p<NNN>.png` (reference left, folio right) for every flagged page,
/// at most `max` of them; returns the files written.
pub(crate) fn write_sbs(
    dir: &Path,
    name: &str,
    oex: &Extract,
    cex: &Extract,
    dv: &vdiff::DocVisual,
    max: usize,
) -> Vec<PathBuf> {
    let load = |p: &Path| std::fs::read(p).ok().and_then(|d| vdiff::parse_ppm(&d));
    let mut out = Vec::new();
    if std::fs::create_dir_all(dir).is_err() {
        return out;
    }
    for (p, _) in dv.pages.iter().take(max) {
        let (Some(a), Some(b)) = (
            oex.rgb.get(p - 1).and_then(|f| load(f)),
            cex.rgb.get(p - 1).and_then(|f| load(f)),
        ) else {
            continue;
        };
        let f = dir.join(format!("{name}-p{p:03}.png"));
        if std::fs::write(&f, vdiff::encode_png(&vdiff::side_by_side(&a, &b))).is_ok() {
            out.push(f);
        }
    }
    out
}

/// Oracle artefacts, cached under `target/conform/oracle/<doc>-<key>/`.
#[derive(Debug)]
struct OracleOut {
    exit: String,
    secs: f64,
    cached: bool,
    ex: Option<Extract>,
}

fn oracle_key(doc: &Doc, corpus: &Path, oracle: &Oracle, visual: bool) -> String {
    let mut h = Fnv::default();
    h.update(CACHE_VERSION.as_bytes())
        .update(oracle.identity().as_bytes())
        .update(&std::fs::read(&doc.path).unwrap_or_default())
        .update(&[u8::from(visual)]);
    for f in util::walk(&corpus.join("fixtures"), &|_| true) {
        h.update(util::rel(&f).as_bytes())
            .update(&std::fs::read(&f).unwrap_or_default());
    }
    h.hex()
}

fn oracle_outputs(doc: &Doc, ctx: &Ctx) -> Result<OracleOut> {
    let key = oracle_key(doc, &ctx.corpus, &ctx.oracle, ctx.opts.visual);
    let base = ctx.out.join("oracle");
    let dir = base.join(format!("{}-{key}", doc.name));
    let meta_path = dir.join("meta.json");
    if !ctx.opts.refresh_oracle {
        if let Some(meta) = std::fs::read_to_string(&meta_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            let ex = if meta["pdf"].as_bool() == Some(true) {
                Some(Extract {
                    raw: std::fs::read_to_string(dir.join("raw.txt")).unwrap_or_default(),
                    layout: std::fs::read_to_string(dir.join("layout.txt")).unwrap_or_default(),
                    pages: util::walk(&dir.join("pages"), &|p| {
                        p.extension().is_some_and(|e| e == "pgm")
                    }),
                    rgb: util::walk(&dir.join("rgb"), &|p| {
                        p.extension().is_some_and(|e| e == "ppm")
                    }),
                    bbox: std::fs::read_to_string(dir.join("bbox.html")).unwrap_or_default(),
                    links: std::fs::read_to_string(dir.join("links.tsv")).unwrap_or_default(),
                    links_ok: meta["links_ok"].as_bool().unwrap_or(false),
                })
            } else {
                None
            };
            return Ok(OracleOut {
                exit: meta["exit"].as_str().unwrap_or("?").to_string(),
                secs: meta["secs"].as_f64().unwrap_or(0.0),
                cached: true,
                ex,
            });
        }
    }
    // Drop stale cache entries for this document.
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.rsplit_once('-').is_some_and(|(stem, _)| stem == doc.name) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let wd = ctx.out.join("work").join(&doc.name).join("oracle");
    prepare_workdir(&wd, doc, &ctx.corpus)?;
    let (exit, secs, _) = run_oracle(
        &ctx.oracle,
        doc,
        &wd,
        ctx.opts.timeout,
        &perf::Meter::time_only(),
    );
    let pdf = wd.join(format!("{}.pdf", doc.name));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ex = if pdf.is_file() {
        let ex = extract(&pdf, &dir, ctx.opts.visual)?;
        std::fs::write(dir.join("raw.txt"), &ex.raw).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("layout.txt"), &ex.layout).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("links.tsv"), &ex.links).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("bbox.html"), &ex.bbox).map_err(|e| e.to_string())?;
        std::fs::copy(&pdf, dir.join("oracle.pdf")).map_err(|e| e.to_string())?;
        Some(ex)
    } else {
        None
    };
    let links_ok = ex.as_ref().is_some_and(|e| e.links_ok);
    let meta = json!({ "exit": exit.describe(), "secs": secs, "pdf": ex.is_some(), "key": key, "links_ok": links_ok });
    // meta.json is written last: its presence marks a complete cache entry.
    std::fs::write(&meta_path, meta.to_string()).map_err(|e| e.to_string())?;
    Ok(OracleOut {
        exit: exit.describe(),
        secs,
        cached: false,
        ex,
    })
}

// ------------------------------------------------------------------------- grading

#[derive(Debug, Clone)]
struct Check {
    pass: bool,
    /// Short cell for the table.
    cell: String,
    detail: Value,
}

impl Check {
    fn na(cell: &str) -> Check {
        Check {
            pass: false,
            cell: cell.into(),
            detail: Value::Null,
        }
    }
}

#[derive(Debug, Clone)]
struct DocResult {
    name: String,
    /// `A`, `B`, `C`, `F`, or `-` when the oracle itself produced no PDF (ungradable).
    grade: char,
    checks: [(&'static str, Check); 5],
    oracle_secs: f64,
    oracle_cached: bool,
    cand_secs: f64,
    note: Option<String>,
    /// [`link_metric`], when both PDFs exist.
    links: Option<Value>,
    /// The visual-difference flags (informational, not graded), when both were rendered.
    vdiff: Option<vdiff::DocVisual>,
    /// Side-by-side PNGs written for `--sbs`.
    sbs: Vec<PathBuf>,
}

fn grade(c: &[(&str, Check); 5]) -> char {
    let p: Vec<bool> = c.iter().map(|x| x.1.pass).collect();
    let (compiles, text, layout, visual, structure) = (p[0], p[1], p[2], p[3], p[4]);
    if compiles && text && layout && visual && structure {
        'A'
    } else if compiles && text && structure {
        'B'
    } else if compiles {
        'C'
    } else {
        'F'
    }
}

struct Ctx {
    corpus: PathBuf,
    out: PathBuf,
    oracle: Oracle,
    cand_ok: bool,
    opts: Options,
}

fn process(doc: &Doc, ctx: &Ctx) -> DocResult {
    let mut note = None;
    let oracle = match oracle_outputs(doc, ctx) {
        Ok(o) => o,
        Err(e) => OracleOut {
            exit: format!("harness error: {e}"),
            secs: 0.0,
            cached: false,
            ex: None,
        },
    };

    // Candidate.
    let wd = ctx.out.join("work").join(&doc.name).join("cand");
    let t = Instant::now();
    let (exit, log) = if !ctx.cand_ok {
        (
            Exit::SpawnError("candidate binary missing".into()),
            String::new(),
        )
    } else if let Err(e) = prepare_workdir(&wd, doc, &ctx.corpus) {
        (Exit::SpawnError(e), String::new())
    } else if ctx.opts.self_test {
        let (exit, _, _) = run_oracle(
            &ctx.oracle,
            doc,
            &wd,
            ctx.opts.timeout,
            &perf::Meter::time_only(),
        );
        // TeX reports errors as `! …` lines, not SPEC §10 diagnostics; map the exit code.
        let log = if exit.code() == Some(0) {
            String::new()
        } else {
            "error: oracle failed\n".into()
        };
        (exit, log)
    } else {
        let mut cmd = Command::new(&ctx.opts.cand);
        cmd.arg(format!("{}.tex", doc.name));
        det_env(&mut cmd, &wd);
        let logp = wd.join("cand.out");
        let exit = util::run_with_timeout(&mut cmd, &logp, ctx.opts.timeout);
        (exit, std::fs::read_to_string(&logp).unwrap_or_default())
    };
    let cand_secs = t.elapsed().as_secs_f64();
    let (errors, warnings) = count_diagnostics(&log);
    let pdf = wd.join(format!("{}.pdf", doc.name));
    let has_pdf = ctx.cand_ok && pdf.is_file();

    // compiles: SPEC §10 exit 0 and no error diagnostics, and a PDF exists. For
    // `expect_fail` documents the expected behaviour is error recovery: errors reported
    // (exit 1, ≥ 1 error) and a PDF still written.
    let compiles_pass = if doc.cfg.expect_fail {
        has_pdf && exit.code() == Some(1) && errors > 0
    } else {
        has_pdf && exit.code() == Some(0) && errors == 0
    };
    let compiles = Check {
        pass: compiles_pass,
        cell: if compiles_pass {
            "ok".into()
        } else if !ctx.cand_ok {
            "no-bin".into()
        } else if !has_pdf {
            format!("{}/nopdf", exit.describe())
        } else {
            format!("x{}/e{errors}", exit.describe())
        },
        detail: json!({ "exit": exit.describe(), "errors": errors, "warnings": warnings, "pdf": has_pdf }),
    };

    let cand_ex = if has_pdf {
        match extract(&pdf, &wd, ctx.opts.visual) {
            Ok(e) => Some(e),
            Err(e) => {
                note = Some(e);
                None
            }
        }
    } else {
        None
    };

    let Some(oex) = oracle.ex.as_ref() else {
        let mut checks = [
            ("compiles", compiles),
            ("text", Check::na("-")),
            ("layout", Check::na("-")),
            ("visual", Check::na("-")),
            ("structure", Check::na("-")),
        ];
        checks[0].1.pass = false;
        return DocResult {
            name: doc.name.clone(),
            grade: '-',
            checks,
            oracle_secs: oracle.secs,
            oracle_cached: oracle.cached,
            cand_secs,
            note: Some(format!("oracle produced no PDF (exit {})", oracle.exit)),
            links: None,
            vdiff: None,
            sbs: Vec::new(),
        };
    };
    let Some(cex) = cand_ex else {
        let checks = [
            ("compiles", compiles),
            ("text", Check::na("-")),
            ("layout", Check::na("-")),
            ("visual", Check::na("-")),
            ("structure", Check::na("-")),
        ];
        return DocResult {
            name: doc.name.clone(),
            grade: grade(&checks),
            checks,
            oracle_secs: oracle.secs,
            oracle_cached: oracle.cached,
            cand_secs,
            note,
            links: None,
            vdiff: None,
            sbs: Vec::new(),
        };
    };

    // text
    let (ratio, exact) = metrics::text_ratio(
        &metrics::words(&oex.raw),
        &metrics::words(&cex.raw),
        TEXT_FLOOR,
    );
    let text = Check {
        pass: exact && ratio >= ctx.opts.text_threshold,
        cell: if exact {
            format!("{ratio:.3}")
        } else {
            format!("<{TEXT_FLOOR:.2}")
        },
        detail: json!({ "ratio": if exact { Some(ratio) } else { None }, "threshold": ctx.opts.text_threshold }),
    };

    // layout
    let ol = metrics::page_line_counts(&oex.layout);
    let cl = metrics::page_line_counts(&cex.layout);
    let lres = metrics::layout_check(&ol, &cl, LINE_TOLERANCE);
    let layout = Check {
        pass: lres.is_ok(),
        cell: lres.clone().err().unwrap_or_else(|| "ok".into()),
        detail: json!({ "oracle_lines": ol, "cand_lines": cl }),
    };

    // visual
    let visual = if ctx.opts.visual {
        let mut scores = Vec::new();
        let n = oex.pages.len().max(cex.pages.len());
        for i in 0..n {
            let s = match (oex.pages.get(i), cex.pages.get(i)) {
                (Some(a), Some(b)) => {
                    let ga = std::fs::read(a).ok().and_then(|d| metrics::parse_pgm(&d));
                    let gb = std::fs::read(b).ok().and_then(|d| metrics::parse_pgm(&d));
                    match (ga, gb) {
                        (Some(a), Some(b)) => metrics::ssim(&a, &b),
                        _ => 0.0,
                    }
                }
                _ => 0.0, // missing page
            };
            scores.push(s);
        }
        let min = scores.iter().copied().fold(f64::INFINITY, f64::min);
        let pass = !scores.is_empty()
            && oex.pages.len() == cex.pages.len()
            && min >= ctx.opts.ssim_threshold;
        Check {
            pass,
            cell: if scores.is_empty() {
                "-".into()
            } else {
                format!("{min:.3}")
            },
            detail: json!({ "ssim": scores, "threshold": ctx.opts.ssim_threshold, "dpi": DPI }),
        }
    } else {
        Check::na("skip")
    };

    // structure
    let os = metrics::structure_items(&oex.raw, &oex.layout);
    let cs = metrics::structure_items(&cex.raw, &cex.layout);
    let (missing, extra) = metrics::multiset_diff(&os, &cs);
    let structure = Check {
        pass: missing.is_empty() && extra.is_empty(),
        cell: if missing.is_empty() && extra.is_empty() {
            format!("ok/{}", os.len())
        } else {
            format!("-{}+{}", missing.len(), extra.len())
        },
        detail: json!({
            "items": os.len(),
            "missing": missing.iter().take(20).collect::<Vec<_>>(),
            "extra": extra.iter().take(20).collect::<Vec<_>>(),
        }),
    };

    let checks = [
        ("compiles", compiles),
        ("text", text),
        ("layout", layout),
        ("visual", visual),
        ("structure", structure),
    ];
    // Visual-difference flags: informational, they don't enter the grade (ROADMAP
    // decisions log, 2026-11-05).
    let vd = if ctx.opts.visual {
        visual_flags(oex, &cex)
    } else {
        None
    };
    let sbs = match (&ctx.opts.sbs, &vd) {
        (Some(dir), Some(v)) => write_sbs(dir, &doc.name, oex, &cex, v, usize::MAX),
        _ => Vec::new(),
    };
    DocResult {
        name: doc.name.clone(),
        grade: grade(&checks),
        checks,
        oracle_secs: oracle.secs,
        oracle_cached: oracle.cached,
        cand_secs,
        note,
        links: Some(link_metric(&oex.links, &cex.links)),
        vdiff: vd,
        sbs,
    }
}

// -------------------------------------------------------------------- reporting

fn table(results: &[DocResult]) -> String {
    let w = results
        .iter()
        .map(|r| r.name.len())
        .max()
        .unwrap_or(3)
        .max(3);
    let mut s = String::new();
    let _ = writeln!(
        s,
        "{:<w$}  G  {:<12} {:<7} {:<16} {:<7} {:<10} {:>8} {:>7}  vflags",
        "doc", "compiles", "text", "layout", "visual", "structure", "oracle s", "cand s"
    );
    let _ = writeln!(s, "{}", "-".repeat(w + 92));
    for r in results {
        let c = &r.checks;
        let _ = writeln!(
            s,
            "{:<w$}  {}  {:<12} {:<7} {:<16} {:<7} {:<10} {:>7.2}{} {:>7.2}  {:<14}{}",
            r.name,
            r.grade,
            c[0].1.cell,
            c[1].1.cell,
            c[2].1.cell,
            c[3].1.cell,
            c[4].1.cell,
            r.oracle_secs,
            if r.oracle_cached { "c" } else { " " },
            r.cand_secs,
            r.vdiff
                .as_ref()
                .map_or("-".to_string(), vdiff::DocVisual::cell),
            r.note
                .as_ref()
                .map_or(String::new(), |n| format!("  ({n})")),
        );
    }
    s
}

fn level_counts(results: &[DocResult]) -> BTreeMap<String, usize> {
    let mut m: BTreeMap<String, usize> = ["A", "B", "C", "F", "-"]
        .iter()
        .map(|k| ((*k).to_string(), 0))
        .collect();
    for r in results {
        *m.entry(r.grade.to_string()).or_default() += 1;
    }
    m
}

fn rank(g: &str) -> i32 {
    match g {
        "A" => 3,
        "B" => 2,
        "C" => 1,
        "F" => 0,
        _ => -1,
    }
}

/// Print newly passing / regressed docs relative to the last history record.
/// Returns the number of regressions.
fn diff_history(prev: &Value, results: &[DocResult]) -> usize {
    let empty = serde_json::Map::new();
    let pg = prev["grades"].as_object().unwrap_or(&empty);
    let mut better = Vec::new();
    let mut worse = Vec::new();
    for r in results {
        let now = r.grade.to_string();
        if let Some(before) = pg.get(&r.name).and_then(Value::as_str) {
            match rank(&now).cmp(&rank(before)) {
                std::cmp::Ordering::Greater => better.push(format!("{} {before}→{now}", r.name)),
                std::cmp::Ordering::Less => worse.push(format!("{} {before}→{now}", r.name)),
                std::cmp::Ordering::Equal => {}
            }
        } else {
            better.push(format!("{} new→{now}", r.name));
        }
    }
    println!(
        "\nvs previous run ({}, {}):",
        prev["ts"].as_str().unwrap_or("?"),
        prev["git"].as_str().unwrap_or("no git rev")
    );
    if better.is_empty() && worse.is_empty() {
        println!("  no grade changes");
    }
    for b in &better {
        println!("  + {b}");
    }
    for w in &worse {
        println!("  - REGRESSED {w}");
    }
    worse.len()
}

pub fn main(args: &[String]) -> Result<()> {
    let opts = parse_args(args)?;
    let root = util::root();
    // A record must be reproducible from its `git` rev (ADR-0004): refuse an explicit
    // --record on uncommitted changes up front, before the slow run.
    if opts.record == Some(true) && !opts.allow_dirty && util::tree_dirty() {
        return Err(
            "conform: --record on a dirty tree (commit first, or pass --allow-dirty to record \
             a line flagged \"dirty\": true)"
                .into(),
        );
    }
    for tool in ["pdftotext", "mutool"] {
        if !opts.perf_only && util::which(tool).is_none() && (tool != "mutool" || opts.visual) {
            return Err(format!(
                "required tool `{tool}` not found (poppler-utils / mupdf-tools)"
            ));
        }
    }
    let oracle = Oracle::resolve(opts.oracle.as_deref())?;

    if opts.build && !opts.self_test {
        let mut b = util::cargo();
        b.args(["build", "--release", "-p", "folio-cli"]);
        if let Err(e) = util::run(&mut b) {
            eprintln!("conform: warning: {e}; using whatever candidate binary exists");
        }
    }
    let cand_ok = opts.self_test || opts.cand.is_file();
    if !cand_ok {
        eprintln!(
            "conform: warning: candidate {} not found; every document grades F",
            opts.cand.display()
        );
    }

    let corpus = root.join("tests/corpus");
    let docs = list_docs(&corpus, &opts)?;
    let out = root.join("target/conform");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    eprintln!(
        "conform: oracle={} cand={} docs={} jobs={}",
        oracle.describe(),
        if opts.self_test {
            "oracle (self-test)".to_string()
        } else {
            util::rel(&opts.cand)
        },
        docs.len(),
        opts.jobs
    );

    let ctx = Ctx {
        corpus,
        out: out.clone(),
        oracle,
        cand_ok,
        opts,
    };
    let t0 = Instant::now();
    let results = if ctx.opts.perf_only {
        Vec::new()
    } else {
        quality_phase(&docs, &ctx)
    };
    let wall = t0.elapsed().as_secs_f64();
    let levels = level_counts(&results);
    if !ctx.opts.perf_only {
        print_quality(&results, &ctx, wall, &levels);
    }

    // Perf phase: serial, after the (parallel) quality phase so runs don't compete.
    let perf_json = if ctx.opts.perf_runs > 0 {
        let meter = perf::Meter::probe(&ctx.out.join("perf"));
        let rows = run_perf(&docs, &ctx, &meter);
        let ref_desc = ctx.oracle.describe();
        perf::print_table(&rows, ctx.opts.perf_runs, &meter, &ref_desc);
        Some(perf::to_json(&rows, ctx.opts.perf_runs, &meter, &ref_desc))
    } else {
        None
    };

    // Full report (overwritten every run).
    let report = json!({
        "ts": util::iso8601(util::unix_now()),
        "oracle": ctx.oracle.describe(),
        "candidate": util::rel(&ctx.opts.cand),
        "thresholds": { "text": ctx.opts.text_threshold, "ssim": ctx.opts.ssim_threshold, "lines": LINE_TOLERANCE, "dpi": DPI, "vdiff_dpi": vdiff::VDIFF_DPI },
        "docs": results.iter().map(|r| json!({
            "doc": r.name,
            "grade": r.grade.to_string(),
            "checks": r.checks.iter().map(|(k, c)| ((*k).to_string(), json!({"pass": c.pass, "cell": c.cell, "detail": c.detail}))).collect::<serde_json::Map<_, _>>(),
            "oracle_secs": r.oracle_secs, "oracle_cached": r.oracle_cached, "cand_secs": r.cand_secs, "note": r.note,
            "links": r.links,
            "vdiff": r.vdiff.as_ref().map(vdiff::DocVisual::to_json),
        })).collect::<Vec<_>>(),
        "perf": perf_json,
    });
    let report_path = out.join("report.json");
    std::fs::write(
        &report_path,
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("report: {}", util::rel(&report_path));

    // History: one line per full-corpus run (subset runs only with --record).
    let full = ctx.opts.filters.is_empty()
        && ctx.opts.stress
        && (ctx.opts.visual || ctx.opts.perf_only)
        && !ctx.opts.self_test
        && ctx.opts.cand == root.join("target/release/folio");
    let dirty = util::tree_dirty();
    let mut record = ctx.opts.record.unwrap_or(full);
    if record && dirty && !ctx.opts.allow_dirty {
        // Only reachable for an implicit (full-run) record: explicit --record was
        // refused before the run.
        println!("history: tree is dirty, not recording (commit first, or --allow-dirty)");
        record = false;
    }
    let hist = root.join("tests/conformance/history.jsonl");
    // Compare grades with the last line that has them (perf-only lines don't).
    let prev: Option<Value> = std::fs::read_to_string(&hist).ok().and_then(|t| {
        t.lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["grades"].is_object())
    });
    let regressions = match (&prev, ctx.opts.perf_only) {
        (Some(p), false) => diff_history(p, &results),
        _ => 0,
    };
    if record {
        let mut line = json!({
            "ts": util::iso8601(util::unix_now()),
            "git": util::git_rev(),
            "oracle": "pdflatex",
            "oracle_version": ctx.oracle.version(),
            "candidate": util::rel(&ctx.opts.cand),
            "candidate_present": ctx.cand_ok,
            "subset": !full,
            "docs": docs.len(),
            "wall_secs": (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        });
        if dirty {
            line["dirty"] = Value::Bool(true);
        }
        if ctx.opts.perf_only {
            line["perf_only"] = Value::Bool(true);
        } else {
            line["levels"] = json!(levels);
            line["thresholds"] =
                json!({ "text": ctx.opts.text_threshold, "ssim": ctx.opts.ssim_threshold });
            line["grades"] = results
                .iter()
                .map(|r| (r.name.clone(), Value::from(r.grade.to_string())))
                .collect::<serde_json::Map<_, _>>()
                .into();
            line["links"] = results
                .iter()
                .filter_map(|r| Some((r.name.clone(), r.links.clone()?)))
                .collect::<serde_json::Map<_, _>>()
                .into();
        }
        if let Some(p) = perf_json {
            line["perf"] = p;
        }
        if let Some(dir) = hist.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&hist)
            .map_err(|e| format!("{}: {e}", hist.display()))?;
        writeln!(f, "{line}").map_err(|e| e.to_string())?;
        println!("history: appended to {}", util::rel(&hist));
    } else if !(dirty && ctx.opts.record.unwrap_or(full)) {
        println!("history: not recorded (--no-record, subset, self-test or custom --cand; --record forces)");
    }
    if ctx.opts.deny_regressions && regressions > 0 {
        return Err(format!("{regressions} document(s) regressed"));
    }
    Ok(())
}

/// The quality checks, `jobs` documents in parallel.
fn quality_phase(docs: &[Doc], ctx: &Ctx) -> Vec<DocResult> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<DocResult>>> = Mutex::new(vec![None; docs.len()]);
    std::thread::scope(|s| {
        for _ in 0..ctx.opts.jobs.min(docs.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(doc) = docs.get(i) else { break };
                let r = process(doc, ctx);
                eprintln!("  {} {}", r.grade, r.name);
                if let Ok(mut v) = results.lock() {
                    v[i] = Some(r);
                }
            });
        }
    });
    // A poisoned lock means a worker panicked; keep whatever finished.
    let v = match results.into_inner() {
        Ok(v) => v,
        Err(p) => p.into_inner(),
    };
    v.into_iter().flatten().collect()
}

fn print_quality(results: &[DocResult], ctx: &Ctx, wall: f64, levels: &BTreeMap<String, usize>) {
    print!("{}", table(results));
    let graded = results.iter().filter(|r| r.grade != '-').count().max(1);
    let at_least = |min: i32| {
        results
            .iter()
            .filter(|r| rank(&r.grade.to_string()) >= min)
            .count()
    };
    let pct = |n: usize| 100.0 * n as f64 / graded as f64;
    println!(
        "\nlevels: A {} | ≥B {} ({:.0}%) | ≥C {} ({:.0}%) | F {} | ungradable {}   [A {:.0}%]   ({wall:.1}s)",
        levels["A"],
        at_least(2),
        pct(at_least(2)),
        at_least(1),
        pct(at_least(1)),
        levels["F"],
        levels["-"],
        pct(levels["A"]),
    );
    // links (informational): counts and same-page named destinations
    let (mut lo, mut lc, mut common, mut same) = (0, 0, 0, 0);
    for l in results.iter().filter_map(|r| r.links.as_ref()) {
        lo += l["oracle"].as_u64().unwrap_or(0);
        lc += l["candidate"].as_u64().unwrap_or(0);
        common += l["named_common"].as_u64().unwrap_or(0);
        same += l["named_same_page"].as_u64().unwrap_or(0);
    }
    println!(
        "links: oracle {lo}, folio {lc}; named destinations in both {common}, same target page {same}"
    );
    print_flag_summary(results, ctx);
    if ctx.opts.verbose {
        for r in results {
            println!("\n=== {} ({})", r.name, r.grade);
            for (k, c) in &r.checks {
                println!(
                    "  {k:<10} {:<5} {}",
                    if c.pass { "pass" } else { "FAIL" },
                    c.detail
                );
            }
        }
    }
}

/// Visual-difference flags (informational): docs and pages flagged per category; with
/// `--visual` every flagged page, with `--sbs` the side-by-sides written.
fn print_flag_summary(results: &[DocResult], ctx: &Ctx) {
    let with: Vec<&DocResult> = results.iter().filter(|r| r.vdiff.is_some()).collect();
    if with.is_empty() {
        return;
    }
    let mut line = String::new();
    for k in vdiff::Kind::ALL {
        let (mut docs, mut pages) = (0, 0);
        for r in &with {
            let n = r.vdiff.as_ref().map_or(0, |v| v.totals()[&k]);
            docs += usize::from(n > 0);
            pages += n;
        }
        let _ = write!(line, " {} {docs}/{pages}", k.name());
    }
    println!(
        "visual flags (informational; docs/pages flagged of {} docs):{line}",
        with.len()
    );
    if ctx.opts.print_flags {
        for r in &with {
            let Some(v) = &r.vdiff else { continue };
            if v.pages.is_empty() && v.ref_pages == v.cand_pages {
                continue;
            }
            println!(
                "== {}: pages ref {} folio {}",
                r.name, v.ref_pages, v.cand_pages
            );
            for (p, fl) in &v.pages {
                let fl: Vec<String> = fl.iter().map(ToString::to_string).collect();
                println!("  p{p:>3}: {}", fl.join("; "));
            }
        }
    }
    if let Some(dir) = &ctx.opts.sbs {
        let n: usize = results.iter().map(|r| r.sbs.len()).sum();
        println!("side-by-sides: {n} PNG(s) in {}", dir.display());
    }
}

/// Speed and memory: reference = TeX Live, candidate = folio (or TeX Live itself under
/// `--self-test`). One document at a time; see `perf.rs`.
fn run_perf(docs: &[Doc], ctx: &Ctx, meter: &perf::Meter) -> Vec<perf::PerfRow> {
    let n = ctx.opts.perf_runs;
    let reference = ctx.oracle.clone();
    let mut rows = Vec::new();
    for doc in docs {
        let base = ctx.out.join("perf").join(&doc.name);
        let pdf_name = format!("{}.pdf", doc.name);
        let mut note = None;
        let mut ref_samples = Vec::new();
        for _ in 0..n {
            let wd = base.join("ref");
            if let Err(e) = prepare_workdir(&wd, doc, &ctx.corpus) {
                note = Some(e);
                break;
            }
            let (exit, secs, rss) = run_oracle(&reference, doc, &wd, ctx.opts.timeout, meter);
            if matches!(exit, Exit::Timeout | Exit::SpawnError(_)) {
                note = Some(format!("ref {}", exit.describe()));
                break;
            }
            ref_samples.push(perf::Sample { secs, rss_kb: rss });
        }
        let mut cand_samples = Vec::new();
        let mut valid = ctx.cand_ok;
        if ctx.cand_ok {
            for _ in 0..n {
                let wd = base.join("cand");
                if let Err(e) = prepare_workdir(&wd, doc, &ctx.corpus) {
                    note = Some(e);
                    valid = false;
                    break;
                }
                let (exit, secs, rss) = if ctx.opts.self_test {
                    run_oracle(&ctx.oracle, doc, &wd, ctx.opts.timeout, meter)
                } else {
                    let mut cmd = Command::new(&ctx.opts.cand);
                    cmd.arg(format!("{}.tex", doc.name));
                    det_env(&mut cmd, &wd);
                    meter.run(&mut cmd, &wd.join("cand.out"), ctx.opts.timeout)
                };
                let has_pdf = wd.join(&pdf_name).is_file();
                let ok_exit =
                    exit.code() == Some(0) || (doc.cfg.expect_fail && exit.code() == Some(1));
                valid &= ok_exit && has_pdf;
                if matches!(exit, Exit::Timeout | Exit::SpawnError(_)) {
                    note.get_or_insert(format!("cand {}", exit.describe()));
                    break;
                }
                cand_samples.push(perf::Sample { secs, rss_kb: rss });
            }
        }
        eprintln!("  perf {}", doc.name);
        rows.push(perf::PerfRow {
            name: doc.name.clone(),
            reference: perf::median(&ref_samples),
            cand: perf::median(&cand_samples),
            cand_valid: valid && !cand_samples.is_empty(),
            note,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_parsing() {
        let c = parse_header("%! fmt=pdftex runs=3 bib=bibtex expect_fail=1\n\\relax");
        assert_eq!(c.fmt, "pdftex");
        assert_eq!(c.runs, 3);
        assert_eq!(c.bib.as_deref(), Some("bibtex"));
        assert!(c.expect_fail && !c.stress);
        assert_eq!(parse_header("\\documentclass{article}").runs, 1);
    }

    #[test]
    fn diagnostics_counting() {
        let log =
            "error[E0003]: unknown\n  warning: x\nwarning[W1]: y\nfatal: z\nerrors are fine\n";
        assert_eq!(count_diagnostics(log), (2, 2));
    }

    #[test]
    fn link_metric_compares_named_targets() {
        let o = "1\t#nameddest=cite.a\t3\n1\t#nameddest=section.1\t2\n2\thttps://x\t-\n";
        let c = "1\t#nameddest=cite.a\t3\n1\t#nameddest=section.1\t1\n";
        let m = link_metric(o, c);
        assert_eq!(m["oracle"], 3);
        assert_eq!(m["candidate"], 2);
        assert_eq!(m["named_common"], 2);
        assert_eq!(m["named_same_page"], 1);
    }

    #[test]
    fn grading_levels() {
        let mk = |p: [bool; 5]| {
            let c = |b: bool| Check {
                pass: b,
                cell: String::new(),
                detail: Value::Null,
            };
            [
                ("compiles", c(p[0])),
                ("text", c(p[1])),
                ("layout", c(p[2])),
                ("visual", c(p[3])),
                ("structure", c(p[4])),
            ]
        };
        assert_eq!(grade(&mk([true; 5])), 'A');
        assert_eq!(grade(&mk([true, true, false, false, true])), 'B');
        assert_eq!(grade(&mk([true, true, true, true, false])), 'C');
        assert_eq!(grade(&mk([false, true, true, true, true])), 'F');
    }
}
