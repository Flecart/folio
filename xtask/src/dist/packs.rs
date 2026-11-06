//! `cargo xtask dist packs`: the on-demand data packs and their index (ADR-0013).
//!
//! ```text
//! cargo xtask dist packs [--tlpdb FILE] [--texmf-root DIR].. [--index-version V]
//!                        [--split MIB] [--only PKG,..] [--minisign-key FILE | --test-key]
//!                        [--pin] [--tlnet DIR] [--out DIR]
//! ```
//!
//! `--tlnet DIR` takes each package whose TeX Live container (`DIR/<package>.tar.xz`, as
//! in `tlnet/archive`, checked against the tlpdb's SHA-512) is there from the container
//! instead of the local TeX Live. With every container, the build no longer depends on
//! the local installation (Debian's TeX Live splits and patches some packages).
//!
//! Every TeX Live package with run-time files that folio looks up (`tex/`, `fonts/{tfm,
//! vf,type1,enc,map,pk,misc}/`, `bibtex/{bst,csf,bib}/`) becomes one pack, or several when
//! it is larger than `--split` (outlines grouped by font stem, the rest by directory).
//! Packages whose licence is not on the allow-list, and packages not installed locally,
//! are left out and listed in the index with the reason. One generated pack,
//! `pdftex-map`, holds the `pdftex.map` of all included packages' map files (what
//! `updmap` would write).
//!
//! Output, in `target/packs/<version>/`:
//! - `index.fpi` (the index; `folio_data::packs`), `index.fpi.minisig` when signed;
//! - `site/`: the layout a mirror serves (`<version>/index.fpi.gz`,
//!   `<version>/index.fpi.minisig`, `<version>-<h>/<sha256>.tar.gz`, `licenses/`);
//! - `packs.tsv` (one line per pack) and `summary.txt` (the statistics).
//!
//! The build is reproducible: sorted inputs, the canonical tar of `folio-packs`, gzip
//! with mtime 0 at a fixed level. Signing uses the reference `minisign` tool; with
//! `--test-key` a throwaway key is made in `target/packs/<version>/test-key/`.

use super::manifest::{self, License};
use crate::util::{self, Result};
use folio_packs::{gz, sha256, tar};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The default index version.
pub const DEFAULT_VERSION: &str = "tl2023.1";

/// Pack-relevant top directories (the data tree's search paths, SPEC §8.1). Outlines in
/// TrueType/OpenType are not packed: folio does not embed them (SPEC §8.2).
const RELEVANT: &[&str] = &[
    "tex/",
    "fonts/tfm/",
    "fonts/vf/",
    "fonts/type1/",
    "fonts/enc/",
    "fonts/map/",
    "fonts/pk/",
    "fonts/misc/",
    "bibtex/bst/",
    "bibtex/csf/",
    "bibtex/bib/",
];

/// Never packed: `ConTeXt`'s macros (not LaTeX; 20 MB).
const SKIPPED: &[&str] = &["tex/context/"];

/// The map files `updmap` puts in `pdftex.map` before the packages' own (the base-35
/// fonts, as `updmap.cfg`'s defaults select them for pdfTeX).
const BASE_MAPS: &[&str] = &["pdftex35.map"];

/// The path of the generated map in its pack (where `updmap` writes it in TeX Live).
pub const MAP_PATH: &str = "fonts/map/pdftex/updmap/pdftex.map";

/// One TeX Live package, as the tlpdb describes it.
#[derive(Debug, Default, Clone)]
pub struct TlPackage {
    pub name: String,
    pub revision: String,
    pub category: String,
    pub catalogue: Option<String>,
    pub licence: Option<String>,
    /// Run-time files (texmf-dist-relative), with the tlpdb's per-package size.
    pub runfiles: Vec<String>,
    pub runsize: u64,
    pub containersize: u64,
    /// The SHA-512 of the package's `.tar.xz` container.
    pub checksum: String,
    /// `execute addMap`/`addMixedMap` map file names.
    pub maps: Vec<String>,
}

/// Parses every package of a `texlive.tlpdb`.
pub fn read_packages(text: &str) -> (Vec<TlPackage>, String, String) {
    let mut out: Vec<TlPackage> = Vec::new();
    let (mut release, mut revision) = (String::new(), String::new());
    let mut in_run = false;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("name ") {
            out.push(TlPackage {
                name: n.to_string(),
                ..TlPackage::default()
            });
            in_run = false;
            continue;
        }
        let Some(p) = out.last_mut() else { continue };
        if let Some(f) = line.strip_prefix(' ') {
            if in_run {
                let f = f.split_whitespace().next().unwrap_or("");
                let f = f.strip_prefix("RELOC/").unwrap_or(f);
                let f = f.strip_prefix("texmf-dist/").unwrap_or(f);
                p.runfiles.push(f.to_string());
            }
            continue;
        }
        in_run = line.starts_with("runfiles");
        if in_run {
            p.runsize = line
                .split("size=")
                .nth(1)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0)
                * 4096;
        }
        let kv = line.split_once(' ');
        match kv {
            Some(("revision", v)) => p.revision = v.to_string(),
            Some(("category", v)) => p.category = v.to_string(),
            Some(("catalogue", v)) => p.catalogue = Some(v.to_string()),
            Some(("catalogue-license", v)) => p.licence = Some(v.to_string()),
            Some(("containersize", v)) => p.containersize = v.parse().unwrap_or(0),
            Some(("containerchecksum", v)) => p.checksum = v.to_string(),
            Some(("execute", v)) => {
                let mut w = v.split_whitespace();
                if let (Some("addMap" | "addMixedMap"), Some(m)) = (w.next(), w.next()) {
                    p.maps.push(m.to_string());
                }
            }
            Some(("depend", v)) if p.name == "00texlive.config" => {
                if let Some(r) = v.strip_prefix("release/") {
                    release = r.to_string();
                }
                if let Some(r) = v.strip_prefix("revision/") {
                    revision = r.to_string();
                }
            }
            _ => {}
        }
    }
    (out, release, revision)
}

/// A data package (not an architecture-specific binary package, a collection or a
/// scheme).
fn is_data_package(p: &TlPackage) -> bool {
    !p.name.contains('.') && !matches!(p.category.as_str(), "Collection" | "Scheme")
}

/// The pack-relevant files of a package.
fn relevant(p: &TlPackage) -> Vec<String> {
    let mut v: Vec<String> = p
        .runfiles
        .iter()
        .filter(|f| RELEVANT.iter().any(|r| f.starts_with(r)))
        .filter(|f| !SKIPPED.iter().any(|s| f.starts_with(s)))
        .filter(|f| tar::safe_path(f))
        .cloned()
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The licence of a tlpdb `catalogue-license` value: `Ok(id)` when redistributable
/// (allow-listed), `Err(reason)` otherwise.
pub fn classify(catalogue: Option<&str>) -> std::result::Result<String, String> {
    let Some(c) = catalogue.filter(|c| !c.trim().is_empty()) else {
        return Err(
            "the tlpdb gives no licence (add a hand-checked row to dist/licenses.tsv)".into(),
        );
    };
    let mut ids = Vec::new();
    for l in c.split_whitespace() {
        let id = match l {
            "lppl" => "LPPL",
            "lppl1" => "LPPL-1.0",
            "lppl1.2" => "LPPL-1.2",
            "lppl1.3" => "LPPL-1.3",
            "lppl1.3a" => "LPPL-1.3a",
            "lppl1.3c" => "LPPL-1.3c",
            "gpl" => "GPL",
            "gpl1" => "GPL-1",
            "gpl2" => "GPL-2",
            "gpl2+" => "GPL-2+",
            "gpl3" => "GPL-3",
            "gpl3+" => "GPL-3+",
            "lgpl" => "LGPL",
            "lgpl2.1" => "LGPL-2.1",
            "lgpl3" => "LGPL-3",
            "agpl3" => "AGPL-3",
            "mit" => "Expat",
            "x11" => "X11",
            "bsd" => "BSD",
            "bsd2" => "BSD-2-clause",
            "bsd3" => "BSD-3-clause",
            "bsd4" => "BSD-4-clause",
            "isc" => "ISC",
            "pd" => "public-domain",
            "cc0" => "CC0-1.0",
            "ofl" => "OFL-1.1",
            "gfl" => "GFL-1.0",
            "gfsl" => "GFSL",
            "knuth" => "Knuth",
            "apache2" => "Apache-2.0",
            "artistic" => "Artistic",
            "artistic2" => "Artistic-2.0",
            "fdl" => "GFDL",
            "eupl" => "EUPL",
            "cc-by-1" => "CC-BY-1.0",
            "cc-by-2" => "CC-BY-2.0",
            "cc-by-3" => "CC-BY-3.0",
            "cc-by-4" => "CC-BY-4.0",
            "cc-by-sa-1" => "CC-BY-SA-1.0",
            "cc-by-sa-2" => "CC-BY-SA-2.0",
            "cc-by-sa-3" => "CC-BY-SA-3.0",
            "cc-by-sa-4" => "CC-BY-SA-4.0",
            // free by TeX Live's review, terms in the package
            "other-free" => "other-free",
            other => {
                return Err(format!(
                    "licence `{other}` is not on the allow-list (non-free or unknown)"
                ))
            }
        };
        ids.push(id);
    }
    Ok(ids.join(" and "))
}

/// The font stem of an outline file (`sfrm1000.pfb` -> `sfrm`, `NotoSerif-Bold.pfb` ->
/// `NotoSerif-Bold`), for grouping a big font package's outlines.
fn stem(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    let base = base.split('.').next().unwrap_or(base);
    let s = base.trim_end_matches(|c: char| c.is_ascii_digit());
    if s.is_empty() { base } else { s }.to_string()
}

/// A built pack's (tar size, sha256, gz size), filled in by a worker thread.
type Slot = std::sync::Mutex<Option<Result<(u64, String, u64)>>>;

/// One pack to build.
#[derive(Debug, Clone)]
struct Plan {
    name: String,
    package: String,
    files: Vec<String>,
    /// Where its files are (the package's container, or the local TeX Live).
    roots: Vec<PathBuf>,
    /// Generated content (the map pack), by path.
    generated: Vec<(String, Vec<u8>)>,
    licence: String,
}

/// Groups (key, files, size) greedily, in order, into chunks of at most `limit` bytes.
fn chunks(groups: Vec<(String, Vec<String>, u64)>, limit: u64) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>, u64)> = Vec::new();
    for (k, files, size) in groups {
        match out.last_mut() {
            Some(c) if c.2 + size <= limit => {
                c.1.extend(files);
                c.2 += size;
            }
            _ => out.push((k, files, size)),
        }
    }
    out.into_iter().map(|(k, f, _)| (k, f)).collect()
}

/// Splits a package's files into packs of at most `limit` bytes: the outlines grouped
/// by stem, the other files by directory. A package that fits is one pack.
fn split(pkg: &str, files: Vec<(String, u64)>, limit: u64) -> Vec<(String, Vec<String>)> {
    let total: u64 = files.iter().map(|f| f.1).sum();
    if total <= limit {
        return vec![(pkg.to_string(), files.into_iter().map(|f| f.0).collect())];
    }
    let sizes: BTreeMap<String, u64> = files.iter().cloned().collect();
    let (outlines, rest): (Vec<_>, Vec<_>) = files
        .into_iter()
        .partition(|(p, _)| p.starts_with("fonts/type1/"));
    let mut out = Vec::new();
    let group = |v: Vec<(String, u64)>, key: &dyn Fn(&str) -> String| {
        let mut g: BTreeMap<String, (Vec<String>, u64)> = BTreeMap::new();
        for (p, s) in v {
            let e = g.entry(key(&p)).or_default();
            e.0.push(p);
            e.1 += s;
        }
        // a group larger than a pack is cut into its files (thousands of TFMs in one
        // directory), keyed by the font stem
        let mut v = Vec::new();
        for (k, (f, s)) in g {
            if s <= limit {
                v.push((k, f, s));
            } else {
                for p in f {
                    let size = sizes.get(&p).copied().unwrap_or(0);
                    v.push((stem(&p), vec![p], size));
                }
            }
        }
        v
    };
    let rest_total: u64 = rest.iter().map(|f| f.1).sum();
    if !rest.is_empty() {
        if rest_total <= limit {
            out.push((pkg.to_string(), rest.into_iter().map(|f| f.0).collect()));
        } else {
            let dir = |p: &str| p.rsplit_once('/').map_or("", |d| d.0).to_string();
            for (i, (k, f)) in chunks(group(rest, &dir), limit).into_iter().enumerate() {
                let tail = k.rsplit('/').next().unwrap_or(&k).to_string();
                let name = if i == 0 {
                    pkg.to_string()
                } else {
                    format!("{pkg}@{tail}")
                };
                out.push((name, f));
            }
        }
    }
    for (k, f) in chunks(group(outlines, &stem), limit) {
        out.push((format!("{pkg}@{k}"), f));
    }
    // unique names (two chunks may start with the same key)
    let mut seen = BTreeSet::new();
    for (n, _) in &mut out {
        let mut cand = n.clone();
        let mut i = 2;
        while !seen.insert(cand.clone()) {
            cand = format!("{n}-{i}");
            i += 1;
        }
        *n = cand;
    }
    out
}

/// Options of `dist packs`.
#[derive(Debug, Default)]
pub struct Options {
    pub tlpdb: Option<PathBuf>,
    pub roots: Vec<PathBuf>,
    pub version: Option<String>,
    pub out: Option<PathBuf>,
    pub split_mib: Option<u64>,
    pub only: Option<Vec<String>>,
    pub key: Option<PathBuf>,
    pub test_key: bool,
    pub pin: bool,
    /// A directory of TeX Live `<package>.tar.xz` containers (`tlnet/archive`).
    pub tlnet: Option<PathBuf>,
}

pub fn parse(args: &[String], roots: Vec<PathBuf>) -> Result<Options> {
    let mut o = Options {
        roots,
        ..Options::default()
    };
    let mut explicit_roots = Vec::new();
    let mut it = args.iter();
    let val =
        |v: Option<&String>, f: &str| v.cloned().ok_or_else(|| format!("`{f}` needs a value"));
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tlpdb" => o.tlpdb = Some(PathBuf::from(val(it.next(), a)?)),
            "--texmf-root" => explicit_roots.push(PathBuf::from(val(it.next(), a)?)),
            "--index-version" => o.version = Some(val(it.next(), a)?),
            "--out" => o.out = Some(PathBuf::from(val(it.next(), a)?)),
            "--split" => {
                o.split_mib = Some(val(it.next(), a)?.parse().map_err(|_| "bad --split")?);
            }
            "--only" => o.only = Some(val(it.next(), a)?.split(',').map(str::to_string).collect()),
            "--minisign-key" => o.key = Some(PathBuf::from(val(it.next(), a)?)),
            "--test-key" => o.test_key = true,
            "--tlnet" => o.tlnet = Some(PathBuf::from(val(it.next(), a)?)),
            "--pin" => o.pin = true,
            other => return Err(format!("unknown option `{other}` for `dist packs`")),
        }
    }
    if !explicit_roots.is_empty() {
        o.roots = explicit_roots;
    }
    Ok(o)
}

/// Finds `rel` under the first root that has it.
fn locate(roots: &[PathBuf], rel: &str) -> Option<PathBuf> {
    roots.iter().map(|r| r.join(rel)).find(|p| p.is_file())
}

fn mib(b: u64) -> String {
    format!("{:.1} MiB", b as f64 / (1024.0 * 1024.0))
}

/// The size distribution line of `sizes`.
fn distribution(sizes: &mut [u64]) -> String {
    if sizes.is_empty() {
        return "none".into();
    }
    sizes.sort_unstable();
    let q = |f: f64| sizes[((sizes.len() - 1) as f64 * f) as usize];
    let kib = |b: u64| format!("{:.0} KiB", b as f64 / 1024.0);
    format!(
        "median {}, p90 {}, p99 {}, max {}",
        kib(q(0.5)),
        kib(q(0.9)),
        kib(q(0.99)),
        kib(q(1.0))
    )
}

/// The minisign tool, if installed.
fn minisign() -> Option<PathBuf> {
    std::env::var_os("MINISIGN")
        .map(PathBuf::from)
        .or_else(|| util::which("minisign"))
}

#[allow(clippy::too_many_lines)]
pub fn run(o: &Options, tlpdb_default: &Path, dist: &Path) -> Result<()> {
    let tlpdb = o
        .tlpdb
        .clone()
        .unwrap_or_else(|| tlpdb_default.to_path_buf());
    let text = std::fs::read_to_string(&tlpdb)
        .map_err(|e| format!("{}: {e} (pass --tlpdb)", tlpdb.display()))?;
    let (pkgs, release, tlrev) = read_packages(&text);
    let version = o
        .version
        .clone()
        .unwrap_or_else(|| DEFAULT_VERSION.to_string());
    if !version
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
    {
        return Err(format!(
            "bad index version `{version}` (letters, digits, `.`, `_`)"
        ));
    }
    let out = o
        .out
        .clone()
        .unwrap_or_else(|| util::root().join("target/packs"))
        .join(&version);
    let limit = o.split_mib.unwrap_or(4) * 1024 * 1024;
    // unpacked TeX Live containers, kept between builds
    let out_parent = out.parent().unwrap_or(&out).join("tlnet-unpacked");
    let overrides = manifest::read_licenses(
        &std::fs::read_to_string(dist.join("licenses.tsv")).map_err(|e| e.to_string())?,
    )?;
    println!(
        "dist packs: TeX Live {release} (tlpdb revision {tlrev}), index {version}, split at {}",
        mib(limit)
    );

    // ---- whole-TeX-Live statistics (from the tlpdb alone) ----
    let data: Vec<&TlPackage> = pkgs
        .iter()
        .filter(|p| is_data_package(p) && !p.runfiles.is_empty())
        .filter(|p| o.only.as_ref().is_none_or(|w| w.contains(&p.name)))
        .collect();
    let mut summary = String::new();
    let tl_run: u64 = data.iter().map(|p| p.runsize).sum();
    let tl_xz: u64 = data.iter().map(|p| p.containersize).sum();
    let _ = writeln!(
        summary,
        "TeX Live {release}: {} data packages with run-time files, {} of run-time files \
         (tlpdb sizes), {} as TeX Live's .tar.xz containers",
        data.len(),
        mib(tl_run),
        mib(tl_xz)
    );

    // ---- plan ----
    let mut plans: Vec<Plan> = Vec::new();
    let mut excluded: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut maps: Vec<(String, String, PathBuf)> = Vec::new(); // (package, map name, file)
    let mut free_run = 0u64;
    for p in &data {
        let files = relevant(p);
        if files.is_empty() {
            continue;
        }
        let lic = overrides.get(&p.name).map_or_else(
            || classify(p.licence.as_deref()),
            |l: &License| Ok(l.id.clone()),
        );
        let lic = match lic {
            Ok(l) => l,
            Err(why) => {
                excluded.push((p.name.clone(), why, files));
                continue;
            }
        };
        free_run += p.runsize;
        // the package's own TeX Live container when there is one (the reproducible
        // source), else the local TeX Live
        let roots = match &o.tlnet {
            Some(d) if d.join(format!("{}.tar.xz", p.name)).is_file() => {
                // relocated containers hold texmf-dist-relative paths, the others
                // `texmf-dist/...`
                let u = unpack_container(d, p, &out_parent)?;
                vec![u.join("texmf-dist"), u]
            }
            _ => o.roots.clone(),
        };
        let mut sized = Vec::new();
        let mut missing = 0;
        for f in &files {
            match locate(&roots, f).and_then(|q| std::fs::metadata(q).ok()) {
                Some(m) => sized.push((f.clone(), m.len())),
                None => missing += 1,
            }
        }
        if missing > 0 {
            excluded.push((
                p.name.clone(),
                format!(
                    "not installed where this index was built ({missing} of {} files missing)",
                    files.len()
                ),
                files,
            ));
            continue;
        }
        for m in &p.maps {
            if let Some(f) = files
                .iter()
                .find(|f| f.starts_with("fonts/map/") && f.rsplit('/').next() == Some(m.as_str()))
            {
                if let Some(q) = locate(&roots, f) {
                    maps.push((p.name.clone(), m.clone(), q));
                }
            }
        }
        for (name, fs) in split(&p.name, sized, limit) {
            plans.push(Plan {
                name,
                package: format!("{}@{}", p.name, p.revision),
                files: fs,
                generated: Vec::new(),
                licence: lic.clone(),
                roots: roots.clone(),
            });
        }
    }
    // updmap writes the base-35 fonts' map first (pdftexDownloadBase14 true: the URW
    // fonts are embedded). It is in `texlive-scripts`, which has no catalogue licence;
    // its header says "public domain" (Thomas Esser, 2002).
    for base in BASE_MAPS.iter().rev() {
        let f = pkgs
            .iter()
            .flat_map(|p| p.runfiles.iter().map(move |f| (p, f)))
            .find(|(_, f)| f.starts_with("fonts/map/") && f.ends_with(&format!("/{base}")));
        if let Some((p, f)) = f {
            if let Some(q) = locate(&o.roots, f) {
                maps.insert(0, (p.name.clone(), (*base).to_string(), q));
            }
        }
    }
    // the generated map: every included package's map files, in package order (updmap)
    if !maps.is_empty() {
        let mut text = format!(
            "% pdftex.map of the folio data packs, index {version} (TeX Live {release}, \
             tlpdb revision {tlrev}).\n% The map files of the packed packages, as updmap \
             concatenates them; the first line for a font wins.\n"
        );
        let mut seen = BTreeSet::new();
        for (pkg, m, f) in &maps {
            if !seen.insert(m.clone()) {
                continue;
            }
            let body = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
            let _ = writeln!(text, "% {pkg}: {m}");
            text.push_str(&body);
            if !body.ends_with('\n') {
                text.push('\n');
            }
        }
        plans.push(Plan {
            name: "pdftex-map".into(),
            package: format!("generated@{tlrev}"),
            files: Vec::new(),
            generated: vec![(MAP_PATH.to_string(), text.into_bytes())],
            roots: Vec::new(),
            licence: "various (the map files of the packs it lists)".into(),
        });
    }
    plans.sort_by(|a, b| a.name.cmp(&b.name));
    excluded.sort_by(|a, b| a.0.cmp(&b.0));

    // ---- build the packs (in parallel; each is deterministic) ----
    let site = out.join("site");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&site).map_err(|e| e.to_string())?;
    let jobs = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<Slot> = plans.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(plan) = plans.get(i) else { break };
                let r = build_pack(plan, &version, &release, &tlrev, &site);
                if let Ok(mut slot) = results[i].lock() {
                    *slot = Some(r);
                }
            });
        }
    });
    let mut built = Vec::new();
    for (plan, r) in plans.iter().zip(results) {
        let r = r
            .into_inner()
            .ok()
            .flatten()
            .ok_or_else(|| format!("pack {} was not built", plan.name))??;
        built.push((plan, r));
    }

    // ---- the index ----
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    let mut lines: Vec<(String, String, String)> = Vec::new(); // (name, dir, ref)
    let mut seen_paths = BTreeSet::new();
    let mut add = |path: &str, r: String, lines: &mut Vec<(String, String, String)>| {
        if !seen_paths.insert(path.to_string()) {
            return;
        }
        if let Some((d, n)) = path.rsplit_once('/') {
            dirs.insert(d.to_string());
            lines.push((n.to_string(), d.to_string(), r));
        }
    };
    for (i, (plan, _)) in built.iter().enumerate() {
        for f in plan.files.iter().chain(plan.generated.iter().map(|g| &g.0)) {
            add(f, i.to_string(), &mut lines);
        }
    }
    for (i, (_, _, files)) in excluded.iter().enumerate() {
        for f in files {
            add(f, format!("x{i}"), &mut lines);
        }
    }
    let dir_ids: BTreeMap<&str, usize> = dirs
        .iter()
        .enumerate()
        .map(|(i, d)| (d.as_str(), i))
        .collect();
    lines.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()).then(a.1.cmp(&b.1)));
    let mut ix = format!(
        "{}\nindex {version}\ntexlive {release} {tlrev}\npacks {}\nexcluded {}\ndirs {}\nfiles {}\n",
        folio_data::packs::MAGIC,
        built.len(),
        excluded.len(),
        dirs.len(),
        lines.len()
    );
    for (plan, (size, hash, gzsize)) in &built {
        let n = plan.files.len() + plan.generated.len() + 1;
        let _ = writeln!(
            ix,
            "P\t{}\t{n}\t{size}\t{hash}\t{gzsize}\t{}\t{}",
            plan.name, plan.licence, plan.package
        );
    }
    for (p, why, _) in &excluded {
        let _ = writeln!(ix, "X\t{p}\t{why}");
    }
    for d in &dirs {
        let _ = writeln!(ix, "D\t{d}");
    }
    for (n, d, r) in &lines {
        let _ = writeln!(ix, "{n}\t{}\t{r}", dir_ids[d.as_str()]);
    }
    // round trip through the client's reader
    let parsed = folio_data::packs::Index::parse(ix.clone().into_bytes())
        .map_err(|e| format!("the index does not parse: {e}"))?;
    let index_hash = sha256::sha256_hex(ix.as_bytes());
    std::fs::write(out.join("index.fpi"), &ix).map_err(|e| e.to_string())?;
    let vdir = site.join(&version);
    std::fs::create_dir_all(&vdir).map_err(|e| e.to_string())?;
    let ixgz = gz::compress(ix.as_bytes(), 9);
    std::fs::write(vdir.join("index.fpi.gz"), &ixgz).map_err(|e| e.to_string())?;

    // ---- licences ----
    let ldir = site.join("licenses");
    std::fs::create_dir_all(&ldir).map_err(|e| e.to_string())?;
    let mut used: BTreeSet<String> = BTreeSet::new();
    for (plan, _) in &built {
        for l in plan.licence.split(" and ") {
            used.insert(l.to_string());
        }
    }
    let mut no_text = Vec::new();
    for l in &used {
        match licence_text(l, dist, &o.roots) {
            Some(t) => {
                std::fs::write(ldir.join(format!("{l}.txt")), t).map_err(|e| e.to_string())?;
            }
            None => no_text.push(l.clone()),
        }
    }

    // ---- signature ----
    let key = if o.test_key {
        Some(test_key(&out)?)
    } else {
        o.key.clone()
    };
    if let Some(k) = &key {
        let tool = minisign()
            .ok_or("minisign is not installed (apt install minisign), or set MINISIGN")?;
        let comment = format!("folio-pack-index {version} sha256 {index_hash}");
        util::run(
            std::process::Command::new(tool)
                .args(["-S", "-s"])
                .arg(k)
                .arg("-m")
                .arg(out.join("index.fpi"))
                .arg("-x")
                .arg(out.join("index.fpi.minisig"))
                .args(["-t", &comment]),
        )?;
        std::fs::copy(
            out.join("index.fpi.minisig"),
            vdir.join("index.fpi.minisig"),
        )
        .map_err(|e| e.to_string())?;
    }

    // ---- reports ----
    let mut tsv = String::from("# pack\tfiles\ttar-bytes\tgz-bytes\tlicence\tsource\tsha256\n");
    for (plan, (size, hash, gzsize)) in &built {
        let _ = writeln!(
            tsv,
            "{}\t{}\t{size}\t{gzsize}\t{}\t{}\t{hash}",
            plan.name,
            plan.files.len() + plan.generated.len() + 1,
            plan.licence,
            plan.package
        );
    }
    std::fs::write(out.join("packs.tsv"), tsv).map_err(|e| e.to_string())?;
    let total_tar: u64 = built.iter().map(|b| b.1 .0).sum();
    let total_gz: u64 = built.iter().map(|b| b.1 .2).sum();
    let nonfree: Vec<&(String, String, Vec<String>)> = excluded
        .iter()
        .filter(|e| !e.1.starts_with("not installed"))
        .collect();
    let absent = excluded.len() - nonfree.len();
    let _ = writeln!(
        summary,
        "redistributable (licence on the allow-list): {} of run-time files; left out for \
         their licence: {} packages ({})",
        mib(free_run),
        nonfree.len(),
        nonfree
            .iter()
            .map(|e| e.0.as_str())
            .take(12)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        summary,
        "left out because not installed here: {absent} packages"
    );
    let mut tars: Vec<u64> = built.iter().map(|b| b.1 .0).collect();
    let mut gzs: Vec<u64> = built.iter().map(|b| b.1 .2).collect();
    let _ = writeln!(
        summary,
        "packs: {} ({} source packages, {} split), {} uncompressed, {} compressed",
        built.len(),
        built
            .iter()
            .map(|b| b.0.package.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        built.iter().filter(|b| b.0.name.contains('@')).count(),
        mib(total_tar),
        mib(total_gz)
    );
    let _ = writeln!(summary, "pack size (tar): {}", distribution(&mut tars));
    let _ = writeln!(summary, "pack size (gz):  {}", distribution(&mut gzs));
    let _ = writeln!(
        summary,
        "index: {} files, {} directories, {} bytes ({} gzipped); lookup memory {} bytes",
        lines.len(),
        dirs.len(),
        ix.len(),
        ixgz.len(),
        parsed.memory()
    );
    let _ = writeln!(summary, "index sha256: {index_hash}");
    if !no_text.is_empty() {
        let _ = writeln!(
            summary,
            "licences without a text file (the pack notice points to CTAN): {}",
            no_text.join(", ")
        );
    }
    let mut shards = BTreeMap::new();
    for (_, (_, h, _)) in &built {
        *shards.entry(h[..1].to_string()).or_insert(0usize) += 1;
    }
    let _ = writeln!(
        summary,
        "largest shard: {} packs (a GitHub release holds 1000 assets)",
        shards.values().max().unwrap_or(&0)
    );
    std::fs::write(out.join("summary.txt"), &summary).map_err(|e| e.to_string())?;
    print!("{summary}");
    println!("wrote {}", util::rel(&out));
    if key.is_none() {
        println!(
            "unsigned: sign with `minisign -S -s <key> -m {0}/index.fpi -x {0}/index.fpi.minisig \
             -t 'folio-pack-index {version} sha256 {index_hash}'` and copy the signature to \
             site/{version}/ (RELEASING.md)",
            util::rel(&out)
        );
    }
    if o.pin {
        write_pin(&dist.join("packs-pin.txt"), &version, &index_hash)?;
        println!("dist/packs-pin.txt: index {version} sha256 {index_hash}");
    }
    Ok(())
}

/// The text of licence `id`: folio's hand-checked texts (`dist/licenses`), the LPPL
/// versions LaTeX ships, Debian's common licences.
fn licence_text(id: &str, dist: &Path, roots: &[PathBuf]) -> Option<Vec<u8>> {
    let own = |n: &str| std::fs::read(dist.join("licenses").join(format!("{n}.txt"))).ok();
    let common = |n: &str| std::fs::read(format!("/usr/share/common-licenses/{n}")).ok();
    let latex = |n: &str| {
        ["doc/latex/base/", "doc/latex/latex-base/"]
            .iter()
            .find_map(|d| {
                [format!("{d}{n}"), format!("{d}{n}.gz")]
                    .iter()
                    .find_map(|f| locate(roots, f))
            })
            .and_then(|p| manifest::read_source(&p).ok())
    };
    match id {
        "LPPL" | "LPPL-1.3" | "LPPL-1.3a" | "LPPL-1.3c" => own("LPPL-1.3c+"),
        "LPPL-1.0" => latex("lppl-1-0.txt"),
        "LPPL-1.2" => latex("lppl-1-2.txt"),
        "GPL-2+" | "GPL" => common("GPL-2"),
        "GPL-3+" => common("GPL-3"),
        "LGPL" => common("LGPL-2.1"),
        "BSD" => common("BSD"),
        other => own(other).or_else(|| common(other)),
    }
}

/// Builds one pack: its canonical tar (with its notice), gzipped into the site.
fn build_pack(
    plan: &Plan,
    version: &str,
    release: &str,
    tlrev: &str,
    site: &Path,
) -> Result<(u64, String, u64)> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for f in &plan.files {
        let p = locate(&plan.roots, f).ok_or_else(|| format!("{f}: vanished"))?;
        files.push((
            f.clone(),
            std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?,
        ));
    }
    files.extend(plan.generated.iter().cloned());
    let (pkg, rev) = plan.package.split_once('@').unwrap_or((&plan.package, ""));
    let notice = if pkg == "generated" {
        format!(
            "folio data pack {name} (index {version})\n\nGenerated from the map files of \
             the packs of index {version} (TeX Live {release}, tlpdb revision {tlrev}), \
             concatenated as TeX Live's updmap does. Each line is under the licence of \
             the package it comes from (named in the comment above its block).\n",
            name = plan.name
        )
    } else {
        format!(
            "folio data pack {name} (index {version})\n\n\
             Source: TeX Live {release} package `{pkg}`, revision {rev} (tlpdb revision \
             {tlrev}).\nLicence: {lic}\n\n\
             These are unmodified copies of run-time files of that package: those under \
             tex/, fonts/ and bibtex/ that folio looks up{part}. The complete work, with \
             its documentation and sources, is available from CTAN \
             (https://ctan.org/pkg/{pkg}) and from TeX Live {release} \
             (https://ftp.math.utah.edu/pub/tex/historic/systems/texlive/{release}/\
             tlnet-final/archive/{pkg}.tar.xz). The licence texts are in licenses/ next to \
             the packs; where the licence is the LPPL, this notice is the statement of \
             where the complete, unmodified work is (LPPL clause 6d).\n",
            name = plan.name,
            lic = plan.licence,
            part = if plan.name.contains('@') {
                " (one part; the package is split into several packs)"
            } else {
                ""
            },
        )
    };
    files.push((tar::NOTICE.to_string(), notice.into_bytes()));
    let t = tar::write(&mut files)?;
    let hash = sha256::sha256_hex(&t);
    let z = gz::compress(&t, 9);
    let dir = site.join(format!("{version}-{}", &hash[..1]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{hash}.tar.gz")), &z).map_err(|e| e.to_string())?;
    Ok((t.len() as u64, hash, z.len() as u64))
}

/// The pinned index (`dist/packs-pin.txt`) when `cargo xtask dist packs` has built it
/// (`target/packs/<version>/index.fpi`, with the pinned hash), for the core package.
pub fn pinned_index() -> Option<(PathBuf, String)> {
    let pin = folio_packs::pin::Pin::parse(
        &std::fs::read_to_string(util::root().join("dist/packs-pin.txt")).ok()?,
    );
    let p = util::root()
        .join("target/packs")
        .join(&pin.index)
        .join("index.fpi");
    let ok = std::fs::read(&p).is_ok_and(|b| sha256::sha256_hex(&b) == pin.sha256);
    if !ok {
        eprintln!(
            "warning: the pinned pack index {} is not built (cargo xtask dist packs); the \
             package will fetch it on first use",
            pin.index
        );
        return None;
    }
    Some((p, pin.index))
}

/// Unpacks TeX Live's container of `p` (checked against the tlpdb's SHA-512) into
/// `<cache>/<package>-<revision>/` and returns that directory (a texmf-dist root).
fn unpack_container(dir: &Path, p: &TlPackage, cache: &Path) -> Result<PathBuf> {
    let dest = cache.join(format!("{}-{}", p.name, p.revision));
    if dest.join(".complete").is_file() {
        return Ok(dest);
    }
    let xz = dir.join(format!("{}.tar.xz", p.name));
    let sum = util::capture(std::process::Command::new("sha512sum").arg(&xz))
        .and_then(|o| o.split_whitespace().next().map(str::to_string))
        .ok_or_else(|| format!("sha512sum {} failed", xz.display()))?;
    if sum != p.checksum {
        return Err(format!(
            "{}: SHA-512 {sum}, the tlpdb says {}",
            xz.display(),
            p.checksum
        ));
    }
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    util::run(
        std::process::Command::new("tar")
            .arg("-xJf")
            .arg(&xz)
            .arg("-C")
            .arg(&dest),
    )?;
    std::fs::write(dest.join(".complete"), "").map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Makes a throwaway Minisign key (no password) in `<out>/test-key/`.
fn test_key(out: &Path) -> Result<PathBuf> {
    let tool =
        minisign().ok_or("--test-key needs minisign (apt install minisign), or set MINISIGN")?;
    let d = out.join("test-key");
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let (sk, pk) = (d.join("minisign.key"), d.join("minisign.pub"));
    util::run(
        std::process::Command::new(tool)
            .args(["-G", "-W", "-f", "-p"])
            .arg(&pk)
            .arg("-s")
            .arg(&sk),
    )?;
    println!(
        "throwaway test key: {} (trust it with FOLIO_PACKS_PUBKEY)",
        util::rel(&pk)
    );
    Ok(sk)
}

/// Updates the `index` and `sha256` lines of the pin file.
fn write_pin(p: &Path, version: &str, hash: &str) -> Result<()> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let out: String = text
        .lines()
        .map(|l| {
            if l.starts_with("index ") {
                format!("index {version}\n")
            } else if l.starts_with("sha256 ") {
                format!("sha256 {hash}\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    std::fs::write(p, out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_and_stems() {
        assert_eq!(classify(Some("lppl1.3c")), Ok("LPPL-1.3c".into()));
        assert_eq!(classify(Some("gpl ofl")), Ok("GPL and OFL-1.1".into()));
        assert!(classify(Some("nosell")).is_err());
        assert!(classify(None).is_err());
        assert_eq!(stem("fonts/type1/public/cm-super/sfrm1000.pfb"), "sfrm");
        assert_eq!(stem("fonts/type1/x/NotoSerif-Bold.pfb"), "NotoSerif-Bold");
    }

    #[test]
    fn big_packages_split_by_stem() {
        let mut files: Vec<(String, u64)> = (0..10)
            .map(|i| (format!("fonts/type1/x/a{i}.pfb"), 300))
            .collect();
        files.extend((0..10).map(|i| (format!("fonts/type1/x/b{i}.pfb"), 300)));
        files.push(("fonts/tfm/x/a10.tfm".into(), 10));
        let s = split("p", files, 3500);
        let names: Vec<&str> = s.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, vec!["p", "p@a", "p@b"]);
        assert_eq!(s[1].1.len(), 10);
        assert_eq!(
            split("q", vec![("tex/latex/q/q.sty".into(), 5)], 10).len(),
            1
        );
    }

    #[test]
    fn tlpdb_packages() {
        let (p, rel, rev) = read_packages(
            "name 00texlive.config\ndepend release/2023\ndepend revision/70616\n\n\
             name foo\ncategory Package\nrevision 12\ncatalogue-license lppl1.3c\n\
             execute addMap foo.map\nrunfiles size=2\n texmf-dist/tex/latex/foo/foo.sty\n \
             RELOC/fonts/map/dvips/foo/foo.map\n texmf-dist/doc/x\n",
        );
        assert_eq!((rel.as_str(), rev.as_str()), ("2023", "70616"));
        let foo = &p[1];
        assert_eq!(foo.maps, vec!["foo.map"]);
        assert_eq!(
            relevant(foo),
            vec!["fonts/map/dvips/foo/foo.map", "tex/latex/foo/foo.sty"]
        );
        assert_eq!(foo.runsize, 8192);
    }
}
