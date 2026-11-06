//! An arXiv e-print on disk: unpacking it safely and finding what it needs (main file,
//! class, packages, TeX engine, bibliography tool).
//!
//! E-prints are untrusted data: archives are unpacked with GNU tar (which refuses
//! absolute and `..` member paths), owner and permission bits are not restored, and
//! every symbolic link in the result is deleted.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use crate::util::Result;

/// What a downloaded e-print turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A gzipped tar archive (the usual multi-file submission).
    TarGz,
    /// A plain tar archive.
    Tar,
    /// A single gzipped `.tex` file.
    GzTex,
    /// A single uncompressed `.tex` file.
    Tex,
    /// The submission is a PDF only: no source.
    Pdf,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::TarGz => "tar.gz",
            Kind::Tar => "tar",
            Kind::GzTex => "gz",
            Kind::Tex => "tex",
            Kind::Pdf => "pdf",
        }
    }
}

/// Sniff the e-print's format from its first bytes.
pub fn sniff(head: &[u8], gunzipped: Option<&[u8]>) -> Kind {
    let is_tar = |b: &[u8]| b.len() > 262 && &b[257..262] == b"ustar";
    if head.starts_with(b"%PDF") {
        Kind::Pdf
    } else if head.starts_with(&[0x1f, 0x8b]) {
        if gunzipped.is_some_and(is_tar) {
            Kind::TarGz
        } else {
            Kind::GzTex
        }
    } else if is_tar(head) {
        Kind::Tar
    } else {
        Kind::Tex
    }
}

fn first_bytes_gunzipped(blob: &Path) -> Option<Vec<u8>> {
    let out = Command::new("sh")
        .arg("-c")
        .arg("gzip -dc -- \"$1\" 2>/dev/null | head -c 1024")
        .arg("sh")
        .arg(blob)
        .output()
        .ok()?;
    Some(out.stdout)
}

/// Delete every symbolic link under `dir` (not following them).
pub fn remove_symlinks(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                let _ = std::fs::remove_file(&p);
            }
            Ok(m) if m.is_dir() => remove_symlinks(&p),
            _ => {}
        }
    }
}

/// Unpack the e-print `blob` into the empty directory `dest`.
pub fn unpack(blob: &Path, dest: &Path, id: &str) -> Result<Kind> {
    let head = std::fs::read(blob).map_err(|e| format!("{}: {e}", blob.display()))?;
    let gz = if head.starts_with(&[0x1f, 0x8b]) {
        first_bytes_gunzipped(blob)
    } else {
        None
    };
    let kind = sniff(&head[..head.len().min(1024)], gz.as_deref());
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let tar = |flags: &str| -> Result<()> {
        let ok = Command::new("tar")
            .arg(flags)
            .arg(blob)
            .arg("-C")
            .arg(dest)
            .args([
                "--no-same-owner",
                "--no-same-permissions",
                "--delay-directory-restore",
            ])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(())
            .ok_or_else(|| format!("tar {flags} failed on {}", blob.display()))
    };
    match kind {
        Kind::TarGz => tar("-xzf")?,
        Kind::Tar => tar("-xf")?,
        Kind::GzTex => {
            let out = Command::new("gzip")
                .args(["-dc", "--"])
                .arg(blob)
                .output()
                .map_err(|e| e.to_string())?;
            std::fs::write(dest.join(format!("{id}.tex")), out.stdout)
                .map_err(|e| e.to_string())?;
        }
        Kind::Tex => {
            std::fs::write(dest.join(format!("{id}.tex")), &head).map_err(|e| e.to_string())?;
        }
        Kind::Pdf => {}
    }
    remove_symlinks(dest);
    // Make everything readable/writable for the build copies (tar may restore 0444).
    let _ = Command::new("chmod")
        .args(["-R", "u+rwX"])
        .arg(dest)
        .status();
    Ok(kind)
}

/// Every `.tex` file under `dir`, relative to it, sorted.
fn tex_files(dir: &Path) -> Vec<PathBuf> {
    crate::util::walk(dir, &|p| p.extension().is_some_and(|e| e == "tex"))
        .into_iter()
        .filter_map(|p| p.strip_prefix(dir).ok().map(Path::to_path_buf))
        .collect()
}

/// The text with `%` comments removed (an escaped `\%` is kept).
pub fn uncomment(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let b = line.as_bytes();
        let mut end = b.len();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == b'%' {
                end = i;
                break;
            }
            i += 1;
        }
        out.push_str(&line[..end]);
        out.push('\n');
    }
    out
}

/// The `00README.json` (or legacy `00README.XXX`) toplevel file and compiler hints.
fn readme_hints(dir: &Path) -> (Option<String>, Option<String>) {
    if let Ok(t) = std::fs::read_to_string(dir.join("00README.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&t) {
            let main = v["sources"].as_array().and_then(|a| {
                a.iter()
                    .find(|s| s["usage"].as_str() == Some("toplevel"))
                    .and_then(|s| s["filename"].as_str().map(str::to_string))
            });
            let compiler = v["process"]["compiler"].as_str().map(str::to_string);
            return (main, compiler);
        }
    }
    for name in ["00README.XXX", "00README"] {
        if let Ok(t) = std::fs::read_to_string(dir.join(name)) {
            let mut main = None;
            let mut compiler = None;
            for l in t.lines() {
                let f: Vec<&str> = l.split_whitespace().collect();
                match f.as_slice() {
                    [file, "toplevelfile" | "toplevel"] => main = Some((*file).to_string()),
                    [_, "xelatex"] | ["xelatex"] => compiler = Some("xelatex".into()),
                    [_, "lualatex"] | ["lualatex"] => compiler = Some("lualatex".into()),
                    _ => {}
                }
            }
            return (main, compiler);
        }
    }
    (None, None)
}

/// The main file: an explicit choice, else the `00README` toplevel hint, else the
/// `.tex` file with both `\documentclass` and `\begin{document}` (outside comments);
/// among several, the shallowest, then a conventional name, then the largest.
pub fn detect_main(dir: &Path, explicit: Option<&str>) -> Option<String> {
    if let Some(m) = explicit {
        return Some(m.to_string());
    }
    if let (Some(m), _) = readme_hints(dir) {
        if dir.join(&m).is_file() {
            return Some(m);
        }
    }
    let mut cands: Vec<(usize, bool, u64, String)> = Vec::new();
    for rel in tex_files(dir) {
        let Ok(bytes) = std::fs::read(dir.join(&rel)) else {
            continue;
        };
        let t = uncomment(&String::from_utf8_lossy(&bytes));
        if t.contains("\\documentclass") && t.contains("\\begin{document}") {
            let s = rel.to_string_lossy().into_owned();
            let stem = rel
                .file_stem()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let conventional = matches!(
                stem.as_str(),
                "main" | "ms" | "paper" | "article" | "manuscript"
            );
            cands.push((
                rel.components().count(),
                !conventional,
                bytes.len() as u64,
                s,
            ));
        }
    }
    cands.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(b.2.cmp(&a.2)));
    cands.into_iter().next().map(|c| c.3)
}

/// What a source needs, from a scan of its `.tex` files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub main: Option<String>,
    pub class: Option<String>,
    pub class_options: Vec<String>,
    /// Every package loaded anywhere in the source (`\usepackage`, `\RequirePackage`).
    pub packages: Vec<String>,
    /// `pdflatex`, or the engine the source needs instead (`xelatex`, `lualatex`).
    pub engine: String,
    /// Why the engine isn't pdflatex.
    pub engine_reason: Option<String>,
    /// `bibtex`, `biber` or `none` (a shipped `.bbl` with no `.bib` counts as none).
    pub bib: String,
    pub has_bbl: bool,
    /// The index tools the source asks for: `makeindex`, `makeglossaries`,
    /// `makeindex+makeglossaries`, or `none` (`build-ref` decides from the files the
    /// first run writes; this is the scan's expectation, for the report).
    pub index: String,
    /// A guess from the class and its options.
    pub columns: u32,
}

impl Info {
    pub fn to_json(&self) -> Value {
        json!({
            "main": self.main, "class": self.class, "class_options": self.class_options,
            "packages": self.packages, "engine": self.engine, "engine_reason": self.engine_reason,
            "bib": self.bib, "has_bbl": self.has_bbl, "index": self.index, "columns": self.columns,
        })
    }

    pub fn from_json(v: &Value) -> Info {
        let strs = |k: &str| -> Vec<String> {
            v[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let s = |k: &str| v[k].as_str().map(str::to_string);
        Info {
            main: s("main"),
            class: s("class"),
            class_options: strs("class_options"),
            packages: strs("packages"),
            engine: s("engine").unwrap_or_else(|| "pdflatex".into()),
            engine_reason: s("engine_reason"),
            bib: s("bib").unwrap_or_else(|| "none".into()),
            has_bbl: v["has_bbl"].as_bool().unwrap_or(false),
            index: s("index").unwrap_or_else(|| "none".into()),
            columns: v["columns"]
                .as_u64()
                .and_then(|c| u32::try_from(c).ok())
                .unwrap_or(1),
        }
    }
}

/// Arguments of every `\cmd[opt]{a,b}` occurrence: (options, names).
fn command_args(t: &str, cmd: &str) -> Vec<(Vec<String>, Vec<String>)> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find(cmd) {
        rest = &rest[i + cmd.len()..];
        // `\usepackagefoo` is a different command
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let mut r = rest.trim_start();
        let mut opts = Vec::new();
        if let Some(o) = r.strip_prefix('[') {
            if let Some(e) = o.find(']') {
                opts = o[..e]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                r = o[e + 1..].trim_start();
            }
        }
        if let Some(a) = r.strip_prefix('{') {
            if let Some(e) = a.find('}') {
                let names = a[..e]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                out.push((opts, names));
            }
        }
    }
    out
}

/// Scan the source tree.
pub fn scan(dir: &Path, main: Option<&str>) -> Info {
    let (_, readme_compiler) = readme_hints(dir);
    let mut info = Info {
        main: main.map(str::to_string),
        engine: "pdflatex".into(),
        bib: "none".into(),
        index: "none".into(),
        columns: 1,
        ..Info::default()
    };
    let mut packages = std::collections::BTreeSet::new();
    let mut biblatex_backend_bibtex = false;
    let mut uses_bibliography = false;
    let mut program_magic = None;
    let (mut makeindex, mut makeglossaries) = (false, false);
    for rel in tex_files(dir).into_iter().chain(
        crate::util::walk(dir, &|p| p.extension().is_some_and(|e| e == "sty"))
            .into_iter()
            .filter_map(|p| p.strip_prefix(dir).ok().map(Path::to_path_buf)),
    ) {
        let Ok(bytes) = std::fs::read(dir.join(&rel)) else {
            continue;
        };
        let raw = String::from_utf8_lossy(&bytes);
        for l in raw.lines().take(5) {
            let l = l.to_ascii_lowercase();
            if l.contains("!tex") && (l.contains("program") || l.contains("ts-program")) {
                for e in ["xelatex", "lualatex"] {
                    if l.contains(e) {
                        program_magic = Some(e.to_string());
                    }
                }
            }
        }
        let t = uncomment(&raw);
        let is_main = main == Some(&*rel.to_string_lossy());
        // A sibling document (its own `\documentclass` and `\begin{document}`, as in a
        // directory of class samples) says nothing about how the main file builds.
        if main.is_some()
            && !is_main
            && t.contains("\\documentclass")
            && t.contains("\\begin{document}")
        {
            continue;
        }
        if is_main {
            if let Some((opts, names)) = command_args(&t, "\\documentclass").into_iter().next() {
                info.class = names.into_iter().next();
                info.class_options = opts;
            }
        }
        for cmd in ["\\usepackage", "\\RequirePackage"] {
            for (opts, names) in command_args(&t, cmd) {
                for n in names {
                    if n == "biblatex"
                        && opts.iter().any(|o| o.replace(' ', "") == "backend=bibtex")
                    {
                        biblatex_backend_bibtex = true;
                    }
                    packages.insert(n);
                }
            }
        }
        if t.contains("\\makeindex") || t.contains("\\printindex") || t.contains("\\makeglossary") {
            makeindex = true;
        }
        if t.contains("\\makeglossaries") {
            makeglossaries = true;
        }
        if t.contains("\\bibliography{") || t.contains("\\bibliography {") {
            uses_bibliography = true;
        }
    }
    info.packages = packages.into_iter().collect();
    let has = |p: &str| info.packages.iter().any(|x| x == p);
    for (p, e) in [
        ("fontspec", "xelatex"),
        ("unicode-math", "xelatex"),
        ("xeCJK", "xelatex"),
        ("polyglossia", "xelatex"),
        ("luacode", "lualatex"),
        ("luatexja", "lualatex"),
    ] {
        if has(p) && info.engine_reason.is_none() {
            info.engine = e.into();
            info.engine_reason = Some(format!("loads {p}"));
        }
    }
    for (src, e) in [
        ("00README", readme_compiler),
        ("% !TEX program", program_magic),
    ] {
        if let Some(e) = e.filter(|e| e.contains("xelatex") || e.contains("lualatex")) {
            info.engine = if e.contains("lua") {
                "lualatex"
            } else {
                "xelatex"
            }
            .into();
            info.engine_reason = Some(format!("{src} asks for {e}"));
        }
    }
    info.index = match (makeindex, makeglossaries) {
        (true, true) => "makeindex+makeglossaries",
        (true, false) => "makeindex",
        (false, true) => "makeglossaries",
        (false, false) => "none",
    }
    .into();
    let bibs = !crate::util::walk(dir, &|p| p.extension().is_some_and(|e| e == "bib")).is_empty();
    info.has_bbl =
        !crate::util::walk(dir, &|p| p.extension().is_some_and(|e| e == "bbl")).is_empty();
    info.bib = if has("biblatex") && !biblatex_backend_bibtex {
        if bibs {
            "biber"
        } else {
            "none"
        }
    } else if (uses_bibliography || has("biblatex")) && bibs {
        "bibtex"
    } else {
        "none"
    }
    .into();
    let opt = |o: &str| info.class_options.iter().any(|x| x == o);
    let class = info.class.as_deref().unwrap_or("");
    let two = opt("twocolumn")
        || (class == "IEEEtran" && !opt("onecolumn") && !opt("draftcls"))
        || (class.starts_with("revtex")
            && !opt("preprint")
            && (opt("reprint") || !opt("onecolumn")))
        || (class == "acmart"
            && (opt("sigconf") || opt("sigplan") || info.class_options.is_empty()))
        || [
            "cvpr",
            "iccv",
            "eccv-twocolumn",
            "aaai",
            "aaai24",
            "aaai25",
            "aaai26",
            "aaai2026",
            "wacv",
            "icml2026",
            "icml2025",
            "icml2024",
            "acl",
            "naacl",
        ]
        .iter()
        .any(|p| has(p))
        || opt("5p");
    info.columns = if two && !opt("onecolumn") { 2 } else { 1 };
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncomment_keeps_escaped_percent() {
        assert_eq!(uncomment("a % b\n50\\% c % d\n"), "a \n50\\% c \n");
    }

    #[test]
    fn command_args_parse_options_and_lists() {
        let t = "\\usepackage[utf8]{inputenc}\\usepackage{amsmath, amssymb}\\usepackagex{no}";
        let a = command_args(t, "\\usepackage");
        assert_eq!(a.len(), 2);
        assert_eq!(
            a[0],
            (vec!["utf8".to_string()], vec!["inputenc".to_string()])
        );
        assert_eq!(a[1].1, ["amsmath", "amssymb"]);
    }

    #[test]
    fn sniff_formats() {
        assert_eq!(sniff(b"%PDF-1.5", None), Kind::Pdf);
        assert_eq!(sniff(b"\\documentclass{article}", None), Kind::Tex);
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(sniff(&tar, None), Kind::Tar);
        assert_eq!(sniff(&[0x1f, 0x8b, 8], Some(&tar)), Kind::TarGz);
        assert_eq!(
            sniff(&[0x1f, 0x8b, 8], Some(b"\\documentclass")),
            Kind::GzTex
        );
    }

    #[test]
    fn scan_detects_main_engine_and_bib() {
        let d = std::env::temp_dir().join(format!("folio-arxiv-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sec")).expect("mkdir");
        std::fs::write(d.join("paper.tex"), "%\\documentclass{x}\n\\documentclass[twocolumn]{article}\n\\usepackage{fontspec}\n\\begin{document}\\input{sec/a}\\bibliography{refs}\\end{document}\n").expect("w");
        std::fs::write(
            d.join("sec/a.tex"),
            "\\usepackage[backend=biber]{biblatex}% \\usepackage{x}\n",
        )
        .expect("w");
        std::fs::write(
            d.join("sec/standalone.tex"),
            "\\documentclass{standalone}\\begin{document}x\\end{document}",
        )
        .expect("w");
        std::fs::write(d.join("refs.bib"), "@misc{a,title={x}}").expect("w");
        let main = detect_main(&d, None);
        assert_eq!(main.as_deref(), Some("paper.tex"));
        let info = scan(&d, main.as_deref());
        assert_eq!(info.class.as_deref(), Some("article"));
        assert_eq!(info.columns, 2);
        assert_eq!(info.engine, "xelatex");
        assert_eq!(info.bib, "biber");
        assert!(!info.packages.iter().any(|p| p == "x"));
        std::fs::write(d.join("00README.json"), r#"{"sources":[{"filename":"sec/standalone.tex","usage":"toplevel"}],"process":{"compiler":"pdflatex"}}"#).expect("w");
        assert_eq!(detect_main(&d, None).as_deref(), Some("sec/standalone.tex"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
