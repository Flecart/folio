//! The latexmk-like driver of the §9.3 fallback (SPEC §9.3 "The fallback driver"): runs
//! the engine, decides from its `.log`/`.aux`/`.bcf` and the files it wrote which tools
//! the document needs (bibtex or biber, makeindex per `.idx` with its style and the
//! options of the document's own `\write18` index runs, makeglossaries or memoir's
//! `.glo`, nomencl's `.nlo`), runs them, and reruns the engine while its log asks
//! (bounded by [`MAX_RUNS`]).
//!
//! One file, two users, so the fallback and the corpus references cannot drift: the CLI
//! (`main.rs::run_fallback`, output in a temporary directory) and `cargo xtask corpus
//! build-ref` (in place; `xtask/src/corpus/mod.rs` mounts this file with `#[path]`).
//! The caller builds the engine command (its flags, `-output-directory`, `TEXINPUTS`)
//! and executes every command through [`drive`]'s `exec` callback (plain `status()` in
//! the CLI, the timeout and RSS meter in xtask); this file only decides. It does not
//! copy the PDF or report diagnostics: the caller does, from the [`Report`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The engine runs at most this many times (the first, then reruns after the tools and
/// while the log asks).
pub const MAX_RUNS: u32 = 5;

/// What one command of the driver is, for the caller's log names.
#[derive(Clone, Debug)]
#[allow(dead_code)] // keep: the fields name xtask's log files; the CLI only matches the kind
pub enum Step {
    /// The engine's run `n` (from 1).
    Engine(u32),
    /// A tool: its label (`bibtex`, `makeindex main.idx`, ..) and its index in this
    /// round of tools after engine run `run`.
    Tool {
        label: String,
        run: u32,
        index: usize,
    },
}

/// How a command ended, as the caller's `exec` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It ran and exited 0.
    Ok,
    /// It ran and failed (non-zero exit or a signal).
    Failed,
    /// It could not be run or timed out: the driver stops.
    Stop,
}

/// One driver job.
pub struct Job<'a> {
    /// The directory the engine runs in (the main file's).
    pub dir: &'a Path,
    /// Where the engine writes its `.log`/`.aux`/`.pdf` (`dir` itself for an in-place
    /// build); the tools run here.
    pub out: &'a Path,
    /// The job name (the main file without `.tex`).
    pub stem: &'a str,
    /// Environment for the tools (`BIBINPUTS`, `BSTINPUTS`, `INDEXSTYLE`, ..; `None`
    /// removes a variable); the directories of `BIBINPUTS` are also where databases
    /// are looked for.
    pub tool_env: Vec<(String, Option<OsString>)>,
    /// What a source scan guessed for the bibliography: `none` (a shipped `.bbl`
    /// only: never run a bibliography tool), `bibtex`/`biber` (run it after the first
    /// run even when the files do not ask), or nothing.
    pub bib_hint: Option<&'a str>,
}

/// What the driver did.
#[derive(Debug, Default)]
pub struct Report {
    /// Engine runs.
    pub runs: u32,
    /// Tools run, in order, with whether each exited 0.
    pub tools: Vec<(String, bool)>,
    /// Tools the document needed that are not on `PATH`.
    pub missing: Vec<String>,
    /// The last engine run's outcome.
    pub last: Option<Outcome>,
}

impl Report {
    /// One line for the user: `pdflatex ×3, bibtex, makeindex main.idx`.
    #[must_use]
    pub fn summary(&self, engine: &str) -> String {
        let mut s = format!("{engine} ×{}", self.runs);
        for (t, ok) in &self.tools {
            s.push_str(", ");
            s.push_str(t);
            if !ok {
                s.push_str(" (failed)");
            }
        }
        s
    }
}

/// Runs `job`: `engine()` builds a fresh engine command for each run; `exec` runs a
/// command (engine or tool) and says how it ended.
pub fn drive(
    job: &Job<'_>,
    engine: &mut dyn FnMut() -> Command,
    exec: &mut dyn FnMut(&Step, &mut Command) -> Outcome,
) -> Report {
    let mut rep = Report::default();
    loop {
        rep.runs += 1;
        let run = rep.runs;
        let outcome = exec(&Step::Engine(run), &mut engine());
        rep.last = Some(outcome);
        if outcome == Outcome::Stop {
            break;
        }
        let log = text(&job.out.join(format!("{}.log", job.stem)));
        let mut tools = Vec::new();
        if run == 1 {
            if let Some(t) = bib_tool(job) {
                tools.push(t);
            }
        }
        if run <= 2 {
            tools.extend(index_tools(job, &log));
        }
        let mut ran_tool = false;
        let mut halted = false;
        for (index, (label, mut cmd)) in tools.into_iter().enumerate() {
            let prog = cmd.get_program().to_string_lossy().into_owned();
            if which(&prog).is_none() {
                if !rep.missing.contains(&prog) {
                    rep.missing.push(prog);
                }
                continue;
            }
            cmd.current_dir(job.out);
            apply_env(&mut cmd, &job.tool_env);
            let step = Step::Tool {
                label: label.clone(),
                run,
                index,
            };
            let o = exec(&step, &mut cmd);
            ran_tool = true;
            if run == 1 || !rep.tools.iter().any(|(l, _)| *l == label) {
                rep.tools.push((label, o == Outcome::Ok));
            }
            if o == Outcome::Stop {
                halted = true;
                break;
            }
        }
        if halted || !wants_rerun(&log, ran_tool, run) || run >= MAX_RUNS {
            break;
        }
    }
    rep
}

/// The log asks for another run, or a tool ran (its output is read by the next run),
/// or references are undefined (early runs only).
fn wants_rerun(log: &str, ran_tool: bool, run: u32) -> bool {
    const ASKS: &[&str] = &[
        "Rerun to get", // keep: LaTeX's labels, rerunfilecheck, hyperref's outlines
        "Please rerun",
        "Rerun LaTeX",
        "Please (re)run Biber",
        "run Biber on the file",
    ];
    ASKS.iter().any(|m| log.contains(m))
        || ((ran_tool || log.contains("There were undefined references")) && run < 3)
}

/// The bibliography tool after the first run: biber when a `.bcf` was written, bibtex
/// when the `.aux` names databases; none when a database cannot be found and the
/// document ships its `.bbl` (an arXiv source: the tool would overwrite it with an
/// empty one), or when the hint says `none`.
fn bib_tool(job: &Job<'_>) -> Option<(String, Command)> {
    if job.bib_hint == Some("none") {
        return None;
    }
    let stem = job.stem;
    let bcf = job.out.join(format!("{stem}.bcf"));
    let aux = text(&job.out.join(format!("{stem}.aux")));
    let (tool, dbs) = if bcf.is_file() {
        ("biber", bcf_sources(&text(&bcf)))
    } else if let Some(dbs) = aux_bibdata(&aux) {
        ("bibtex", dbs)
    } else {
        match job.bib_hint {
            Some(t @ ("bibtex" | "biber")) => {
                (if t == "biber" { "biber" } else { "bibtex" }, Vec::new())
            }
            _ => return None,
        }
    };
    let shipped = job.dir.join(format!("{stem}.bbl")).is_file()
        || job.out.join(format!("{stem}.bbl")).is_file();
    if shipped
        && dbs
            .iter()
            .any(|d| !database_found(job, d, tool == "bibtex"))
    {
        return None;
    }
    let mut c = Command::new(tool);
    c.arg(stem);
    Some((tool.to_string(), c))
}

/// The databases of `\bibdata{a,b}` in an `.aux`, `None` without one.
fn aux_bibdata(aux: &str) -> Option<Vec<String>> {
    let mut found = None;
    for l in aux.lines() {
        if let Some(rest) = l.trim_start().strip_prefix("\\bibdata{") {
            let list = rest.split('}').next().unwrap_or("");
            let v: &mut Vec<String> = found.get_or_insert_with(Vec::new);
            v.extend(
                list.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            );
        }
    }
    found
}

/// The file data sources of a biblatex `.bcf` (`<bcf:datasource type="file" ..>x</..>`).
fn bcf_sources(bcf: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut rest = bcf;
    while let Some(i) = rest.find("<bcf:datasource") {
        rest = &rest[i..];
        let Some(gt) = rest.find('>') else { break };
        let head = &rest[..gt];
        let body = &rest[gt + 1..];
        let Some(end) = body.find("</bcf:datasource>") else {
            break;
        };
        if head.contains("type=\"file\"") {
            let name = body[..end].trim();
            if !name.is_empty() && !name.contains("://") {
                v.push(name.to_string());
            }
        }
        rest = &body[end..];
    }
    v
}

/// A database is found next to the document, in the output directory, on the tools'
/// `BIBINPUTS`, or by `kpsewhich`.
fn database_found(job: &Job<'_>, name: &str, add_bib: bool) -> bool {
    let mut names = vec![name.to_string()];
    if add_bib
        && !Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bib"))
    {
        names.insert(0, format!("{name}.bib"));
    }
    let mut dirs: Vec<PathBuf> = vec![job.dir.to_path_buf(), job.out.to_path_buf()];
    for (k, v) in &job.tool_env {
        if let (true, Some(v)) = (k == "BIBINPUTS", v) {
            dirs.extend(std::env::split_paths(v).filter(|p| !p.as_os_str().is_empty()));
        }
    }
    if names
        .iter()
        .any(|n| Path::new(n).is_absolute() && Path::new(n).is_file())
        || dirs
            .iter()
            .any(|d| names.iter().any(|n| d.join(n).is_file()))
    {
        return true;
    }
    which("kpsewhich").is_some_and(|exe| {
        let mut c = Command::new(exe);
        apply_env(&mut c, &job.tool_env);
        c.arg("-format=bib")
            .arg(&names[0])
            .current_dir(job.dir)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
    })
}

/// The index-like tools after an engine run, as (label, command): the document's own
/// `\write18` index runs found in the log (`runsystem(makeindex -s x.ist sub.idx)`,
/// imakeidx's and splitindex's: replayed in the output directory, where the `.idx`
/// is), makeindex for every other `.idx` (with the same-stem `.ist`), makeglossaries
/// (the glossaries package) or makeindex with the `.gst` (memoir's `\makeglossary`),
/// and nomencl's `.nlo`.
fn index_tools(job: &Job<'_>, log: &str) -> Vec<(String, Command)> {
    let (dir, out, stem) = (job.dir, job.out, job.stem);
    let mut res = Vec::new();
    let mut covered: Vec<String> = Vec::new();
    for args in runsystem_index_runs(log) {
        if let Some(idx) = args
            .iter()
            .rev()
            .find(|a| !a.starts_with('-'))
            .map(|a| a.trim_end_matches(".idx").to_string())
        {
            covered.push(idx);
        }
        let label = args.join(" ");
        if res.iter().any(|(l, _): &(String, Command)| *l == label) {
            continue;
        }
        let mut c = Command::new(&args[0]);
        c.args(&args[1..]);
        res.push((label, c));
    }
    let mut files: Vec<String> = std::fs::read_dir(out)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    for name in &files {
        let Some(base) = name.strip_suffix(".idx") else {
            continue;
        };
        if covered.iter().any(|c| c == base) {
            continue;
        }
        let mut c = Command::new("makeindex");
        c.arg("-q");
        if let Some(ist) = local_file(dir, out, &format!("{base}.ist")) {
            c.arg("-s").arg(ist);
        }
        c.arg(name);
        res.push((format!("makeindex {name}"), c));
    }
    let aux = text(&out.join(format!("{stem}.aux")));
    let glossaries = aux.contains("\\@newglossary") || log.contains("Package: glossaries ");
    let glo = out.join(format!("{stem}.glo")).is_file();
    let acn = out.join(format!("{stem}.acn")).is_file();
    if glossaries && (glo || acn) {
        let mut c = Command::new("makeglossaries");
        c.arg(stem);
        res.push(("makeglossaries".into(), c));
    } else if glo {
        let mut c = Command::new("makeindex");
        c.arg("-q");
        if let Some(gst) = local_file(dir, out, &format!("{stem}.gst")) {
            c.arg("-s").arg(gst);
        }
        c.args(["-o", &format!("{stem}.gls"), &format!("{stem}.glo")]);
        res.push((format!("makeindex {stem}.glo"), c));
    }
    if out.join(format!("{stem}.nlo")).is_file() {
        let mut c = Command::new("makeindex");
        c.args([
            "-q",
            "-s",
            "nomencl.ist",
            "-o",
            &format!("{stem}.nls"),
            &format!("{stem}.nlo"),
        ]);
        res.push((format!("makeindex {stem}.nlo"), c));
    }
    res
}

/// `name` in the output directory, else in the document directory (as a path the tools,
/// which run in the output directory, can open).
fn local_file(dir: &Path, out: &Path, name: &str) -> Option<OsString> {
    if out.join(name).is_file() {
        return Some(name.into());
    }
    let p = dir.join(name);
    p.is_file()
        .then(|| std::fs::canonicalize(&p).unwrap_or(p).into_os_string())
}

/// The index programs the document ran through `\write18` (`runsystem(..)` lines of the
/// log), as argument vectors: only makeindex and splitindex, whatever their status
/// (under `-output-directory` they ran where the `.idx` is not).
fn runsystem_index_runs(log: &str) -> Vec<Vec<String>> {
    let mut v = Vec::new();
    for l in log.lines() {
        let Some(i) = l.find("runsystem(") else {
            continue;
        };
        let rest = &l[i + "runsystem(".len()..];
        let Some(end) = rest.rfind(")...") else {
            continue;
        };
        let args = split_args(&rest[..end]);
        if args
            .first()
            .is_some_and(|p| p == "makeindex" || p == "splitindex")
            && args.len() > 1
            && !args
                .iter()
                .any(|a| a.contains(['|', ';', '&', '>', '<', '`', '$']))
        {
            v.push(args);
        }
    }
    v
}

/// Shell-like word splitting with `"`/`'` quotes (no escapes, no expansion).
fn split_args(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut any = false;
    for ch in s.chars() {
        match (quote, ch) {
            (None, '"' | '\'') => {
                quote = Some(ch);
                any = true;
            }
            (Some(q), c) if c == q => quote = None,
            (None, c) if c.is_whitespace() => {
                if any {
                    v.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (_, c) => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        v.push(cur);
    }
    v
}

fn apply_env(cmd: &mut Command, env: &[(String, Option<OsString>)]) {
    for (k, v) in env {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
}

fn text(p: &Path) -> String {
    std::fs::read(p)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// The first `name` on `PATH` (a path with a separator is taken as is).
#[must_use]
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Path::new(name).is_file().then(|| PathBuf::from(name));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §9.3: the driver's readers of the engine's files.
    #[test]
    fn s9_3_driver_reads_bibdata_bcf_and_runsystem() {
        assert_eq!(
            aux_bibdata("\\relax\n\\bibdata{a, refs}\n"),
            Some(vec!["a".to_string(), "refs".to_string()])
        );
        assert_eq!(aux_bibdata("\\relax\n"), None);
        let bcf = r#"<bcf:datasource type="file" datatype="bibtex" glob="false">refs.bib</bcf:datasource>"#;
        assert_eq!(bcf_sources(bcf), vec!["refs.bib".to_string()]);
        let log = "runsystem(makeindex -s my.ist \"sub.idx\")...executed safely (allowed).\n\
                   runsystem(rm -f x)...disabled (restricted).\n";
        assert_eq!(
            runsystem_index_runs(log),
            vec![vec!["makeindex", "-s", "my.ist", "sub.idx"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()]
        );
        assert!(wants_rerun(
            "Label(s) may have changed. Rerun to get cross",
            false,
            4
        ));
        assert!(!wants_rerun("all fine", true, 3));
    }
}
