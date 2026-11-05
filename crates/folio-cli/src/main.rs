//! The `folio` command (ROADMAP "CLI contract", SPEC §9.3, §10).
//!
//! ```text
//! folio [options] <doc>.tex
//!   -o <file>               write the PDF to <file> (default: <doc>.pdf next to the input)
//!   --quiet                 print errors only
//!   --timings               print per-stage durations
//!   --fallback=auto|never   with `auto` (the default), documents that use a SPEC §9.3
//!                           construct are compiled with slimtex instead
//!   --color=auto|always|never
//!   --hermetic              no state outside the build: no font-map cache, no mktexpk
//!   --synctex               also write <output stem>.synctex.gz (SPEC §9.4; also -synctex=1)
//!   --data-dir DIR          the folio data tree (default: $FOLIO_DATA,
//!                           <exe>/../share/folio/texmf, /usr/share/folio/texmf)
//!   --no-system-texmf       don't fall back to an installed TeX Live for data files
//!                           (also FOLIO_SYSTEM_TEXMF=never)
//!   --trace-files[=FILE]    log every data-file lookup (also FOLIO_TRACE_FILES=FILE)
//! folio doctor [--data-dir DIR] [--no-system-texmf]
//!                           show the data trees and the fallback engine in use
//! ```
//!
//! **Data files (SPEC §8.1, ADR-0010).** Fonts, `.fd` files, patterns, BibTeX styles
//! and executed packages are looked up in the folio data tree first, then in an
//! installed TeX Live (unless `--no-system-texmf`). Without either, the files that
//! are missing are named in warning `W0801`.
//!
//! **External state (ADR-0005).** The libraries are hermetic by default; the CLI opts
//! in to two things pdflatex users expect, unless `--hermetic` is given:
//! - the slimtex-fonts parsed-map cache (`PdfOptions::font_map_cache`), which makes
//!   repeated runs faster; it lives in `$SLIMTEX_FONTS_CACHE` (`off` disables it),
//!   else `$XDG_CACHE_HOME/slimtex`, else `~/.cache/slimtex`;
//! - `mktexpk` for PK fonts that are not installed yet
//!   (`KpseResolver::with_mktexpk`), as pdfTeX does.
//!
//! Exit status: 0 (ok), 1 (errors), 2 (fatal).

use folio_diag::{codes, ColorChoice, DiagSink, Diagnostic, Renderer, Severity, SourceMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    Auto,
    Never,
}

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // independent command-line flags
struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
    quiet: bool,
    timings: bool,
    fallback: Fallback,
    color: ColorChoice,
    /// `--hermetic`: don't opt in to the font-map cache and mktexpk (ADR-0005).
    hermetic: bool,
    data: DataArgs,
    /// `--trace-files`.
    trace: TraceTo,
    version: bool,
    /// `--synctex`: also write `<output>.synctex.gz` (SPEC §9.4).
    synctex: bool,
}

/// Where `--trace-files` writes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TraceTo {
    Off,
    Stderr,
    File(PathBuf),
}

/// The data-tree options (SPEC §8.1).
#[derive(Debug, Default)]
struct DataArgs {
    data_dir: Option<PathBuf>,
    no_system: bool,
}

/// The data trees in use (SPEC §8.1).
struct Data {
    config: folio_data::DataConfig,
    /// How the bundle was found.
    source: Option<folio_data::Source>,
}

fn data_config(a: &DataArgs) -> Result<Data, String> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    let found = folio_data::discover(
        a.data_dir.as_deref(),
        std::env::var_os("FOLIO_DATA"),
        exe.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    let env_no_system = matches!(
        std::env::var("FOLIO_SYSTEM_TEXMF").as_deref(),
        Ok("never" | "0" | "no" | "off")
    );
    let (bundle, source) = match found {
        Some((p, s)) => (Some(p), Some(s)),
        None => (None, None),
    };
    let extra = bundle
        .as_deref()
        .map(folio_data::extra_trees)
        .unwrap_or_default();
    Ok(Data {
        config: folio_data::DataConfig {
            bundle,
            extra,
            system: !(a.no_system || env_no_system),
        },
        source,
    })
}

const USAGE: &str = "usage: folio [-o FILE] [--quiet] [--timings] [--fallback=auto|never] \
                     [--color=auto|always|never] [--hermetic] [--synctex] [--data-dir DIR] \
                     [--no-system-texmf] [--trace-files[=FILE]] <doc>.tex
       folio doctor [--data-dir DIR] [--no-system-texmf]

Data files are looked up in the folio data tree, the first of: --data-dir DIR,
$FOLIO_DATA, <exe>/../share/folio/texmf, /usr/share/folio/texmf; then in an installed
TeX Live, unless --no-system-texmf (or FOLIO_SYSTEM_TEXMF=never) is given.";

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut input = None;
    let mut output = None;
    let mut quiet = false;
    let mut timings = false;
    let mut fallback = match std::env::var("FOLIO_FALLBACK").as_deref() {
        Ok("never") => Fallback::Never,
        _ => Fallback::Auto,
    };
    let mut color = ColorChoice::Auto;
    let mut hermetic = false;
    let mut data = DataArgs::default();
    let mut trace = std::env::var_os("FOLIO_TRACE_FILES")
        .filter(|v| !v.is_empty())
        .map_or(TraceTo::Off, |v| TraceTo::File(PathBuf::from(v)));
    let mut version = false;
    let mut synctex = false;
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--output" => {
                output = Some(PathBuf::from(it.next().ok_or("`-o` needs a file name")?));
            }
            "-q" | "--quiet" => quiet = true,
            "--timings" => timings = true,
            "--hermetic" => hermetic = true,
            // pdflatex spells it -synctex=1
            "--synctex" | "-synctex=1" | "--synctex=1" => synctex = true,
            "-h" | "--help" => return Err(String::new()),
            "--version" | "-V" => version = true,
            "--data-dir" => {
                data.data_dir = Some(PathBuf::from(
                    it.next().ok_or("`--data-dir` needs a directory")?,
                ));
            }
            s if s.starts_with("--data-dir=") => {
                data.data_dir = Some(PathBuf::from(&s["--data-dir=".len()..]));
            }
            "--no-system-texmf" => data.no_system = true,
            "--trace-files" => trace = TraceTo::Stderr,
            s if s.starts_with("--trace-files=") => {
                trace = TraceTo::File(PathBuf::from(&s["--trace-files=".len()..]));
            }
            s if s.starts_with("--fallback") => {
                let v = s
                    .strip_prefix("--fallback=")
                    .map(str::to_string)
                    .or_else(|| it.next())
                    .unwrap_or_default();
                fallback = match v.as_str() {
                    "auto" => Fallback::Auto,
                    "never" => Fallback::Never,
                    other => return Err(format!("invalid --fallback value `{other}`")),
                };
            }
            s if s.starts_with("--color") => {
                let v = s.strip_prefix("--color=").unwrap_or("auto");
                color = match v {
                    "always" => ColorChoice::Always,
                    "never" => ColorChoice::Never,
                    _ => ColorChoice::Auto,
                };
            }
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option `{s}`")),
            _ => {
                if input.is_some() {
                    return Err("only one input file can be given".into());
                }
                input = Some(PathBuf::from(a));
            }
        }
    }
    let input = match input {
        Some(i) => i,
        None if version => PathBuf::new(),
        None => return Err("no input file".into()),
    };
    Ok(Args {
        input,
        output,
        quiet,
        timings,
        fallback,
        color,
        hermetic,
        data,
        trace,
        version,
        synctex,
    })
}

/// `\today`: `SOURCE_DATE_EPOCH` when `FORCE_SOURCE_DATE=1` (as pdfTeX), else now.
fn today() -> (i32, u32, u32) {
    let forced = std::env::var("FORCE_SOURCE_DATE").as_deref() == Ok("1");
    let epoch = if forced {
        std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
    } else {
        None
    };
    let secs = epoch.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    });
    civil(secs.div_euclid(86_400))
}

#[allow(clippy::many_single_char_names, clippy::similar_names)] // published algorithm
fn civil(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y as i32, m as u32, d as u32)
}

fn slimtex_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("FOLIO_SLIMTEX") {
        return Some(PathBuf::from(p));
    }
    // the sibling checkout: <repo>/target/<profile>/folio → <repo>/../slimtex
    if let Ok(exe) = std::env::current_exe() {
        let mut d = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            let Some(dir) = d else { break };
            let cand = dir.join("slimtex/target/release/slimtex");
            if cand.is_file() {
                return Some(cand);
            }
            d = dir.parent().map(Path::to_path_buf);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(h) = home {
        let cand = h.join("slimtex/target/release/slimtex");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Compiles with slimtex (SPEC §9.3 fallback): reruns while LaTeX asks for it.
///
/// slimtex runs in the main file's directory; when that is not the working directory
/// (the project root), the root is put first on `TEXINPUTS`, so TeX finds the same
/// files as folio (SPEC §5.8 "Document files").
fn run_fallback(exe: &Path, input: &Path, output: &Path, plain: bool) -> Result<(), String> {
    let dir = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let texinputs = fallback_texinputs(dir, std::env::var_os("TEXINPUTS"));
    let file = input.file_name().ok_or("bad input path")?;
    let stem = input
        .file_stem()
        .ok_or("bad input path")?
        .to_string_lossy()
        .into_owned();
    let fmt = if plain { "pdftex" } else { "pdflatex" };
    for run in 0..4 {
        let mut cmd = std::process::Command::new(exe);
        if let Some(t) = &texinputs {
            cmd.env("TEXINPUTS", t);
        }
        let st = cmd
            .current_dir(dir)
            .arg(format!("-fmt={fmt}"))
            .arg(format!("-progname={fmt}"))
            .arg("-interaction=nonstopmode")
            .arg(file)
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("cannot run slimtex: {e}"))?;
        let log = std::fs::read_to_string(dir.join(format!("{stem}.log"))).unwrap_or_default();
        let rerun = log.contains("Rerun to get") || log.contains("Label(s) may have changed");
        if !st.success() && !dir.join(format!("{stem}.pdf")).exists() {
            return Err(format!("slimtex failed ({st})"));
        }
        if !rerun || run == 3 {
            break;
        }
    }
    let produced = dir.join(format!("{stem}.pdf"));
    let same = match (produced.canonicalize(), output.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        std::fs::copy(&produced, output)
            .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    }
    Ok(())
}

/// `<output stem>.synctex.gz` next to the PDF (SPEC §9.4). Input files are named as
/// pdflatex names them: relative paths start with `./`.
fn write_synctex(
    output: &Path,
    pages: &[folio_pdf::synctex::SyncPage],
    origins: &folio_doc::OriginMap,
) -> std::io::Result<()> {
    let inputs: Vec<String> = origins
        .files()
        .iter()
        .map(|f| {
            let p = f.path.to_string_lossy();
            let mut rel: &str = &p;
            while let Some(r) = rel.strip_prefix("./") {
                rel = r;
            }
            if f.path.is_absolute() {
                rel.to_string()
            } else {
                format!("./{rel}")
            }
        })
        .collect();
    let resolve = |s: u32| origins.resolve(s).map(|(file, line)| (file + 1, line));
    let text = folio_pdf::synctex::synctex_text(pages, &inputs, &resolve);
    std::fs::write(
        output.with_extension("synctex.gz"),
        folio_pdf::synctex::gzip(text.as_bytes()),
    )
}

/// `TEXINPUTS` for a fallback run in `dir`: `<root>:.:` plus any `TEXINPUTS` already
/// set (an empty entry keeps kpathsea's default path). `None` when `dir` is the root.
fn fallback_texinputs(
    dir: &Path,
    current: Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    let root = std::env::current_dir().ok()?;
    if dir.canonicalize().ok()? == root.canonicalize().ok()? {
        return None;
    }
    let mut t = root.into_os_string();
    t.push(":.:");
    if let Some(c) = current.filter(|c| !c.is_empty()) {
        t.push(c);
    }
    Some(t)
}

/// `folio 0.1.0-alpha.1 (alpha) commit 1a2b3c4d5e6f`: the version, its pre-release
/// channel and the commit it was built from (`build.rs`).
fn version_line() -> String {
    let v = env!("CARGO_PKG_VERSION");
    let channel = ["alpha", "beta", "rc"]
        .into_iter()
        .find(|c| v.split(['-', '+']).nth(1).is_some_and(|p| p.starts_with(c)))
        .map_or(String::new(), |c| format!(" ({c})"));
    format!(
        "folio {v}{channel} commit {}",
        option_env!("FOLIO_GIT_COMMIT").unwrap_or("unknown")
    )
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("doctor") {
        return ExitCode::from(doctor(std::env::args().skip(2)));
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if e.is_empty() {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            eprintln!("fatal: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.version {
        println!("{}", version_line());
        return match data_config(&args.data) {
            Ok(d) => {
                print_trees(&d);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("fatal: {e}");
                ExitCode::from(2)
            }
        };
    }
    let code = run(&args);
    ExitCode::from(code)
}

/// The fallback engine (SPEC §9.3) can run: slimtex exists and a TeX Live with
/// `pdflatex.fmt` is available to it.
fn fallback_engine(d: &Data) -> Result<PathBuf, String> {
    let exe = slimtex_path().ok_or("slimtex was not found (set FOLIO_SLIMTEX)")?;
    if !d.config.system {
        return Err("the system TeX tree is disabled (--no-system-texmf)".into());
    }
    let k = slimtex_kpse::Kpse::with_options(slimtex_kpse::KpseOptions {
        engine: Some("pdftex".into()),
        ..slimtex_kpse::KpseOptions::new("pdflatex")
    });
    if k.cnf_files().is_empty() {
        return Err("no TeX Live installation (texmf.cnf) was found".into());
    }
    if k.find_file("pdflatex.fmt", slimtex_kpse::FileFormat::Fmt)
        .is_none()
    {
        return Err("TeX Live has no pdflatex.fmt format".into());
    }
    Ok(exe)
}

fn print_trees(d: &Data) {
    match (&d.config.bundle, d.source) {
        (Some(p), Some(src)) => {
            let info = folio_data::tree_info(p);
            let get = |k: &str| {
                info.iter()
                    .find(|(a, _)| a == k)
                    .map_or("?", |(_, v)| v.as_str())
                    .to_string()
            };
            println!(
                "data tree: {} (from {src}; folio-data {}, TeX Live {}, {} files)",
                p.display(),
                get("version"),
                get("texlive"),
                get("files")
            );
        }
        _ => println!("data tree: none"),
    }
    for e in &d.config.extra {
        println!("data tree: {} (add-on)", e.display());
    }
    let cnf = folio_data::system_cnf_files();
    if !d.config.system {
        println!("fallback tree: disabled (--no-system-texmf / FOLIO_SYSTEM_TEXMF=never)");
    } else if let Some(c) = cnf.first() {
        println!("fallback tree: TeX Live ({})", c.display());
    } else {
        println!("fallback tree: none (no texmf.cnf found)");
    }
    match fallback_engine(d) {
        Ok(p) => println!("fallback engine: slimtex ({})", p.display()),
        Err(e) => println!("fallback engine: unavailable ({e})"),
    }
}

/// `folio doctor`: the data trees, the fallback engine, and where key files resolve.
fn doctor(args: impl Iterator<Item = String>) -> u8 {
    let mut opts = DataArgs::default();
    let mut it = args;
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--data-dir" => opts.data_dir = it.next().map(PathBuf::from),
            s if s.starts_with("--data-dir=") => {
                opts.data_dir = Some(PathBuf::from(&s["--data-dir=".len()..]));
            }
            "--no-system-texmf" => opts.no_system = true,
            other => {
                eprintln!("fatal: unknown option `{other}`\n{USAGE}");
                return 2;
            }
        }
    }
    let data = match data_config(&opts) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("fatal: {e}");
            return 2;
        }
    };
    println!("{}", version_line());
    print_trees(&data);
    let resolver = folio_layout::KpseResolver::with_config("pdflatex", &data.config, None);
    let search = resolver.search();
    let probes: [(&str, folio_data::FileFormat); 8] = [
        ("cmr10.tfm", folio_data::FileFormat::Tfm),
        ("ec-lmr10.tfm", folio_data::FileFormat::Tfm),
        ("ptmr8r.tfm", folio_data::FileFormat::Tfm),
        ("cmr10.pfb", folio_data::FileFormat::Type1),
        ("pdftex.map", folio_data::FileFormat::FontMap),
        ("hyphen.tex", folio_data::FileFormat::Tex),
        ("t1lmr.fd", folio_data::FileFormat::Tex),
        ("glyphtounicode.tex", folio_data::FileFormat::Tex),
    ];
    let mut ok = true;
    for (n, f) in probes {
        if let Some(p) = search.find(n, f) {
            println!("  {n:<20} {}", p.display());
        } else {
            ok &= n != "cmr10.tfm" && n != "pdftex.map";
            println!("  {n:<20} NOT FOUND");
        }
    }
    let loc = folio_bib::Locator::with_config(&data.config, None);
    if let Some(p) = loc.find_style("plain") {
        println!("  {:<20} {}", "plain.bst", p.display());
    } else {
        println!("  {:<20} NOT FOUND", "plain.bst");
    }
    if ok {
        0
    } else {
        println!("folio cannot typeset documents: no data tree and no TeX Live were found");
        1
    }
}

/// Lookups whose misses are reported by `W0801`: fonts, font definition files and
/// styles (packages and `\IfFileExists` probes miss by design, virtual fonts are
/// optional).
const REPORTED_MISSES: &[&str] = &[
    "tfm", "type1", "enc", "map", "pk", "bst", "truetype", "opentype",
];

/// The `--trace-files` hook, which also collects the misses for `W0801`.
fn trace_hook(
    dest: &TraceTo,
    misses: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
) -> Result<folio_data::Trace, String> {
    use std::io::Write;
    let out: Option<std::sync::Mutex<Box<dyn Write + Send>>> = match dest {
        TraceTo::Off => None,
        TraceTo::Stderr => Some(std::sync::Mutex::new(Box::new(std::io::stderr()))),
        TraceTo::File(p) => {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .map_err(|e| format!("cannot open trace file `{}`: {e}", p.display()))?;
            Some(std::sync::Mutex::new(Box::new(std::io::LineWriter::new(f))))
        }
    };
    Ok(std::sync::Arc::new(move |l: &folio_data::Lookup<'_>| {
        let fd = l.format == "tex"
            && std::path::Path::new(l.name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("fd"));
        if l.path.is_none() && (fd || REPORTED_MISSES.contains(&l.format)) {
            if let Ok(mut m) = misses.lock() {
                m.insert(format!("{} ({})", l.name, l.format));
            }
        }
        if let Some(o) = &out {
            if let Ok(mut w) = o.lock() {
                let _ = writeln!(
                    w,
                    "trace\t{}\t{}\t{}\t{}",
                    l.format,
                    l.name,
                    l.tree.map_or_else(|| "-".to_string(), |t| t.to_string()),
                    l.path
                        .map_or_else(|| "-".into(), |p| p.display().to_string())
                );
            }
        }
    }))
}

struct Timer {
    stages: Vec<(&'static str, Duration)>,
    t: Instant,
}

impl Timer {
    fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        self.stages.push((name, now - self.t));
        self.t = now;
    }
}

#[allow(clippy::too_many_lines)]
fn run(args: &Args) -> u8 {
    let start = Instant::now();
    let mut tm = Timer {
        stages: Vec::new(),
        t: start,
    };
    let renderer = Renderer::for_stderr(args.color);
    let mut sink = DiagSink::new();
    let data = match data_config(&args.data) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("fatal: {e}");
            return 2;
        }
    };
    let misses = std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let trace = match trace_hook(&args.trace, misses.clone()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("fatal: {e}");
            return 2;
        }
    };
    let output = args
        .output
        .clone()
        .unwrap_or_else(|| args.input.with_extension("pdf"));
    let bytes = match std::fs::read(&args.input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("fatal: cannot read `{}`: {e}", args.input.display());
            return 2;
        }
    };
    let name = args.input.to_string_lossy().into_owned();
    // document files: the project root (working directory), then the main file's
    // directory (SPEC §5.8 "Document files"); \input/\include are spliced in before parsing
    let base_dir = folio_doc::SearchDirs::for_main_file(&args.input);
    // where each byte of the parsed text came from, for SyncTeX (SPEC §9.4)
    let mut origins = folio_doc::OriginMap::default();
    let bytes = match std::str::from_utf8(&bytes) {
        Ok(t) => {
            let (t, missing) =
                folio_doc::inline_inputs_mapped(t, &args.input, &base_dir, &mut origins);
            for m in missing {
                sink.emit(Diagnostic::new(
                    codes::DOC_INPUT,
                    format!("input file `{m}` not found; skipped"),
                ));
            }
            t.into_bytes()
        }
        _ => bytes,
    };
    // packages and classes without a native module run in the class-author subset
    // (§5.8). A package run that exceeds the expansion limits is dropped: first the
    // kpathsea packages, then all of them.
    let kpse = std::sync::Arc::new(folio_layout::KpseResolver::with_config(
        "pdflatex",
        &data.config,
        Some(trace.clone()),
    ));
    let oracle = {
        let k = kpse.clone();
        let dir = base_dir.clone();
        folio_syntax::FileOracle(Some(std::sync::Arc::new(move |f: &str| {
            use folio_layout::FileResolver;
            let names = [f.to_string(), format!("{f}.tex")];
            dir.find(&names).is_some()
                || names
                    .iter()
                    .any(|n| k.find(n, folio_layout::FileKind::Tex).is_some())
        })))
    };
    let pre = sink.clone();
    let modes = [
        folio_doc::packages::SpliceMode::All,
        folio_doc::packages::SpliceMode::LocalOnly,
        folio_doc::packages::SpliceMode::None,
    ];
    let mut attempt = None;
    for (mi, mode) in modes.iter().enumerate() {
        let mut s2 = pre.clone();
        let mut sm2 = SourceMap::new();
        let mut stage = folio_doc::origin::Stage::default();
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => {
                let k = kpse.clone();
                let find = move |f: &str| {
                    use folio_layout::FileResolver;
                    k.find(f, folio_layout::FileKind::Tex)
                };
                let (t, spliced) = folio_doc::packages::splice_packages_mapped(
                    t, &base_dir, &find, *mode, &mut stage,
                );
                (t.into_bytes(), spliced)
            }
            Err(_) => (bytes.clone(), Vec::new()),
        };
        let (file, d) = folio_syntax::load_source(&mut sm2, &name, &text.0);
        s2.extend(d);
        let Some(file) = file else {
            eprint!("{}", renderer.render_all(s2.diagnostics(), &sm2));
            return 2;
        };
        let (ast, d) = folio_syntax::parse(&sm2, file);
        s2.extend(d);
        let ex = folio_syntax::expand_with(
            &ast,
            folio_syntax::ExpandOptions {
                file_exists: oracle.clone(),
                ..Default::default()
            },
            &mut s2,
        );
        let blown = s2
            .diagnostics()
            .iter()
            .any(|d| d.code == codes::RECURSION_LIMIT || d.code == codes::EXPANSION_BUDGET);
        if blown && !text.1.is_empty() && mi + 1 < modes.len() {
            let names: Vec<&str> = text.1.iter().map(|p| p.name.as_str()).collect();
            pre_note(&mut sink, &names);
            continue;
        }
        attempt = Some((sm2, file, ex, s2, stage));
        break;
    }
    let Some((sm2, file, ex, s2, stage)) = attempt else {
        return 2;
    };
    origins.push_stage(stage);
    let notes: Vec<Diagnostic> = sink.diagnostics()[pre.len()..].to_vec();
    let sm = sm2;
    sink = s2;
    sink.extend(notes.iter().cloned());
    tm.lap("load+expand");
    let plain = !sm.file(file).text().contains("\\documentclass");
    let engine = if args.fallback == Fallback::Auto && (ex.needs_fallback || plain) {
        match fallback_engine(&data) {
            Ok(e) => Some(e),
            Err(why) => {
                let d = Diagnostic::new(
                    codes::FALLBACK_UNAVAILABLE,
                    format!(
                        "`{name}` needs the slimtex fallback (SPEC §9.3), which is \
                         unavailable: {why}"
                    ),
                );
                // as --fallback=never: the native compile, with this warning
                sink.emit(d.with_note(if plain {
                    "compiling natively as with --fallback=never (plain TeX is outside \
                     folio's language, SPEC §0)"
                } else {
                    "compiling natively as with --fallback=never; the unsupported \
                     constructs are skipped"
                }));
                None
            }
        }
    } else {
        None
    };
    if let Some(engine) = engine {
        let why = if plain {
            "it has no \\documentclass (plain TeX, SPEC §0)".to_string()
        } else {
            let names: Vec<String> = ex
                .unsupported
                .iter()
                .filter(|u| u.package.is_none())
                .take(3)
                .map(|u| format!("`\\{}`", ex.ast.str(u.name)))
                .collect();
            format!(
                "it uses constructs outside folio's language (SPEC §9.3: {})",
                names.join(", ")
            )
        };
        if !args.quiet {
            eprintln!("note: compiling `{name}` with slimtex (--fallback=auto) because {why}");
        }
        let r = run_fallback(&engine, &args.input, &output, plain);
        tm.lap("fallback");
        if args.timings {
            print_timings(&tm, start);
        }
        return match r {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("fatal: {e}");
                2
            }
        };
    }
    let doc = folio_doc::build(
        &ex.ast,
        folio_doc::BuildOptions {
            today: today(),
            sync: args.synctex,
        },
        &mut sink,
    );
    // SPEC §7.1: the bibliography stage runs in process, and the document is built
    // again with the `.bbl` in place of `\bibliography` (as LaTeX reads it there)
    let locator = folio_bib::Locator::with_config(&data.config, Some(trace.clone()));
    let (sm, doc, ex) = match folio_doc::bib::prepare_with(&doc, &base_dir, &locator) {
        Some(bbl) => {
            let mut text = sm.file(file).text().to_string();
            let (a, b) = (bbl.span.0 as usize, bbl.span.1 as usize);
            if a <= b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) {
                origins.push_stage(folio_doc::origin::Stage::replace(
                    text.len(),
                    a..b,
                    bbl.text.len(),
                ));
                text.replace_range(a..b, &bbl.text);
            }
            let mut s3 = pre.clone();
            s3.extend(notes.iter().cloned());
            s3.extend(bbl.diags);
            let mut sm3 = SourceMap::new();
            let (f3, d) = folio_syntax::load_source(&mut sm3, &name, text.as_bytes());
            s3.extend(d);
            let Some(f3) = f3 else {
                eprint!("{}", renderer.render_all(s3.diagnostics(), &sm3));
                return 2;
            };
            let (ast3, d) = folio_syntax::parse(&sm3, f3);
            s3.extend(d);
            let ex3 = folio_syntax::expand_with(
                &ast3,
                folio_syntax::ExpandOptions {
                    file_exists: oracle.clone(),
                    ..Default::default()
                },
                &mut s3,
            );
            let doc3 = folio_doc::build(
                &ex3.ast,
                folio_doc::BuildOptions {
                    today: today(),
                    sync: args.synctex,
                },
                &mut s3,
            );
            sink = s3;
            (sm3, doc3, ex3)
        }
        None => (sm, doc, ex),
    };
    tm.lap("build");
    let kpse = folio_layout::KpseResolver::with_config("pdflatex", &data.config, Some(trace));
    let kpse = if args.hermetic {
        kpse
    } else {
        kpse.with_mktexpk()
    };
    let opts = folio_doc::LayoutOptions {
        dirs: folio_doc::SearchDirs::for_main_file(&args.input),
    };
    let r = folio_doc::fixpoint(&doc, &ex.ast, &kpse, &opts);
    sink.extend(r.laid.diags.iter().cloned());
    tm.lap("layout");
    let pdf_opts = folio_pdf::PdfOptions {
        font_map_cache: !args.hermetic,
        ..folio_pdf::PdfOptions::from_env()
    };
    let pdf = folio_doc::write_pdf_synced(&doc, &r, &kpse, pdf_opts);
    tm.lap("pdf");
    match pdf {
        Ok((bytes, sync)) => {
            if args.synctex {
                if let Err(e) = write_synctex(&output, &sync, &origins) {
                    sink.emit(Diagnostic::new(
                        codes::FILE_TOO_LARGE,
                        format!("cannot write the SyncTeX file: {e}"),
                    ));
                }
            }
            if let Err(e) = std::fs::write(&output, bytes) {
                sink.emit(
                    Diagnostic::new(
                        codes::FILE_TOO_LARGE,
                        format!("cannot write `{}`: {e}", output.display()),
                    )
                    .with_severity(Severity::Fatal),
                );
            }
        }
        Err(e) => sink.emit(
            Diagnostic::new(codes::DOC_FONT, format!("PDF output failed: {e}"))
                .with_severity(Severity::Fatal),
        ),
    }
    let missing: Vec<String> = misses
        .lock()
        .map(|m| m.iter().cloned().collect())
        .unwrap_or_default();
    if !missing.is_empty() {
        let trees = match (&data.config.bundle, kpse.search().has_system()) {
            (Some(b), true) => format!(
                "not in the folio data tree ({}) nor in TeX Live",
                b.display()
            ),
            (Some(b), false) if !data.config.system => format!(
                "not in the folio data tree ({}); the system tree is disabled",
                b.display()
            ),
            (Some(b), false) => format!(
                "not in the folio data tree ({}); no TeX Live installation was found",
                b.display()
            ),
            (None, _) => "not in TeX Live; no folio data tree was found".to_string(),
        };
        sink.emit(
            Diagnostic::new(
                codes::DATA_MISSING,
                format!(
                    "data file(s) not found: {}",
                    missing
                        .iter()
                        .take(8)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .with_note(trees)
            .with_note(
                "install the `folio-fonts-extra` package, or TeX Live (e.g. `apt install \
                 texlive-fonts-recommended texlive-latex-extra`), or name a texmf tree \
                 that has them with --data-dir; `folio doctor` shows the trees in use",
            ),
        );
    }
    let shown: Vec<Diagnostic> = sink
        .diagnostics()
        .iter()
        .filter(|d| !args.quiet || d.is_error())
        .cloned()
        .collect();
    eprint!("{}", renderer.render_all(&shown, &sm));
    if args.timings {
        eprintln!(
            "layout: {} iteration(s){}, {} page(s)",
            r.iterations,
            if r.converged { "" } else { " (not converged)" },
            r.laid.pages.len()
        );
        print_timings(&tm, start);
    }
    let status = sink.exit_status();
    if !args.quiet {
        let (e, w) = (
            sink.count(Severity::Error) + sink.count(Severity::Fatal),
            sink.count(Severity::Warning),
        );
        if e > 0 || w > 0 {
            eprintln!("{name}: {e} error(s), {w} warning(s)");
        }
    }
    status as u8
}

/// Notes that executing these packages blew the expansion limits (§5.8).
fn pre_note(sink: &mut DiagSink, names: &[&str]) {
    sink.emit(Diagnostic::new(
        codes::PACKAGE_CONSTRUCT_SKIPPED,
        format!(
            "executing package(s) {} exceeded the expansion limits; dropped (SPEC §5.8)",
            names.join(", ")
        ),
    ));
}

fn print_timings(tm: &Timer, start: Instant) {
    for (n, d) in &tm.stages {
        eprintln!("timing: {n:<9} {:>9.3} ms", d.as_secs_f64() * 1000.0);
    }
    eprintln!(
        "timing: {:<9} {:>9.3} ms",
        "total",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_000), (2024, 10, 4));
    }
}
