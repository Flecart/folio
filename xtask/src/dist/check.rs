//! `cargo xtask dist check`: compiles the corpus (tests/corpus), the common-paper
//! documents (tests/dist) and any `--doc` against the folio data tree **only** (no
//! TeX Live: `--no-system-texmf`, an empty environment and a temporary `HOME`), and
//! fails when a data file is missing (`W0801`) or a document cannot be compiled.
//! With `--compare` each PDF is also compared with the one folio makes from the
//! system TeX Live; with `--strace`, every file the bundle-only run opens must be in
//! the data tree, the document's directory or the system's runtime libraries.

use crate::util::{self, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Default)]
pub struct CheckOptions {
    pub bin: PathBuf,
    pub data_dir: PathBuf,
    pub docs: Vec<PathBuf>,
    pub compare: bool,
    pub strace: bool,
    pub work: PathBuf,
}

/// The documents checked by default.
pub fn default_docs() -> Vec<PathBuf> {
    let root = util::root();
    let mut v = Vec::new();
    for d in ["tests/corpus", "tests/dist"] {
        v.extend(util::walk(&root.join(d), &|p| {
            p.extension().is_some_and(|e| e == "tex")
                && p.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n != "fixtures")
        }));
    }
    v
}

struct RunResult {
    code: Option<i32>,
    stderr: String,
    secs: f64,
}

fn run_folio(
    o: &CheckOptions,
    doc: &Path,
    out: &Path,
    bundle: bool,
    strace: Option<&Path>,
) -> Result<RunResult> {
    let dir = doc.parent().ok_or("bad document path")?;
    let home = o.work.join("home");
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let mut cmd = if let Some(log) = strace {
        let mut c = Command::new("strace");
        c.args([
            "-f",
            "-qq",
            "-e",
            "trace=open,openat,openat2,stat,newfstatat,access,execve",
            "-o",
        ])
        .arg(log)
        .arg(&o.bin);
        c
    } else {
        Command::new(&o.bin)
    };
    // the TeX-Live-backed run keeps HOME: TeX Live's PK fonts may live in
    // ~/.texlive<year>/texmf-var (mktexpk's output)
    let home = if bundle {
        home
    } else {
        std::env::var_os("HOME").map_or(home, PathBuf::from)
    };
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("SOURCE_DATE_EPOCH", "1700000000")
        .env("FORCE_SOURCE_DATE", "1")
        .env("FOLIO_FALLBACK", "never")
        // the data tree alone (or TeX Live alone): no data packs, no network
        .env("FOLIO_PACKS", "never")
        .arg("--quiet")
        .arg("--hermetic")
        .arg("-o")
        .arg(out)
        .arg(format!(
            "--trace-files={}",
            out.with_extension("trace").display()
        ));
    let _ = std::fs::remove_file(out.with_extension("trace"));
    if bundle {
        cmd.arg("--data-dir")
            .arg(&o.data_dir)
            .arg("--no-system-texmf");
    } else {
        // the system TeX Live only: no data tree is found from an empty FOLIO_DATA and
        // a binary outside an install prefix
        cmd.env("TEXMFCNF", std::env::var_os("TEXMFCNF").unwrap_or_default());
    }
    cmd.arg(doc.file_name().ok_or("bad document path")?);
    let t = Instant::now();
    let r = cmd
        .output()
        .map_err(|e| format!("cannot run {}: {e}", o.bin.display()))?;
    Ok(RunResult {
        code: r.status.code(),
        stderr: String::from_utf8_lossy(&r.stderr).into_owned(),
        secs: t.elapsed().as_secs_f64(),
    })
}

/// The lookups of a `--trace-files` log that found a file: `format name`.
fn hits(trace: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 5 && f[4] != "-").then(|| format!("{} {}", f[1], f[2]))
        })
        .collect()
}

/// Paths in an strace log that are outside the allowed places.
fn foreign_opens(log: &str, allowed: &[PathBuf]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in log.lines() {
        if line.contains("ENOENT") && !line.contains("execve") {
            // a probe that found nothing opened nothing
            continue;
        }
        let Some(start) = line.find('"') else {
            continue;
        };
        let Some(len) = line[start + 1..].find('"') else {
            continue;
        };
        let p = &line[start + 1..start + 1 + len];
        if !p.starts_with('/') {
            continue; // relative to the document directory
        }
        let ok = allowed.iter().any(|a| Path::new(p).starts_with(a))
            || [
                "/lib",
                "/lib64",
                "/usr/lib",
                "/usr/lib64",
                "/etc/ld.so",
                "/proc",
                "/sys",
                "/dev",
            ]
            .iter()
            .any(|a| p.starts_with(a));
        if !ok {
            out.insert(p.to_string());
        }
    }
    out
}

pub fn check(o: &CheckOptions) -> Result<()> {
    let _ = std::fs::remove_dir_all(&o.work);
    std::fs::create_dir_all(&o.work).map_err(|e| e.to_string())?;
    if o.strace && util::which("strace").is_none() {
        return Err("--strace needs strace".into());
    }
    let mut failures = Vec::new();
    let mut differ = Vec::new();
    let mut foreign = BTreeSet::new();
    println!(
        "{:<34} {:>5} {:>8} {:>10}",
        "document",
        "exit",
        "bundle s",
        if o.compare { "vs TeX Live" } else { "" }
    );
    for doc in &o.docs {
        let stem = doc
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tag = format!(
            "{}-{stem}",
            doc.parent()
                .and_then(Path::file_name)
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let pdf_b = o.work.join(format!("{tag}.bundle.pdf"));
        let slog = o.work.join(format!("{tag}.strace"));
        let r = run_folio(o, doc, &pdf_b, true, o.strace.then_some(slog.as_path()))?;
        let missing = r.stderr.contains("W0801");
        // 1 is a document with errors (27_errors); with --compare the TeX-Live-backed
        // run must agree. Fatal errors and crashes always fail.
        let ok_exit = matches!(r.code, Some(0 | 1));
        if missing || !ok_exit {
            failures.push(format!(
                "{tag}: exit {:?}{}\n{}",
                r.code,
                if missing { ", missing data files" } else { "" },
                r.stderr
                    .lines()
                    .filter(|l| l.contains("W0801")
                        || l.contains("note")
                        || l.contains("fatal")
                        || l.contains("panicked"))
                    .take(6)
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        if o.strace {
            let log = std::fs::read_to_string(&slog).unwrap_or_default();
            let dir = doc.parent().map(Path::to_path_buf).unwrap_or_default();
            let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let allowed = vec![
                canon(&o.data_dir),
                o.data_dir.clone(),
                canon(&dir),
                dir,
                canon(&o.work),
                o.work.clone(),
                canon(&o.bin),
                o.bin.clone(),
            ];
            // the tree's parent is listed to find add-on trees (folio_data::extra_trees)
            let parents: Vec<PathBuf> = [canon(&o.data_dir), o.data_dir.clone()]
                .iter()
                .filter_map(|p| p.parent().map(Path::to_path_buf))
                .collect();
            foreign.extend(
                foreign_opens(&log, &allowed)
                    .into_iter()
                    .filter(|f| !parents.iter().any(|p| Path::new(f) == p)),
            );
        }
        let mut cmp = String::new();
        if o.compare && pdf_b.is_file() {
            let pdf_s = o.work.join(format!("{tag}.system.pdf"));
            let s = run_folio(o, doc, &pdf_s, false, None)?;
            let same = std::fs::read(&pdf_b).ok() == std::fs::read(&pdf_s).ok();
            // every file TeX Live provides must come from the data tree too
            let have = hits(&pdf_b.with_extension("trace"));
            let gaps: Vec<String> = hits(&pdf_s.with_extension("trace"))
                .difference(&have)
                .cloned()
                .collect();
            if !gaps.is_empty() {
                failures.push(format!(
                    "{tag}: found in TeX Live but not in the data tree: {}",
                    gaps.join(", ")
                ));
            }
            if s.code != r.code {
                failures.push(format!(
                    "{tag}: exit {:?} from the data tree, {:?} from TeX Live",
                    r.code, s.code
                ));
            }
            cmp = if same {
                "identical".into()
            } else if s.code.is_some_and(|c| c <= 1) {
                differ.push(tag.clone());
                "DIFFERS".into()
            } else {
                format!("TL exit {:?}", s.code)
            };
        }
        println!(
            "{:<34} {:>5} {:>8.2} {:>10}",
            tag,
            r.code.map_or_else(|| "sig".into(), |c| c.to_string()),
            r.secs,
            cmp
        );
    }
    if o.strace {
        if foreign.is_empty() {
            println!("strace: no file outside the data tree and the document was opened");
        } else {
            println!("strace: files opened outside the data tree:");
            for f in &foreign {
                println!("  {f}");
            }
        }
    }
    if !differ.is_empty() {
        println!(
            "PDFs that differ from the TeX-Live-backed run: {}",
            differ.join(", ")
        );
    }
    if failures.is_empty() && (foreign.is_empty() || !o.strace) {
        println!(
            "dist check: {} document(s) compiled from the data tree only",
            o.docs.len()
        );
        Ok(())
    } else {
        Err(format!(
            "dist check failed:\n{}{}",
            failures.join("\n"),
            if foreign.is_empty() {
                String::new()
            } else {
                format!("\nforeign opens: {foreign:?}")
            }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strace_paths_outside_the_allowed_places_are_reported() {
        let log = "123 openat(AT_FDCWD, \"/data/fonts/cmr10.tfm\", O_RDONLY) = 3\n\
                   123 openat(AT_FDCWD, \"/usr/share/texlive/x.tfm\", O_RDONLY) = 4\n\
                   123 openat(AT_FDCWD, \"/etc/texmf/web2c/texmf.cnf\", O_RDONLY) = -1 ENOENT (No such file)\n\
                   123 openat(AT_FDCWD, \"/lib/x86_64-linux-gnu/libc.so.6\", O_RDONLY) = 3\n\
                   123 openat(AT_FDCWD, \"doc.tex\", O_RDONLY) = 3\n";
        let f = foreign_opens(log, &[PathBuf::from("/data")]);
        assert_eq!(
            f.into_iter().collect::<Vec<_>>(),
            vec!["/usr/share/texlive/x.tfm"]
        );
    }
}
