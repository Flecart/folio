//! `cargo xtask dist`: the self-contained folio distribution (ADR-0010).
//!
//! ```text
//! cargo xtask dist [--no-build] [--bin FILE] [--formats tar,deb,wheel] [--tiers core,extra]
//!                  [--texmf-root DIR].. [--map FILE] [--allow-drift]
//!     builds the release binary, assembles the data trees from dist/manifest.tsv
//!     (copying from the local TeX Live), and writes the packages to target/dist:
//!     tarballs, .deb files and PyPI wheels (folio-tex, folio-tex-fonts-extra)
//! cargo xtask dist manifest [--tlpdb FILE] [--texmf-root DIR]..
//!     regenerates dist/manifest.tsv from dist/selection.txt, dist/licenses.tsv and
//!     the TeX Live package database
//! cargo xtask dist check [--data-dir DIR] [--bin FILE] [--wheels DIR] [--doc FILE]..
//!                        [--[no-]compare] [--strace]
//!     compiles the corpus and tests/dist against the data tree only (the CI gate;
//!     with --wheels, the binary and tree pip installs from the folio-tex wheel);
//!     with TeX Live installed (or --compare) also against TeX Live: every file found
//!     there must be in the data tree, and the PDFs are compared
//! cargo xtask dist packs [--tlpdb FILE] [--texmf-root DIR].. [--index-version V] [--split MIB]
//!                        [--only PKG,..] [--minisign-key FILE | --test-key] [--pin] [--out DIR]
//!     builds the on-demand data packs and their index into target/packs/<version>/
//!     (ADR-0013; see packs.rs)
//! cargo xtask dist release [--allow-dirty] [--image IMAGE] [--allow-drift] [--texmf-root DIR]..
//!     the reproducible release build (RELEASING.md): the complete corresponding source
//!     (git tree + vendored crates, builds offline), the binary built from it in a
//!     `rust:1.86-bookworm` container with `--network=none`, and every package
//!     `folio-apt/publish.sh` expects, in target/release-artifacts/<debian-version>/
//! ```

pub mod build;
pub(crate) mod check;
mod formats;
pub mod manifest;
pub mod packs;
mod release;
pub mod select;
pub mod version;

use crate::util::{self, Result};
use select::Tier;
use std::path::{Path, PathBuf};

const DEFAULT_TLPDB: &str = "/usr/share/texlive/tlpkg/texlive.tlpdb";
const TLPDB_URL: &str =
    "https://ftp.math.utah.edu/pub/tex/historic/systems/texlive/2023/tlnet-final/tlpkg/texlive.tlpdb.xz";

/// The texmf roots of the local TeX Live: `kpsewhich -var-value TEXMFDIST`, Debian's
/// split trees, and upstream's default.
pub(crate) fn default_roots() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) =
        util::capture(std::process::Command::new("kpsewhich").args(["-var-value", "TEXMFDIST"]))
    {
        let d = d.trim();
        if !d.is_empty() {
            v.push(PathBuf::from(d));
        }
    }
    for d in [
        "/usr/share/texlive/texmf-dist",
        "/usr/share/texmf",
        "/usr/local/texlive/2023/texmf-dist",
    ] {
        let p = PathBuf::from(d);
        if p.is_dir() && !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

/// The Debian form of the workspace version (`0.1.0~alpha1`), used in package names and
/// `DEBIAN/control` (see [`version()`]).
fn version() -> String {
    version::Version::parse(env!("CARGO_PKG_VERSION"))
        .map_or_else(|_| env!("CARGO_PKG_VERSION").to_string(), |v| v.debian())
}

fn epoch() -> u64 {
    if let Some(e) = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        return e;
    }
    util::capture(
        std::process::Command::new("git")
            .current_dir(util::root())
            .args(["log", "-1", "--format=%ct"]),
    )
    .and_then(|s| s.trim().parse().ok())
    .unwrap_or(0)
}

fn dist_dir() -> PathBuf {
    util::root().join("dist")
}

fn out_dir() -> PathBuf {
    util::root().join("target/dist")
}

fn read(p: &Path) -> Result<String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn mib(b: u64) -> String {
    format!("{:.1} MiB", b as f64 / (1024.0 * 1024.0))
}

/// Parsed command-line options.
#[derive(Debug, Default)]
struct Opts {
    no_build: bool,
    bin: Option<PathBuf>,
    formats: Option<Vec<String>>,
    tiers: Option<Vec<Tier>>,
    roots: Vec<PathBuf>,
    map: Option<PathBuf>,
    allow_drift: bool,
    tlpdb: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    wheels: Option<PathBuf>,
    docs: Vec<PathBuf>,
    compare: Option<bool>,
    strace: bool,
    allow_dirty: bool,
    image: Option<String>,
}

fn parse(args: &[String]) -> Result<Opts> {
    let mut o = Opts::default();
    let mut it = args.iter();
    let path = |v: Option<&String>, f: &str| {
        v.map(PathBuf::from)
            .ok_or_else(|| format!("`{f}` needs a value"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-build" => o.no_build = true,
            "--allow-drift" => o.allow_drift = true,
            "--compare" => o.compare = Some(true),
            "--no-compare" => o.compare = Some(false),
            "--strace" => o.strace = true,
            "--allow-dirty" => o.allow_dirty = true,
            "--image" => {
                o.image = Some(it.next().ok_or("`--image` needs a value")?.clone());
            }
            "--bin" => o.bin = Some(path(it.next(), a)?),
            "--map" => o.map = Some(path(it.next(), a)?),
            "--tlpdb" => o.tlpdb = Some(path(it.next(), a)?),
            "--data-dir" => o.data_dir = Some(path(it.next(), a)?),
            "--wheels" => o.wheels = Some(path(it.next(), a)?),
            "--texmf-root" => o.roots.push(path(it.next(), a)?),
            "--doc" => o.docs.push(path(it.next(), a)?),
            "--formats" => {
                o.formats = Some(
                    it.next()
                        .ok_or("`--formats` needs a value")?
                        .split(',')
                        .map(str::to_string)
                        .collect(),
                );
            }
            "--tiers" => {
                let v = it.next().ok_or("`--tiers` needs a value")?;
                o.tiers = Some(
                    v.split(',')
                        .map(|t| Tier::parse(t).ok_or_else(|| format!("unknown tier `{t}`")))
                        .collect::<Result<_>>()?,
                );
            }
            other => return Err(format!("unknown option `{other}` (see `cargo xtask help`)")),
        }
    }
    if o.roots.is_empty() {
        o.roots = default_roots();
    }
    Ok(o)
}

pub fn main(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("manifest") => manifest_cmd(&parse(&args[1..])?),
        Some("check") => check_cmd(&parse(&args[1..])?),
        Some("build") => build_cmd(&parse(&args[1..])?),
        Some("release") => release::release(&parse(&args[1..])?),
        Some("packs") => packs::run(
            &packs::parse(&args[1..], default_roots())?,
            Path::new(DEFAULT_TLPDB),
            &dist_dir(),
        ),
        _ => build_cmd(&parse(args)?),
    }
}

fn manifest_cmd(o: &Opts) -> Result<()> {
    let tlpdb = o
        .tlpdb
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_TLPDB));
    let db_text = std::fs::read_to_string(&tlpdb).map_err(|e| {
        format!(
            "{}: {e}\nThe TeX Live package database is needed to map files to packages and \
             licences. Debian does not install it; download the one of the release the \
             manifest is for and pass --tlpdb:\n  curl -sSfL {TLPDB_URL} | xz -d > texlive.tlpdb",
            tlpdb.display()
        )
    })?;
    let db = manifest::read_tlpdb(&db_text);
    let rules = select::parse(&read(&dist_dir().join("selection.txt"))?)?;
    let lic = manifest::read_licenses(&read(&dist_dir().join("licenses.tsv"))?)?;
    let entries = manifest::build(&rules, &o.roots, &db, &lic)?;
    let text = manifest::write(&entries, &db);
    std::fs::write(dist_dir().join("manifest.tsv"), text).map_err(|e| e.to_string())?;
    println!(
        "dist/manifest.tsv: TeX Live {} (tlpdb revision {})",
        db.release, db.revision
    );
    for (t, (n, b)) in manifest::totals(&entries) {
        println!(
            "  {:<6} {n:>5} files {:>10} (copied files)",
            t.name(),
            mib(b)
        );
    }
    Ok(())
}

/// Builds the release binary and returns its path.
fn binary(o: &Opts) -> Result<PathBuf> {
    if let Some(b) = &o.bin {
        return b
            .canonicalize()
            .map_err(|e| format!("{}: {e}", b.display()));
    }
    if !o.no_build {
        util::run(util::cargo().args(["build", "--release", "-p", "folio-cli"]))?;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| util::root().join("target"), PathBuf::from);
    let b = target.join("release/folio");
    if b.is_file() {
        b.canonicalize()
            .map_err(|e| format!("{}: {e}", b.display()))
    } else {
        Err(format!(
            "{} not found (build with `cargo build --release`)",
            b.display()
        ))
    }
}

fn system_map(o: &Opts) -> Result<PathBuf> {
    if let Some(m) = &o.map {
        return Ok(m.clone());
    }
    util::capture(std::process::Command::new("kpsewhich").arg("pdftex.map"))
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_file())
        .ok_or_else(|| "TeX Live's pdftex.map was not found (kpsewhich); pass --map".to_string())
}

/// Assembles the trees of `tiers` under `target/dist/stage`.
fn stage(
    o: &Opts,
    tiers: &[Tier],
    dir: &Path,
    version: &str,
    epoch: u64,
) -> Result<(manifest::Manifest, Vec<(Tier, PathBuf)>)> {
    let m = manifest::read(&read(&dist_dir().join("manifest.tsv"))?)?;
    let bo = build::Options {
        roots: o.roots.clone(),
        map: system_map(o)?,
        allow_drift: o.allow_drift,
        epoch,
    };
    let mut trees = Vec::new();
    for &t in tiers {
        let tree = dir.join(t.tree_dir());
        let drift = build::assemble(&m, t, &tree, version, &bo)?;
        for d in drift {
            eprintln!("warning: drift: {d}");
        }
        trees.push((t, tree));
    }
    Ok((m, trees))
}

fn build_cmd(o: &Opts) -> Result<()> {
    let bin = binary(o)?;
    let spec = PackageSpec {
        tiers: o.tiers.clone().unwrap_or_else(|| Tier::ALL.to_vec()),
        formats: o.formats.clone(),
        version: version(),
        pep440: version::Version::parse(env!("CARGO_PKG_VERSION"))?.pep440(),
        epoch: epoch(),
        out: out_dir(),
        work: out_dir(),
        extra_copyright: String::new(),
    };
    package(o, &bin, &spec).map(|_| ())
}

/// What [`package`] builds.
#[derive(Debug)]
struct PackageSpec {
    tiers: Vec<Tier>,
    /// `None`: every format.
    formats: Option<Vec<String>>,
    /// The Debian version.
    version: String,
    /// The PEP 440 version (wheels).
    pep440: String,
    epoch: u64,
    /// Where the packages go.
    out: PathBuf,
    /// Scratch space (`stage/`, `work/`).
    work: PathBuf,
    /// Appended to the core package's copyright file.
    extra_copyright: String,
}

/// Assembles the data trees and builds the packages; returns their paths.
fn package(o: &Opts, bin: &Path, spec: &PackageSpec) -> Result<Vec<PathBuf>> {
    let (m, trees) = stage(
        o,
        &spec.tiers,
        &spec.work.join("stage"),
        &spec.version,
        spec.epoch,
    )?;
    let lic = manifest::read_licenses(&read(&dist_dir().join("licenses.tsv"))?)?;
    let texts = build::license_texts(&dist_dir().join("licenses"));
    let out = &spec.out;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let formats: Vec<Box<dyn formats::Format>> = formats::all()
        .into_iter()
        .filter(|f| {
            spec.formats
                .as_ref()
                .is_none_or(|w| w.iter().any(|x| x == f.name()))
        })
        .collect();
    let version = &spec.version;
    println!(
        "\nfolio {version} distribution (TeX Live {} data)",
        m.release
    );
    let mut built = Vec::new();
    for (t, tree) in &trees {
        let prefix = format!("usr/share/folio/{}", t.tree_dir());
        let mut copyright = build::copyright(&m, *t, &prefix, &lic, &texts);
        if *t == Tier::Core {
            copyright.push_str(&spec.extra_copyright);
        }
        let work = spec.work.join("work").join(t.name());
        let payload = formats::Payload {
            tier: *t,
            version,
            pep440: &spec.pep440,
            binary: (*t == Tier::Core).then_some(bin),
            tree,
            copyright: &copyright,
            epoch: spec.epoch,
            work: &work,
            out,
        };
        let files = util::walk(tree, &|_| true).len();
        println!(
            "  {} tree: {files} files, {} ({})",
            t.name(),
            mib(build::du(tree)),
            util::rel(tree)
        );
        for f in &formats {
            let p = f.build(&payload)?;
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            println!("    {:<4} {} ({})", f.name(), util::rel(&p), mib(size));
            built.push(p);
        }
    }
    Ok(built)
}

/// The data tree `dist check` tests: `--data-dir`, else the core tree staged alone (no
/// folio-fonts-extra next to it).
fn check_data_dir(o: &Opts) -> Result<PathBuf> {
    if let Some(d) = &o.data_dir {
        return d
            .canonicalize()
            .map_err(|e| format!("{}: {e}", d.display()));
    }
    let (_, trees) = stage(
        o,
        &[Tier::Core],
        &out_dir().join("check-stage"),
        &version(),
        epoch(),
    )?;
    Ok(trees[0].1.clone())
}

fn check_cmd(o: &Opts) -> Result<()> {
    let (bin, data_dir) = if let Some(w) = &o.wheels {
        check::install_wheel(w, &out_dir().join("check-wheel"))?
    } else {
        (binary(o)?, check_data_dir(o)?)
    };
    let mut docs = check::default_docs();
    docs.extend(o.docs.iter().cloned());
    let co = check::CheckOptions {
        bin,
        data_dir,
        docs,
        // by default whenever a TeX Live is installed (CI): coverage and identical PDFs
        compare: o
            .compare
            .unwrap_or_else(|| util::which("kpsewhich").is_some()),
        strace: o.strace,
        work: out_dir().join("check"),
    };
    check::check(&co)
}
