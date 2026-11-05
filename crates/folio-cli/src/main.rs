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
//! ```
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
struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
    quiet: bool,
    timings: bool,
    fallback: Fallback,
    color: ColorChoice,
    /// `--hermetic`: don't opt in to the font-map cache and mktexpk (ADR-0005).
    hermetic: bool,
}

const USAGE: &str = "usage: folio [-o FILE] [--quiet] [--timings] [--fallback=auto|never] \
                     [--color=auto|always|never] [--hermetic] <doc>.tex";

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
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--output" => {
                output = Some(PathBuf::from(it.next().ok_or("`-o` needs a file name")?));
            }
            "-q" | "--quiet" => quiet = true,
            "--timings" => timings = true,
            "--hermetic" => hermetic = true,
            "-h" | "--help" => return Err(String::new()),
            "--version" | "-V" => {
                println!("folio {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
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
    let input = input.ok_or("no input file")?;
    Ok(Args {
        input,
        output,
        quiet,
        timings,
        fallback,
        color,
        hermetic,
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
fn run_fallback(input: &Path, output: &Path, plain: bool) -> Result<(), String> {
    let exe = slimtex_path().ok_or("slimtex was not found (set FOLIO_SLIMTEX)")?;
    let dir = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = input.file_name().ok_or("bad input path")?;
    let stem = input
        .file_stem()
        .ok_or("bad input path")?
        .to_string_lossy()
        .into_owned();
    let fmt = if plain { "pdftex" } else { "pdflatex" };
    for run in 0..4 {
        let st = std::process::Command::new(&exe)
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

fn main() -> ExitCode {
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
    let code = run(&args);
    ExitCode::from(code)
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
    // \input/\include are spliced in before parsing (SPEC §5.8)
    let base_dir = args
        .input
        .parent()
        .map(Path::to_path_buf)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."));
    let bytes = match std::str::from_utf8(&bytes) {
        Ok(t) if t.contains("\\input") || t.contains("\\include") => {
            let (t, missing) = folio_doc::inline_inputs(t, &base_dir);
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
    let kpse = std::sync::Arc::new(folio_layout::KpseResolver::new("pdflatex"));
    let oracle = {
        let k = kpse.clone();
        let dir = base_dir.clone();
        folio_syntax::FileOracle(Some(std::sync::Arc::new(move |f: &str| {
            use folio_layout::FileResolver;
            [f.to_string(), format!("{f}.tex")]
                .iter()
                .any(|n| dir.join(n).is_file() || k.find(n, folio_layout::FileKind::Tex).is_some())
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
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => {
                let k = kpse.clone();
                let find = move |f: &str| {
                    use folio_layout::FileResolver;
                    k.find(f, folio_layout::FileKind::Tex)
                };
                let (t, spliced) = folio_doc::packages::splice_packages(t, &base_dir, &find, *mode);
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
        attempt = Some((sm2, file, ex, s2));
        break;
    }
    let Some((sm2, file, ex, s2)) = attempt else {
        return 2;
    };
    let notes: Vec<Diagnostic> = sink.diagnostics()[pre.len()..].to_vec();
    let sm = sm2;
    sink = s2;
    sink.extend(notes.iter().cloned());
    tm.lap("load+expand");
    let plain = !sm.file(file).text().contains("\\documentclass");
    if args.fallback == Fallback::Auto && (ex.needs_fallback || plain) {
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
        let r = run_fallback(&args.input, &output, plain);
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
        folio_doc::BuildOptions { today: today() },
        &mut sink,
    );
    // SPEC §7.1: the bibliography stage runs in process, and the document is built
    // again with the `.bbl` in place of `\bibliography` (as LaTeX reads it there)
    let (sm, doc, ex) = match folio_doc::bib::prepare(&doc, &base_dir) {
        Some(bbl) => {
            let mut text = sm.file(file).text().to_string();
            let (a, b) = (bbl.span.0 as usize, bbl.span.1 as usize);
            if a <= b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) {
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
                folio_doc::BuildOptions { today: today() },
                &mut s3,
            );
            sink = s3;
            (sm3, doc3, ex3)
        }
        None => (sm, doc, ex),
    };
    tm.lap("build");
    let kpse = if args.hermetic {
        folio_layout::KpseResolver::new("pdflatex")
    } else {
        folio_layout::KpseResolver::new("pdflatex").with_mktexpk()
    };
    let base_dir = args
        .input
        .parent()
        .map(Path::to_path_buf)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("."));
    let opts = folio_doc::LayoutOptions { base_dir };
    let r = folio_doc::fixpoint(&doc, &ex.ast, &kpse, &opts);
    sink.extend(r.laid.diags.iter().cloned());
    tm.lap("layout");
    let pdf_opts = folio_pdf::PdfOptions {
        font_map_cache: !args.hermetic,
        ..folio_pdf::PdfOptions::from_env()
    };
    let pdf = folio_doc::write_pdf_with(&doc, &r, &kpse, pdf_opts);
    tm.lap("pdf");
    match pdf {
        Ok(bytes) => {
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
