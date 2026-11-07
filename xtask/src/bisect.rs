//! `cargo xtask bisect-package NAME [--doc FILE]`: find the lines of a package's `.sty`
//! that make folio drop it whole or skip part of it (`W0113`, SPEC §5.8), by deleting
//! line ranges in a scratch copy and loading the copy in a one-line document (or in a
//! copy of `--doc`'s directory, where the copy shadows the installed file: the document
//! directory is searched first, §8.1).
//!
//! The package's W0113 messages are reduced to a [`Score`]: dropped whole (`cannot be
//! read`, or named in `exceeded the expansion limits`), else the number of skipped
//! constructs and ignored parse problems. The search ([`bisect`]) cuts the file into
//! top-level blocks (lines where the brace depth is back to zero, [`blocks`]), finds the
//! smallest prefix of blocks whose deletion fixes the worst problem (no drop; else fewer
//! skipped constructs), then the latest start that still fixes it, then the same inside
//! a single macro body, then narrows line by line (brace-balanced ranges only). It assumes that deleting more never brings the problem
//! back, and checks the final range. Prints the folio diagnostics, the offending lines
//! and what changes without them.
//!
//! Does not own: the W0113 diagnostics themselves (`folio-syntax/src/parser/mod.rs`,
//! `folio-cli/src/main.rs`), corpus ranking of packages (`corpus/report.rs`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::conform;
use crate::util::{self, Result};

const USAGE: &str = "\
cargo xtask bisect-package NAME [--doc FILE] [--sty FILE] [--bin FOLIO] [--class CLASS] [--keep] [-v]
  find the smallest line range of NAME.sty whose deletion stops folio dropping the package
  (or skipping part of it, W0113); loads the copy in a one-line document, or in a copy of
  --doc's directory. --sty: the file to bisect (default: --doc's directory, else kpsewhich);
  --bin: the folio binary (default: $CARGO_TARGET_DIR or target/, release/folio);
  --class: the one-line document's class (default article); --keep: keep the scratch dir;
  -v: print every deletion tried";

/// One folio compile is cut off after this long.
const TIMEOUT: Duration = Duration::from_secs(180);
/// Offending lines printed at most.
const SHOW_LINES: usize = 40;

/// What folio's diagnostics say about one package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Score {
    /// Dropped whole: `cannot be read` or `exceeded the expansion limits`.
    pub dropped: bool,
    /// Constructs outside the class-author subset that were skipped.
    pub skipped: usize,
    /// Parse problems ignored inside the package.
    pub parse: usize,
    /// The W0113 header lines naming the package.
    pub messages: Vec<String>,
}

impl Score {
    /// The problem count used when nothing is dropped.
    pub fn partial(&self) -> usize {
        self.skipped + self.parse
    }
    pub fn clean(&self) -> bool {
        !self.dropped && self.partial() == 0
    }
    pub fn describe(&self) -> String {
        if self.dropped {
            "dropped whole".into()
        } else if self.clean() {
            "no W0113".into()
        } else {
            format!(
                "{} construct(s) skipped, {} parse problem(s)",
                self.skipped, self.parse
            )
        }
    }
}

fn leading_number(s: &str) -> Option<usize> {
    s.split_whitespace().next()?.parse().ok()
}

/// The [`Score`] of package `name` in a folio log.
pub fn score(log: &str, name: &str) -> Score {
    let tick = format!("package `{name}`");
    let mut s = Score::default();
    for (code, msg) in crate::corpus::diagnostics(log) {
        if code != "W0113" {
            continue;
        }
        if let Some(list) = msg
            .strip_prefix("executing package(s) ")
            .and_then(|m| m.split(" exceeded the expansion limits").next())
        {
            if list.split(", ").any(|p| p == name) {
                s.dropped = true;
                s.messages.push(msg.clone());
            }
            continue;
        }
        if !msg.contains(&tick) {
            continue;
        }
        if msg.contains("cannot be read") {
            s.dropped = true;
        } else if msg.contains(" more constructs in package") {
            s.skipped += leading_number(&msg).unwrap_or(1);
        } else if msg.contains("parse problem(s)") {
            s.parse += leading_number(&msg).unwrap_or(1);
        } else {
            s.skipped += 1;
        }
        s.messages.push(msg);
    }
    s
}

/// The brace depth change of one line (comments and `\{`, `\}` ignored).
fn depth_delta(line: &str) -> i64 {
    let mut d = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '%' => break,
            '{' => d += 1,
            '}' => d -= 1,
            _ => {}
        }
    }
    d
}

/// Top-level blocks of a file as half-open line ranges: a block ends at a line with
/// code after which the brace depth is back to zero (or below); comment and blank lines
/// join the next block. The ranges cover every line.
pub fn blocks(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut start, mut depth) = (0, 0i64);
    for (i, l) in lines.iter().enumerate() {
        depth += depth_delta(l);
        let code = !l.trim().is_empty() && !l.trim_start().starts_with('%');
        if code && depth <= 0 {
            depth = 0;
            out.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < lines.len() {
        out.push((start, lines.len()));
    }
    out
}

/// Smallest `x` in `lo..=hi` with `p(x)`, given `p(hi)` and `p` monotone (false then
/// true).
fn first_true(lo: usize, hi: usize, mut p: impl FnMut(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (lo, hi);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if p(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

/// Largest `x` in `lo..=hi` with `p(x)`, given `p(lo)` and `p` monotone (true then
/// false).
fn last_true(lo: usize, hi: usize, mut p: impl FnMut(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (lo, hi);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if p(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// The smallest line range `a..b` (half-open, 0-based) whose deletion makes `fixed`
/// true, as described in the module docs; `None` when deleting every line does not.
/// `fixed` gets the lines to delete.
pub fn bisect(
    lines: &[&str],
    mut fixed: impl FnMut(std::ops::Range<usize>) -> bool,
) -> Option<std::ops::Range<usize>> {
    narrow(lines, 0..lines.len(), &mut fixed)
}

/// [`bisect`] within the lines `within`: blocks, then the interior of a single
/// multi-line block (a macro body: its first and last lines stay), then lines.
fn narrow(
    lines: &[&str],
    within: std::ops::Range<usize>,
    fixed: &mut impl FnMut(std::ops::Range<usize>) -> bool,
) -> Option<std::ops::Range<usize>> {
    let (lo, hi) = (within.start, within.end);
    if lo >= hi || !fixed(lo..hi) {
        return None;
    }
    let bl: Vec<(usize, usize)> = blocks(&lines[lo..hi])
        .into_iter()
        .map(|(a, b)| (a + lo, b + lo))
        .collect();
    let nb = bl.len();
    // the last block of the cause: smallest e with "delete blocks ..=e" fixing
    let e = first_true(0, nb - 1, |e| fixed(lo..bl[e].1));
    let s = last_true(0, e, |s| fixed(bl[s].0..bl[e].1));
    let (a0, b0) = (bl[s].0, bl[e].1);
    if s == e && b0 - a0 > 2 {
        if let Some(r) = narrow(lines, a0 + 1..b0 - 1, fixed) {
            return Some(r);
        }
    }
    // narrow line by line inside the block range, deleting only brace-balanced ranges
    // (a deleted `}` would change what the rest of the file means)
    let balanced = |r: std::ops::Range<usize>| {
        let mut d = 0;
        lines[r].iter().all(|l| {
            d += depth_delta(l);
            d >= 0
        }) && d == 0
    };
    let a = last_true(a0, b0 - 1, |a| balanced(a..b0) && fixed(a..b0));
    let b = first_true(a + 1, b0, |b| balanced(a..b) && fixed(a..b));
    if fixed(a..b) {
        Some(a..b)
    } else {
        Some(a0..b0)
    }
}

fn folio_bin() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| util::root().join("target"), PathBuf::from);
    target.join("release/folio")
}

/// Locate `name.sty` (or `name.cls`): in `dir` (the document's directory), else via
/// kpsewhich.
fn find_sty(name: &str, dir: Option<&Path>) -> Option<PathBuf> {
    for ext in ["sty", "cls"] {
        let file = format!("{name}.{ext}");
        if let Some(p) = dir.map(|d| d.join(&file)).filter(|p| p.is_file()) {
            return Some(p);
        }
        if let Some(p) = util::capture(Command::new("kpsewhich").arg(&file))
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_file())
        {
            return Some(p);
        }
    }
    None
}

pub fn main(args: &[String]) -> Result<()> {
    let mut name = None;
    let (mut doc, mut sty, mut bin, mut class) = (None, None, None, "article".to_string());
    let (mut keep, mut verbose) = (false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{what} needs a value"));
        match a.as_str() {
            "--doc" => doc = Some(PathBuf::from(val("--doc")?)),
            "--sty" => sty = Some(PathBuf::from(val("--sty")?)),
            "--bin" => bin = Some(PathBuf::from(val("--bin")?)),
            "--class" => class = val("--class")?,
            "--keep" => keep = true,
            "-v" | "--verbose" => verbose = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`\n{USAGE}")),
            s if name.is_none() => name = Some(s.trim_end_matches(".sty").to_string()),
            s => return Err(format!("unexpected argument `{s}`\n{USAGE}")),
        }
    }
    let name = name.ok_or(USAGE)?;
    let bin = bin.unwrap_or_else(folio_bin);
    if !bin.is_file() {
        return Err(format!(
            "{} not found: build it (`cargo build --release -p folio-cli`) or pass --bin",
            bin.display()
        ));
    }
    let doc = doc
        .map(|d| std::fs::canonicalize(&d).map_err(|e| format!("{}: {e}", d.display())))
        .transpose()?;
    let doc_dir = doc.as_ref().and_then(|d| d.parent().map(Path::to_path_buf));
    let sty = sty
        .or_else(|| find_sty(&name, doc_dir.as_deref()))
        .ok_or(format!("{name}.sty/.cls not found (pass --sty FILE)"))?;
    let text = std::fs::read(&sty).map_err(|e| format!("{}: {e}", sty.display()))?;
    let text = String::from_utf8_lossy(&text).into_owned();
    let lines: Vec<&str> = text.lines().collect();

    let scratch = std::env::temp_dir().join(format!("folio-bisect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let (work, main) = if let (Some(d), Some(dd)) = (&doc, &doc_dir) {
        let w = scratch.join("doc");
        conform::copy_dir(dd, &w).map_err(|e| format!("copy {}: {e}", dd.display()))?;
        (w.clone(), w.join(d.file_name().unwrap_or_default()))
    } else {
        let m = scratch.join("bisect.tex");
        std::fs::write(
            &m,
            format!(
                "\\documentclass{{{class}}}\n\\usepackage{{{name}}}\n\\begin{{document}}\nx\n\\end{{document}}\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        (scratch.clone(), m)
    };
    let main_dir = main.parent().unwrap_or(&work).to_path_buf();
    let copy = main_dir.join(sty.file_name().unwrap_or_default());
    let mut runs = 0usize;
    let mut compile = |keep_lines: &dyn Fn(usize) -> bool| -> (Score, String) {
        runs += 1;
        let mut body = String::new();
        for (_, l) in lines.iter().enumerate().filter(|(i, _)| keep_lines(*i)) {
            body.push_str(l);
            body.push('\n');
        }
        let _ = std::fs::write(&copy, body);
        let mut cmd = Command::new(&bin);
        cmd.args(["--color=never", "--fallback=never"])
            .arg(main.file_name().unwrap_or_default())
            .current_dir(&main_dir)
            .env("FOLIO_PACKS", "never")
            .env("FOLIO_OFFLINE", "1");
        let log_path = scratch.join("folio.out");
        let _ = util::run_with_timeout(&mut cmd, &log_path, TIMEOUT);
        let log = std::fs::read(&log_path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        (score(&log, &name), log)
    };

    let (base, base_log) = compile(&|_| true);
    println!(
        "{name}: {} ({} lines, {})",
        base.describe(),
        lines.len(),
        sty.display()
    );
    if base.clean() {
        println!("folio reports no W0113 for `{name}` here; nothing to bisect");
        finish(&scratch, keep);
        return Ok(());
    }
    println!("folio says:");
    print_w0113(&base_log, &name);
    let goal = |s: &Score| {
        if base.dropped {
            !s.dropped
        } else {
            s.partial() < base.partial()
        }
    };
    let range = bisect(&lines, |del| {
        let g = goal(&compile(&|i| !del.contains(&i)).0);
        if verbose {
            eprintln!(
                "  delete lines {}–{}: {}",
                del.start + 1,
                del.end,
                if g { "fixed" } else { "not fixed" }
            );
        }
        g
    });
    let Some(r) = range else {
        println!(
            "deleting every line of {} does not fix it: the cause is not in this file \
             (another package dropped with it, or the document)",
            sty.display()
        );
        finish(&scratch, keep);
        return Ok(());
    };
    let (after, after_log) = compile(&|i| !r.contains(&i));
    println!(
        "\noffending lines {}–{} of {} ({} folio runs):",
        r.start + 1,
        r.end,
        sty.display(),
        runs
    );
    for (i, l) in lines[r.clone()].iter().enumerate().take(SHOW_LINES) {
        println!("{:>6} | {l}", r.start + 1 + i);
    }
    if r.len() > SHOW_LINES {
        println!("       … {} more lines", r.len() - SHOW_LINES);
    }
    println!(
        "\nwithout them: {} (was {})",
        after.describe(),
        base.describe()
    );
    if !after.clean() {
        print_w0113(&after_log, &name);
    }
    finish(&scratch, keep);
    Ok(())
}

fn finish(scratch: &Path, keep: bool) {
    if keep {
        println!("scratch dir kept: {}", scratch.display());
    } else {
        let _ = std::fs::remove_dir_all(scratch);
    }
}

/// Print the W0113 diagnostics about `name` with their location lines.
fn print_w0113(log: &str, name: &str) {
    let lines: Vec<&str> = log.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("warning[W0113]") && !score(l, name).messages.is_empty() {
            println!("  {l}");
            if let Some(loc) = lines
                .get(i + 1)
                .filter(|x| x.trim_start().starts_with("-->"))
            {
                println!("  {loc}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §5.8: W0113 says which package was dropped whole or skipped in part.
    #[test]
    fn s5_8_score_reads_the_w0113_kinds() {
        let log = "warning[W0113]: `\\And` in package `nips` (line 3 of its file) is outside the class-author subset; skipped (x)\n\
                   warning[W0113]: 21 more constructs in package `nips` are outside the class-author subset; skipped\n\
                   warning[W0113]: 2 parse problem(s) in package `nips` were ignored (package code is outside the document's diagnostics, §5.8)\n\
                   warning[W0113]: package `units` cannot be read (a construct is never closed, line 71 of its file); the package is ignored\n\
                   warning[W0113]: executing package(s) wacv, silence exceeded the expansion limits; dropped (SPEC §5.8)\n";
        let s = score(log, "nips");
        assert_eq!(
            (s.dropped, s.skipped, s.parse, s.messages.len()),
            (false, 22, 2, 3)
        );
        assert!(score(log, "units").dropped);
        assert!(score(log, "silence").dropped);
        assert!(score(log, "wac").clean());
    }

    #[test]
    fn s5_8_blocks_end_at_brace_depth_zero() {
        let l = [
            "% comment",
            "\\def\\a{%",
            "  x \\{ }",
            "\\def\\b{y}",
            "",
            "\\endinput",
        ];
        assert_eq!(blocks(&l), [(0, 3), (3, 4), (4, 6)]);
    }

    #[test]
    fn s5_8_bisect_finds_the_offending_lines() {
        // the problem is line 6 (0-based), inside a block of lines 4..8
        let mut l: Vec<String> = (0..20).map(|i| format!("\\def\\x{i}{{{i}}}")).collect();
        l[4] = "\\def\\y{".into();
        l[5] = "a".into();
        l[6] = "BAD".into();
        l[7] = "}".into();
        let lines: Vec<&str> = l.iter().map(String::as_str).collect();
        let r = bisect(&lines, |del| del.contains(&6)).expect("found");
        assert_eq!(r, 6..7);
        assert_eq!(bisect(&lines, |_| false), None);
    }
}
