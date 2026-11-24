//! The `folio` command (ROADMAP "CLI contract", SPEC §9.3, §10).
//!
//! ```text
//! folio [options] <doc>.tex
//!   -o <file>               write the PDF to <file> (default: <doc>.pdf next to the input)
//!   --quiet                 print errors only
//!   --timings               print per-stage durations
//!   --fallback=auto|never|pdflatex
//!                           with `auto` (the default), documents that use a SPEC §9.3
//!                           construct are compiled with an installed `pdflatex` when
//!                           there is one; `pdflatex` hands every document to it
//!   --color=auto|always|never
//!   --hermetic              no state outside the build: no mktexpk
//!   --data-dir DIR          the folio data tree (default: $FOLIO_DATA,
//!                           <exe>/../share/folio/texmf, /usr/share/folio/texmf)
//!   --no-system-texmf       don't fall back to an installed TeX Live for data files
//!                           (also FOLIO_SYSTEM_TEXMF=never)
//!   --trace-files[=FILE]    log every data-file lookup (also FOLIO_TRACE_FILES=FILE)
//!   --synctex, -synctex=N   write <output stem>.synctex.gz next to the PDF (SPEC §9.4;
//!                           the fallback engine's own file on a fallback compile)
//!                           (N = 0 turns it off, as in pdflatex)
//! folio doctor [--data-dir DIR] [--no-system-texmf]
//! folio fetch [--lock] <doc>.tex.. | folio fetch --locked
//!                           fetch the data packs documents need (ADR-0013)
//! folio cache list|verify|gc [--all]|dir
//!                           the data-pack cache
//!                           show the data trees and the fallback engine in use
//! ```
//!
//! **Data files (SPEC §8.1, ADR-0010).** Fonts, `.fd` files, patterns, BibTeX styles
//! and executed packages are looked up in the folio data tree first, then in an
//! installed TeX Live (unless `--no-system-texmf`). Without either, the files that
//! are missing are named in warning `W0801`.
//!
//! **External state (ADR-0005).** The libraries are hermetic by default; unless
//! `--hermetic` is given, the CLI opts in to what pdflatex users expect: `mktexpk` for
//! PK fonts that are not installed yet (`KpseResolver::with_mktexpk`), as pdfTeX does.
//!
//! Exit status: 0 (ok), 1 (errors), 2 (fatal).

mod latexmk;
mod packs;

use folio_diag::{codes, ColorChoice, DiagSink, Diagnostic, Renderer, Severity, SourceMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    /// SPEC §9.3 documents go to an installed engine when there is one.
    Auto,
    /// Always compile natively.
    Never,
    /// Every document goes to the installed engine.
    Pdflatex,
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
    /// `--hermetic`: don't opt in to mktexpk (ADR-0005).
    hermetic: bool,
    data: DataArgs,
    /// `--trace-files`.
    trace: TraceTo,
    /// `--synctex` / `-synctex=N` (N ≠ 0).
    synctex: bool,
    version: bool,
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
    let packs = packs::pack_config(bundle.as_deref());
    Ok(Data {
        config: folio_data::DataConfig {
            bundle,
            extra,
            system: !(a.no_system || env_no_system),
            packs,
        },
        source,
    })
}

const USAGE: &str =
    "usage: folio [-o FILE] [--quiet] [--timings] [--fallback=auto|never|pdflatex] \
                     [--color=auto|always|never] [--hermetic] [--data-dir DIR] \
                     [--no-system-texmf] [--trace-files[=FILE]] [--synctex] <doc>.tex
       folio doctor [--data-dir DIR] [--no-system-texmf]
       folio fetch [--lock] <doc>.tex.. | folio fetch --locked
       folio cache list|verify|gc [--all]|dir

Data files are looked up in the folio data tree, the first of: --data-dir DIR,
$FOLIO_DATA, <exe>/../share/folio/texmf, /usr/share/folio/texmf; then in an installed
TeX Live, unless --no-system-texmf (or FOLIO_SYSTEM_TEXMF=never) is given. Files in
neither come from the data packs, fetched on demand into the cache (--offline or
FOLIO_OFFLINE=1 turns fetching off; ADR-0013).";

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut input = None;
    let mut output = None;
    let mut quiet = false;
    let mut timings = false;
    let mut fallback = match std::env::var("FOLIO_FALLBACK").as_deref() {
        Ok("never") => Fallback::Never,
        Ok("pdflatex") => Fallback::Pdflatex,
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
            // read by the pack session (folio-cli/src/packs.rs) like the variable
            "--offline" => std::env::set_var("FOLIO_OFFLINE", "1"),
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
                    "pdflatex" => Fallback::Pdflatex,
                    other => return Err(format!("invalid --fallback value `{other}`")),
                };
            }
            // pdflatex's spelling (`-synctex=1`, what editors pass) and the GNU one
            s if s.trim_start_matches('-') == "synctex" => synctex = true,
            s if s.trim_start_matches('-').starts_with("synctex=") => {
                let v = &s[s.find('=').map_or(s.len(), |i| i + 1)..];
                synctex = match v.parse::<i64>() {
                    Ok(n) => n != 0,
                    Err(_) => return Err(format!("invalid --synctex value `{v}`")),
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
        synctex,
        version,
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

/// The external fallback engine (SPEC §9.3): `pdftex` for plain TeX, else `pdflatex`.
fn engine_name(plain: bool) -> &'static str {
    if plain {
        "pdftex"
    } else {
        "pdflatex"
    }
}

/// The first `name` on `PATH` (`FOLIO_PDFLATEX` overrides `pdflatex`).
fn find_program(name: &str) -> Option<PathBuf> {
    if name == "pdflatex" {
        if let Some(p) = std::env::var_os("FOLIO_PDFLATEX").filter(|p| !p.is_empty()) {
            return Some(PathBuf::from(p));
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Compiles `input` with the external engine (SPEC §9.3): in a temporary output
/// directory, driven by [`latexmk::drive`] (the engine, then the bibliography and index
/// tools the document needs, then reruns while the log asks); the PDF is copied to
/// `output`. Returns what the driver ran.
///
/// The engine runs in the main file's directory; when that is not the working directory
/// (the project root), the root is put first on `TEXINPUTS` (and `BIBINPUTS`/`BSTINPUTS`
/// for BibTeX), so TeX finds the same files as folio (SPEC §5.8 "Document files").
///
/// With `synctex`, the engine runs with `-synctex=1` and its `.synctex.gz` is copied next
/// to `output`, named after it (where viewers look for it).
fn run_fallback(
    exe: &Path,
    input: &Path,
    output: &Path,
    synctex: bool,
) -> Result<latexmk::Report, String> {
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
    let out = std::env::temp_dir().join(format!(
        "folio-fallback-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
    ));
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    // `\include{dir/file}` writes `dir/file.aux` into the output directory
    mirror_dirs(dir, &out, 3);
    let r = fallback_runs(exe, dir, file, &stem, &out, texinputs.as_deref(), synctex)
        .and_then(|rep| {
            std::fs::copy(out.join(format!("{stem}.pdf")), output)
                .map(|_| rep)
                .map_err(|e| format!("cannot write {}: {e}", output.display()))
        })
        .and_then(|rep| {
            if !synctex {
                return Ok(rep);
            }
            let dest = output.with_extension("synctex.gz");
            std::fs::copy(out.join(format!("{stem}.synctex.gz")), &dest)
                .map(|_| rep)
                .map_err(|e| format!("cannot write {}: {e}", dest.display()))
        });
    let _ = std::fs::remove_dir_all(&out);
    r
}

/// Reports a fallback compile (SPEC §9.3): one note naming what the driver ran, a
/// `W0808` warning for the tools it needed that are not installed; the exit status.
fn fallback_done(
    r: Result<latexmk::Report, String>,
    engine: &Path,
    quiet: bool,
    renderer: Renderer,
    sm: &SourceMap,
) -> u8 {
    match r {
        Ok(rep) => {
            let name = engine
                .file_name()
                .map_or_else(|| "pdflatex".into(), |n| n.to_string_lossy().into_owned());
            if !quiet {
                eprintln!("note: the fallback ran {}", rep.summary(&name));
                if !rep.missing.is_empty() {
                    let d = Diagnostic::new(
                        codes::FALLBACK_TOOL_MISSING,
                        format!(
                            "the document needs {}, which {} not installed; its output \
                             lacks what {} would have produced",
                            rep.missing.join(", "),
                            if rep.missing.len() == 1 { "is" } else { "are" },
                            if rep.missing.len() == 1 { "it" } else { "they" },
                        ),
                    );
                    eprint!("{}", renderer.render_all(&[d], sm));
                }
            }
            0
        }
        Err(e) => {
            eprintln!("fatal: {e}");
            2
        }
    }
}

/// Creates in `out` the sub-directories of `dir` (not hidden ones), `depth` levels deep.
fn mirror_dirs(dir: &Path, out: &Path, depth: u32) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        if e.file_type().is_ok_and(|t| t.is_dir()) && !name.to_string_lossy().starts_with('.') {
            let o = out.join(&name);
            if std::fs::create_dir_all(&o).is_ok() {
                mirror_dirs(&e.path(), &o, depth - 1);
            }
        }
    }
}

fn fallback_runs(
    exe: &Path,
    dir: &Path,
    file: &std::ffi::OsStr,
    stem: &str,
    out: &Path,
    texinputs: Option<&std::ffi::OsStr>,
    synctex: bool,
) -> Result<latexmk::Report, String> {
    let name = exe.file_name().map_or_else(
        || exe.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    // the tools run in the output directory and find the databases, styles and index
    // styles next to the document (kpathsea's extra colon keeps the default)
    let docdir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut extra = String::new();
    if texinputs.is_some() {
        if let Ok(root) = std::env::current_dir() {
            extra = format!("{}:", root.display());
        }
    }
    let _ = write!(extra, "{}:", docdir.display());
    let job = latexmk::Job {
        dir,
        out,
        stem,
        tool_env: ["BIBINPUTS", "BSTINPUTS", "INDEXSTYLE"]
            .iter()
            .map(|k| ((*k).to_string(), Some(std::ffi::OsString::from(&extra))))
            .collect(),
        bib_hint: None,
    };
    let mut engine = || {
        let mut cmd = std::process::Command::new(exe);
        if let Some(t) = texinputs {
            cmd.env("TEXINPUTS", t);
        }
        if synctex {
            cmd.arg("-synctex=1");
        }
        cmd.current_dir(dir)
            .arg("-interaction=nonstopmode")
            .arg(format!("-output-directory={}", out.display()))
            .arg(file);
        cmd
    };
    let mut spawn_err = None;
    let mut exec = |step: &latexmk::Step, cmd: &mut std::process::Command| {
        let st = cmd
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match st {
            Ok(s) if s.success() => latexmk::Outcome::Ok,
            // a tool that cannot be spawned fails; an engine that cannot stops the driver
            Err(e) if matches!(step, latexmk::Step::Engine(_)) => {
                spawn_err = Some(format!("cannot run {name}: {e}"));
                latexmk::Outcome::Stop
            }
            _ => latexmk::Outcome::Failed,
        }
    };
    let rep = latexmk::drive(&job, &mut engine, &mut exec);
    if let Some(e) = spawn_err {
        return Err(e);
    }
    if !out.join(format!("{stem}.pdf")).exists() {
        return Err(format!("{name} failed and wrote no PDF"));
    }
    Ok(rep)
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
    match std::env::args().nth(1).as_deref() {
        Some("doctor") => return ExitCode::from(doctor(std::env::args().skip(2))),
        Some("fetch") => return ExitCode::from(packs::fetch_cmd(std::env::args().skip(2))),
        Some("cache") => return ExitCode::from(packs::cache_cmd(std::env::args().skip(2))),
        _ => {}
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
    // data packs (ADR-0013): a run that misses packs returns RETRY; they are fetched
    // and the document is compiled again
    let mut code = run(&args);
    while code == packs::RETRY {
        packs::fetch_pending();
        code = run(&args);
    }
    ExitCode::from(code)
}

/// The fallback engine (SPEC §9.3): the installed `pdflatex` (`pdftex` for plain TeX).
fn fallback_engine(plain: bool) -> Result<PathBuf, String> {
    let name = engine_name(plain);
    find_program(name).ok_or_else(|| format!("no `{name}` was found on PATH"))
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
    } else if folio_data::system_available() {
        println!("fallback tree: TeX Live (through kpsewhich; no texmf.cnf found)");
    } else {
        println!("fallback tree: none (no texmf.cnf found)");
    }
    match fallback_engine(false) {
        Ok(p) => println!("fallback engine: pdflatex ({})", p.display()),
        Err(e) => println!("fallback engine: unavailable ({e})"),
    }
    packs::print_status(d.config.packs.as_ref());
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

/// The last `.bbl` computed for a speculation and its request (keys, style, databases).
type BblMemo = (
    Vec<String>,
    Option<String>,
    Vec<String>,
    folio_doc::bib::BblSplice,
);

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
        // an 8-bit (latin1) source is read as ISO 8859-1 (SPEC §2.1)
        Ok(b) => folio_doc::decode_source(&b).into_owned().into_bytes(),
        Err(e) => {
            eprintln!("fatal: cannot read `{}`: {e}", args.input.display());
            return 2;
        }
    };
    let name = args.input.to_string_lossy().into_owned();
    // document files: the project root (working directory), then the main file's
    // directory (SPEC §5.8 "Document files"); \input/\include are spliced in before parsing
    let base_dir = folio_doc::SearchDirs::for_main_file(&args.input);
    // with --synctex: where each byte of the parsed text came from (SPEC §9.4)
    let mut origins = None;
    let bytes = match std::str::from_utf8(&bytes) {
        Ok(t) if folio_doc::has_inputs(t) => {
            let job = args
                .input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (spliced, missing, map) = folio_doc::inline_inputs_mapped(t, &base_dir, &job);
            for m in missing {
                sink.emit(Diagnostic::new(
                    codes::DOC_INPUT,
                    format!("input file `{m}` not found; skipped"),
                ));
            }
            if args.synctex {
                origins = Some(folio_doc::OriginMap::new(&args.input, t, map));
            }
            spliced.into_bytes()
        }
        _ => {
            if args.synctex {
                origins = Some(folio_doc::OriginMap::new(
                    &args.input,
                    &String::from_utf8_lossy(&bytes),
                    folio_diag::SpliceMap::default(),
                ));
            }
            bytes
        }
    };
    // packages and classes without a native module run in the class-author subset
    // (§5.8). A package run that exceeds the expansion limits is dropped: first the
    // kpathsea packages, then all of them.
    // one search for the whole run: every stage shares its `ls-R` databases (SPEC §8.1)
    let search = folio_data::Search::new("pdflatex", &data.config).with_trace(Some(trace.clone()));
    let kpse = std::sync::Arc::new(folio_layout::KpseResolver::from_search(search.clone()));
    {
        // the `ls-R` databases are read while the document is parsed (SPEC §8.1); after
        // `from_search`, whose `kpse_init_prog` the trees' configuration reads
        let s = search.clone();
        let _ = std::thread::Builder::new().spawn(move || s.preload());
    }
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
    // SPEC §7.1 "Speculation": the `.bbl` of the request the source text shows is spliced
    // in before the first build, which confirms it; when it does not, the document is
    // read again without it and built twice as usual
    let locator = folio_bib::Locator::from_search(search.for_program("bibtex"));
    let job = std::path::Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut speculate = std::env::var_os("FOLIO_DBG_NO_BIB_GUESS").is_none();
    // the keys a first speculative build cited, for a second one
    let mut cites_hint: Option<Vec<String>> = None;
    // the last `.bbl` computed and its request (keys, style, databases): the attempts
    // with fewer packages executed make the same request
    let mut memo: Option<BblMemo> = None;
    let (sm, file, ex, doc, pkg_map, notes, class_note, index_style, guessed_bbl, spec_map) = loop {
        sink = pre.clone();
        let modes = [
            folio_doc::packages::SpliceMode::All,
            folio_doc::packages::SpliceMode::LocalOnly,
            folio_doc::packages::SpliceMode::None,
        ];
        let mut attempt = None;
        // the text of a discarded attempt and where its limit error stopped it
        let mut doomed: Option<(Vec<u8>, usize)> = None;
        for (mi, mode) in modes.iter().enumerate() {
            let mut s2 = pre.clone();
            let mut sm2 = SourceMap::new();
            let text = match std::str::from_utf8(&bytes) {
                Ok(t) => {
                    let k = kpse.clone();
                    let find = move |f: &str| {
                        use folio_layout::FileResolver;
                        k.find(f, folio_layout::FileKind::Tex)
                    };
                    // the distributed file a local copy of a native class is compared with
                    // (SPEC §5.8 "Local copies of native classes")
                    let installed = |f: &str| search.find_installed(f, folio_data::FileFormat::Tex);
                    let (t, spliced, map) = folio_doc::packages::splice_packages_installed(
                        t, &base_dir, &find, &installed, *mode,
                    );
                    (t.into_bytes(), spliced, map)
                }
                Err(_) => (bytes.clone(), Vec::new(), folio_diag::SpliceMap::default()),
            };
            let mut text = text;
            let mut guessed = None;
            let mut install = None;
            // the speculative `.bbl`'s own map and where it went, for SyncTeX (SPEC §9.4)
            let mut spec_map = None;
            if let Some((g, bbl)) = speculate
                .then(|| {
                    std::str::from_utf8(&text.0)
                        .ok()
                        .and_then(folio_doc::bib::guess)
                })
                .flatten()
                .and_then(|mut g| {
                    if let Some(c) = &cites_hint {
                        g.request.cites.clone_from(c);
                    }
                    let r = &g.request;
                    let bbl = match &memo {
                        Some((c, st, f, b)) if *c == r.cites && *st == g.style && *f == r.files => {
                            b.clone()
                        }
                        _ => {
                            let b = folio_doc::bib::prepare_guess(&g, &base_dir, &locator, &job)?;
                            memo = Some((
                                r.cites.clone(),
                                g.style.clone(),
                                r.files.clone(),
                                b.clone(),
                            ));
                            b
                        }
                    };
                    Some((g, bbl))
                })
            {
                // the `.bbl` right after its `\bibliography`, which stays (it records the
                // request the build confirms)
                let at = g.request.span.map_or(0, |s| s.1 as usize);
                let region = folio_doc::bib::contain(&bbl.text);
                let mut bmap = folio_diag::SpliceMap::default();
                bmap.copy(0, at, 0);
                let f = bmap.add_file(
                    format!("{}.bbl", name.trim_end_matches(".tex")),
                    region.clone(),
                );
                let mut inner = folio_diag::SpliceMap::default();
                inner.copy(0, region.len(), 0);
                bmap.nested(at, f, inner);
                bmap.copy(at + region.len(), text.0.len() - at, at);
                text.0.splice(at..at, region.bytes());
                install = Some(bmap.compose(&text.2));
                spec_map = Some((bmap, at));
                guessed = Some((g, bbl));
                tm.lap("bib");
            }
            // an attempt with the text of the previous one up to where that one's limit
            // error stopped it stops there too: it is not run again
            let discard = !text.1.is_empty() && mi + 1 < modes.len();
            if let Some((prev, at)) = &doomed {
                if discard && text.0.get(..*at) == prev.get(..*at) {
                    let names: Vec<&str> = text.1.iter().map(|p| p.name.as_str()).collect();
                    pre_note(&mut sink, &names);
                    continue;
                }
            }
            let (file, d) = folio_syntax::load_source(&mut sm2, &name, &text.0);
            s2.extend(d);
            let Some(file) = file else {
                eprint!("{}", renderer.render_all(s2.diagnostics(), &sm2));
                return 2;
            };
            // diagnostics in package text name the package file and line (A2)
            if !text.1.is_empty() || install.is_some() {
                if let Ok(parent) = std::str::from_utf8(&bytes) {
                    install
                        .as_ref()
                        .unwrap_or(&text.2)
                        .install(&mut sm2, file, (&name, parent));
                }
            }
            let (ast, d) = folio_syntax::parse(&sm2, file);
            s2.extend(d);
            let ex = folio_syntax::expand_with(
                &ast,
                folio_syntax::ExpandOptions {
                    file_exists: oracle.clone(),
                    // an attempt that a limit error discards stops there
                    stop_at_limit: discard,
                    ..Default::default()
                },
                &mut s2,
            );
            // the parse tree is not needed any more: freed while the work goes on
            let _ = std::thread::Builder::new().spawn(move || drop(ast));
            let blown = s2
                .diagnostics()
                .iter()
                .any(|d| d.code == codes::RECURSION_LIMIT || d.code == codes::EXPANSION_BUDGET);
            if blown && discard {
                let names: Vec<&str> = text.1.iter().map(|p| p.name.as_str()).collect();
                pre_note(&mut sink, &names);
                doomed = ex.stopped_at.map(|at| (text.0, at as usize));
                continue;
            }
            attempt = Some((sm2, file, ex, s2, text.2, guessed, spec_map));
            break;
        }
        let Some((sm2, file, ex, s2, pkg_map, guessed, spec_map)) = attempt else {
            return 2;
        };
        let notes: Vec<Diagnostic> = sink.diagnostics()[pre.len()..].to_vec();
        let sm = sm2;
        sink = s2;
        sink.extend(notes.iter().cloned());
        tm.lap("load+expand");
        // constructs outside folio's language in the `.bbl` must not decide the fallback
        if guessed.is_some() && ex.needs_fallback && args.fallback == Fallback::Auto {
            speculate = false;
            continue;
        }
        // plain TeX: the main file names no class (an executed class's `\LoadClass` is not
        // a `\documentclass` of the spliced text)
        let main_class = folio_doc::support::named_class(&String::from_utf8_lossy(&bytes));
        let plain = main_class.is_none();
        // SPEC §9.3: a class folio can neither lay out natively nor execute whole
        let class_gap = match folio_doc::support::class_support(&ex, main_class.as_deref()) {
            folio_doc::support::ClassSupport::Unsupported(u) => Some(u.describe()),
            _ => None,
        };
        let wants = match args.fallback {
            Fallback::Never => false,
            Fallback::Auto => ex.needs_fallback || plain || class_gap.is_some(),
            Fallback::Pdflatex => true,
        };
        let engine = if wants {
            match fallback_engine(plain) {
                Ok(e) => Some(e),
                Err(why) if args.fallback == Fallback::Pdflatex => {
                    eprintln!("fatal: --fallback=pdflatex: {why}");
                    return 2;
                }
                Err(why) => {
                    let d = Diagnostic::new(
                        codes::FALLBACK_UNAVAILABLE,
                        format!(
                            "`{name}` needs the fallback engine (SPEC §9.3), which is \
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
            let why = if args.fallback == Fallback::Pdflatex {
                "of --fallback=pdflatex".to_string()
            } else if plain {
                "it has no \\documentclass (plain TeX, SPEC §0)".to_string()
            } else if let (Some(gap), false) = (&class_gap, ex.needs_fallback) {
                format!("its {gap} (SPEC §9.3)")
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
                eprintln!(
                    "note: compiling `{name}` with {} (SPEC §9.3) because {why}",
                    engine.display()
                );
            }
            let r = run_fallback(&engine, &args.input, &output, args.synctex);
            tm.lap("fallback");
            if args.timings {
                print_timings(&tm, start);
            }
            return fallback_done(r, &engine, args.quiet, renderer, &sm);
        }
        // compiled natively anyway (--fallback=never, or no engine): say so (SPEC §9.3)
        let class_note = class_gap.map(|gap| {
            Diagnostic::new(codes::UNSUPPORTED_CLASS, gap).with_note(
                "the native output approximates the class; `--fallback=auto` with pdflatex \
             installed compiles it with the class's own layout",
            )
        });
        sink.extend(class_note.iter().cloned());
        // the index entries' special characters: the document's `<jobname>.ist`, as its
        // makeindex run would read it (SPEC §7, D-084)
        let index_style = args
            .input
            .file_stem()
            .and_then(|s| base_dir.find(&[&format!("{}.ist", s.to_string_lossy())]))
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| folio_doc::IndexStyle::parse(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        let doc = folio_doc::build(
            &ex.ast,
            folio_doc::BuildOptions {
                today: today(),
                index_style,
                bbl_after: guessed.as_ref().and_then(|(g, _)| g.request.span),
                sync: args.synctex,
            },
            &mut sink,
        );
        tm.lap("build");
        if let Some((g, _)) = &guessed {
            if !folio_doc::bib::confirms(g, &doc) {
                // once more with the keys this build cited, if the rest of the request is
                // the guessed one; else the usual two builds
                speculate = cites_hint.is_none() && folio_doc::bib::confirms_but_keys(g, &doc);
                cites_hint = Some(doc.settings.bib.cites.clone());
                continue;
            }
        }
        break (
            sm,
            file,
            ex,
            doc,
            pkg_map,
            notes,
            class_note,
            index_style,
            guessed.map(|(_, b)| b),
            spec_map,
        );
    };
    if let Some(o) = origins.as_mut() {
        o.push_stage(pkg_map.clone(), None);
        if let Some((m, at)) = &spec_map {
            // the speculative `.bbl` stands for its `\bibliography`
            o.push_stage(m.clone(), Some(*at));
        }
    }
    // SPEC §7.1: the bibliography stage runs in process, and the document is built
    // again with the `.bbl` in place of `\bibliography` (as LaTeX reads it there),
    // unless the speculative `.bbl` is in place already
    let bib = match guessed_bbl {
        Some(bbl) => {
            sink.extend(bbl.diags);
            None
        }
        None => folio_doc::bib::prepare_job(&doc, &base_dir, &locator, &job),
    };
    let (sm, doc, ex) = match bib {
        Some(bbl) => {
            let mut text = sm.file(file).text().to_string();
            // the first build only located the bibliography: free it (and its AST)
            // before the second one, so a long document is not held twice
            drop((sm, doc, ex));
            let (a, b) = (bbl.span.0 as usize, bbl.span.1 as usize);
            let mut bmap = folio_diag::SpliceMap::default();
            if a <= b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) {
                // the `.bbl` is a contained region (SPEC §10): an error in it ends at its
                // end and never reaches the rest of the document
                let region = folio_doc::bib::contain(&bbl.text);
                bmap.copy(0, a, 0);
                let f = bmap.add_file(
                    format!("{}.bbl", name.trim_end_matches(".tex")),
                    region.clone(),
                );
                let mut inner = folio_diag::SpliceMap::default();
                inner.copy(0, region.len(), 0);
                bmap.nested(a, f, inner);
                bmap.copy(a + region.len(), text.len() - b, b);
                text.replace_range(a..b, &region);
                if let Some(o) = origins.as_mut() {
                    // the `.bbl` stands for its `\bibliography`
                    o.push_stage(bmap.clone(), Some(a));
                }
            }
            let mut s3 = pre.clone();
            s3.extend(notes.iter().cloned());
            s3.extend(class_note.iter().cloned());
            s3.extend(bbl.diags);
            let mut sm3 = SourceMap::new();
            let (f3, d) = folio_syntax::load_source(&mut sm3, &name, text.as_bytes());
            s3.extend(d);
            let Some(f3) = f3 else {
                eprint!("{}", renderer.render_all(s3.diagnostics(), &sm3));
                return 2;
            };
            if let Ok(parent) = std::str::from_utf8(&bytes) {
                bmap.compose(&pkg_map)
                    .install(&mut sm3, f3, (&name, parent));
            }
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
            drop(ast3);
            let doc3 = folio_doc::build(
                &ex3.ast,
                folio_doc::BuildOptions {
                    today: today(),
                    index_style,
                    bbl_after: None,
                    sync: args.synctex,
                },
                &mut s3,
            );
            sink = s3;
            tm.lap("bib+build");
            (sm3, doc3, ex3)
        }
        None => (sm, doc, ex),
    };
    let kpse = folio_layout::KpseResolver::from_search(search);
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
    // SPEC §9.3/§10: errors never discard the document. A body with text that still
    // comes out without a page is a folio bug: the fallback engine takes it if it can.
    if r.laid.pages.is_empty() && body_has_text(&String::from_utf8_lossy(&bytes)) {
        if args.fallback == Fallback::Auto {
            if let Ok(engine) = fallback_engine(false) {
                if !args.quiet {
                    eprintln!(
                        "note: compiling `{name}` with {} (SPEC §9.3) because the native output \
                         has no page",
                        engine.display()
                    );
                }
                let r = run_fallback(&engine, &args.input, &output, args.synctex);
                return fallback_done(r, &engine, args.quiet, renderer, &sm);
            }
        }
        sink.emit(Diagnostic::new(
            codes::EMPTY_OUTPUT,
            format!("`{name}` has body text but the native output has no page"),
        ));
    }
    let pdf_opts = folio_pdf::PdfOptions::from_env();
    let pdf = if args.synctex {
        folio_doc::write_pdf_synced(&doc, &r, &kpse, pdf_opts).map(|(p, s)| (p, Some(s)))
    } else {
        folio_doc::write_pdf_with(&doc, &r, &kpse, pdf_opts).map(|p| (p, None))
    };
    tm.lap("pdf");
    packs::set_quiet(args.quiet);
    if let Some(c) = packs::after_compile(kpse.search(), &mut sink) {
        return c; // packs to fetch first: this run's output is dropped
    }
    match pdf {
        Ok((bytes, sync)) => {
            if let (Some(pages), Some(origins)) = (sync, &origins) {
                if let Err(e) = write_synctex(&output, &pages, origins) {
                    sink.emit(
                        Diagnostic::new(
                            codes::FILE_TOO_LARGE,
                            format!("cannot write the SyncTeX file: {e}"),
                        )
                        .with_severity(Severity::Warning),
                    );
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
            "layout: {} iteration(s) ({} run){}, {} page(s)",
            r.iterations,
            r.layouts,
            if r.converged { "" } else { " (not converged)" },
            r.laid.pages.len()
        );
        print_timings(&tm, start);
    }
    // the process ends after this: the OS takes back the document, its AST and the
    // layout at once, which freeing them node by node would spend a few percent on
    std::mem::forget((r, doc, ex));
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

/// `true` if the text between `\begin{document}` and `\end{document}` has a letter
/// outside comments and command names (SPEC §10: such a document has a page).
fn body_has_text(src: &str) -> bool {
    let Some(b) = src.find("\\begin{document}") else {
        return false;
    };
    let body = &src[b + "\\begin{document}".len()..];
    let body = body.find("\\end{document}").map_or(body, |e| &body[..e]);
    for line in body.lines() {
        let mut prev_backslash = false;
        let mut in_name = false;
        for c in line.chars() {
            if c == '%' && !prev_backslash {
                break;
            }
            if prev_backslash {
                in_name = c.is_alphabetic();
                prev_backslash = false;
                continue;
            }
            if c == '\\' {
                prev_backslash = true;
                continue;
            }
            if in_name && c.is_alphabetic() {
                continue;
            }
            in_name = false;
            if c.is_alphabetic() {
                return true;
            }
        }
    }
    false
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
