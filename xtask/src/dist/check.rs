//! `cargo xtask dist check`: compiles the corpus (tests/corpus), the common-paper
//! documents (tests/dist) and any `--doc` against the folio data tree **only** (no
//! TeX Live: `--no-system-texmf`, an empty environment and a temporary `HOME`), and
//! fails when a data file is missing (`W0801`) or a document cannot be compiled.
//! With `--compare` each PDF is also compared with the one folio makes from the
//! system TeX Live; with `--strace`, every file the bundle-only run opens must be in
//! the data tree, the document's directory or the system's runtime libraries.
//! Files of a TeX Live package listed in `dist/pending-licence.txt` (left out only
//! until the maintainer decides its licence, HUMAN.md) make a document *skipped*
//! ("skipped: needs rsfs10.tfm, licence decision pending (..)") instead of failed,
//! when nothing else about it differs (files TeX Live read beyond it must still be in
//! the data tree: without the pending file the document runs another way, a virtual
//! font's fallback); every other difference still fails.
//! With `--wheels DIR` the binary and the data tree are the ones `pip` installs from
//! the `folio-tex` wheel in `DIR` into a fresh venv ([`install_wheel`]), and `folio
//! doctor` must find the tree beside the executable, as a pip, pipx or uv install does.

use crate::util::{self, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// Installs the `folio-tex` wheel from `dir` into a fresh venv under `work` (`python3
/// -m venv`, `pip --no-index`: no network) and checks that `folio doctor`, with no
/// `FOLIO_DATA`, finds the data tree at `<exe>/../share/folio/texmf`. Returns the
/// installed binary and data tree.
pub fn install_wheel(dir: &Path, work: &Path) -> Result<(PathBuf, PathBuf)> {
    if util::which("python3").is_none() {
        return Err("`--wheels` needs python3 (with venv and pip)".into());
    }
    let venv = work.join("venv");
    let _ = std::fs::remove_dir_all(&venv);
    util::run(
        Command::new("python3")
            .args(["-I", "-m", "venv"])
            .arg(&venv),
    )?;
    util::run(
        Command::new(venv.join("bin/pip"))
            .args(["install", "--quiet", "--no-index", "--pre", "--find-links"])
            .arg(dir)
            .arg("folio-tex"),
    )?;
    let bin = venv.join("bin/folio");
    let tree = venv.join("share/folio/texmf");
    let out = Command::new(&bin)
        .arg("doctor")
        .env_remove("FOLIO_DATA")
        .env("FOLIO_PACKS", "never")
        .output()
        .map_err(|e| format!("cannot run {}: {e}", bin.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .find(|l| l.starts_with("data tree:"))
        .unwrap_or_default();
    let canon = tree
        .canonicalize()
        .map_err(|e| format!("{}: {e}", tree.display()))?;
    if !line.contains(&*canon.to_string_lossy()) || !line.contains("<exe>/../share/folio/texmf") {
        return Err(format!(
            "the wheel's folio did not find its data tree beside itself:\n{text}"
        ));
    }
    println!("wheel: {} installed in {}", util::rel(dir), venv.display());
    Ok((bin, canon))
}

#[derive(Debug, Default)]
pub struct CheckOptions {
    pub bin: PathBuf,
    pub data_dir: PathBuf,
    pub docs: Vec<PathBuf>,
    pub compare: bool,
    pub strace: bool,
    pub work: PathBuf,
}

/// A TeX Live package left out of the data tree pending a licence decision
/// (`dist/pending-licence.txt`): its name, file patterns and the HUMAN.md item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub package: String,
    pub patterns: Vec<String>,
    pub note: String,
}

/// Parses `dist/pending-licence.txt` (`<package> <pattern>.. <note>`; the note
/// starts at `HUMAN.md` or a quote).
pub fn parse_pending(text: &str) -> Vec<Pending> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(package) = words.next() else {
            continue;
        };
        let mut patterns = Vec::new();
        let mut note = Vec::new();
        for w in words {
            if note.is_empty() && w != "HUMAN.md" && !w.starts_with('"') {
                patterns.push(w.to_string());
            } else {
                note.push(w);
            }
        }
        out.push(Pending {
            package: package.to_string(),
            patterns,
            note: note.join(" "),
        });
    }
    out
}

/// `name` matches `pat` (`*` matches any run of characters).
fn glob(pat: &str, name: &str) -> bool {
    match pat.split_once('*') {
        None => pat == name,
        Some((pre, rest)) => {
            let Some(tail) = name.strip_prefix(pre) else {
                return false;
            };
            (0..=tail.len()).any(|i| tail.is_char_boundary(i) && glob(rest, &tail[i..]))
        }
    }
}

/// The pending package a reported file (`tfm rsfs10.tfm` or a path) belongs to.
pub fn pending_for<'a>(pending: &'a [Pending], file: &str) -> Option<&'a Pending> {
    let name = file
        .rsplit([' ', '/'])
        .next()
        .unwrap_or(file)
        .trim_matches(['`', '\'', ',']);
    pending
        .iter()
        .find(|p| p.patterns.iter().any(|pat| glob(pat, name)))
}

/// The names of every file in the data tree.
fn file_names(dir: &Path) -> BTreeSet<String> {
    util::walk(dir, &|_| true)
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect()
}

fn load_pending() -> Vec<Pending> {
    std::fs::read_to_string(util::root().join("dist/pending-licence.txt"))
        .map(|t| parse_pending(&t))
        .unwrap_or_default()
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
    let pending = load_pending();
    let mut tree_names: Option<BTreeSet<String>> = None;
    let mut skipped: Vec<String> = Vec::new();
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
        // files left out pending a licence decision: the document is skipped
        let mut needs_pending: BTreeSet<String> = BTreeSet::new();
        let mut doc_failures: Vec<String> = Vec::new();
        // a pending file the bundle-only run looked for and missed (a missing local
        // font of a virtual font can stop the run before any W0801)
        if let Ok(t) = std::fs::read_to_string(pdf_b.with_extension("trace")) {
            for l in t.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() == 5 && f[4] == "-" && pending_for(&pending, f[2]).is_some() {
                    needs_pending.insert(f[2].to_string());
                }
            }
        }
        let w0801: Vec<&str> = r.stderr.lines().filter(|l| l.contains("W0801")).collect();
        let missing = w0801.iter().any(|l| {
            let pend = l
                .split_whitespace()
                .find_map(|w| pending_for(&pending, w).map(|p| (w, p)));
            if let Some((w, _)) = pend {
                needs_pending.insert(w.trim_matches(['`', '\'', ',']).to_string());
            }
            pend.is_none()
        });
        // 1 is a document with errors (27_errors); with --compare the TeX-Live-backed
        // run must agree. Fatal errors and crashes always fail.
        let ok_exit = matches!(r.code, Some(0 | 1));
        if missing || !ok_exit {
            doc_failures.push(format!(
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
            let (held, gaps): (Vec<String>, Vec<String>) = gaps
                .into_iter()
                .partition(|g| pending_for(&pending, g).is_some());
            for g in held {
                needs_pending.insert(g.rsplit(' ').next().unwrap_or(&g).to_string());
            }
            // a document that needs a pending file runs another way from the data tree
            // (a virtual font without its local fonts falls back): what TeX Live read
            // beyond it only fails when the data tree does not have the file at all
            let gaps: Vec<String> = if needs_pending.is_empty() {
                gaps
            } else {
                let names = tree_names.get_or_insert_with(|| file_names(&o.data_dir));
                gaps.into_iter()
                    .filter(|g| !names.contains(g.rsplit(' ').next().unwrap_or(g)))
                    .collect()
            };
            if !gaps.is_empty() {
                doc_failures.push(format!(
                    "{tag}: found in TeX Live but not in the data tree: {}",
                    gaps.join(", ")
                ));
            }
            if s.code != r.code {
                doc_failures.push(format!(
                    "{tag}: exit {:?} from the data tree, {:?} from TeX Live",
                    r.code, s.code
                ));
            }
            cmp = if same {
                "identical".into()
            } else if s.code.is_some_and(|c| c <= 1) {
                if needs_pending.is_empty() {
                    differ.push(tag.clone());
                }
                "DIFFERS".into()
            } else {
                format!("TL exit {:?}", s.code)
            };
        }
        // skipped only when nothing else is wrong: no other missing file, no other
        // gap against TeX Live, no panic (an exit code or PDF difference is the
        // pending file's)
        let other_gaps = doc_failures
            .iter()
            .any(|f| f.contains("not in the data tree"));
        if !needs_pending.is_empty() && !missing && !other_gaps && !r.stderr.contains("panicked") {
            let who: BTreeSet<&str> = needs_pending
                .iter()
                .filter_map(|f| pending_for(&pending, f))
                .map(|p| p.note.as_str())
                .collect();
            let note = who.into_iter().collect::<Vec<_>>().join("; ");
            skipped.push(format!(
                "{tag}: skipped: needs {}, licence decision pending ({note})",
                needs_pending.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
            doc_failures.clear();
            cmp = "skipped".into();
        }
        failures.extend(doc_failures);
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
    for sk in &skipped {
        println!("{sk}");
    }
    if !differ.is_empty() {
        println!(
            "PDFs that differ from the TeX-Live-backed run: {}",
            differ.join(", ")
        );
    }
    if failures.is_empty() && (foreign.is_empty() || !o.strace) {
        println!(
            "dist check: {} document(s) compiled from the data tree only{}",
            o.docs.len() - skipped.len(),
            if skipped.is_empty() {
                String::new()
            } else {
                format!(", {} skipped pending a licence decision", skipped.len())
            }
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

    // SPEC §8.1: files left out pending a licence decision are recognised by name.
    #[test]
    fn s8_1_pending_licence_files() {
        let p = parse_pending("# c\nrsfs  rsfs*.tfm rsfs*.pfb  HUMAN.md \"Licences\"\n");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].patterns, ["rsfs*.tfm", "rsfs*.pfb"]);
        assert_eq!(p[0].note, "HUMAN.md \"Licences\"");
        assert!(pending_for(&p, "tfm rsfs10.tfm").is_some());
        assert!(pending_for(&p, "/x/fonts/type1/public/rsfs/rsfs5.pfb").is_some());
        assert!(pending_for(&p, "tfm cmr10.tfm").is_none());
        assert!(pending_for(&p, "tfm xrsfs10.tfm").is_none());
    }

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
