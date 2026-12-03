//! Package formats (ADR-0010). Each format turns a staged install tree into one file in
//! `target/dist`: a relocatable tarball (`tar.rs`), Debian packages (`deb.rs`) and PyPI
//! wheels (`wheel.rs`); adding one (rpm, a Homebrew tarball) is a new module implementing
//! [`Format`] and a line in [`all`].

mod deb;
mod tar;
mod wheel;

use super::select::Tier;
use crate::util::Result;
use std::path::{Path, PathBuf};

/// What a format packages: one tier, with the binary for the core tier.
#[derive(Debug)]
pub struct Payload<'a> {
    pub tier: Tier,
    pub version: &'a str,
    /// The PEP 440 version (`0.1.0a2`), for the wheels.
    pub pep440: &'a str,
    /// The release binary (core tier only).
    pub binary: Option<&'a Path>,
    /// The assembled data tree of the tier.
    pub tree: &'a Path,
    /// The Debian-format copyright file of the tier.
    pub copyright: &'a str,
    /// `SOURCE_DATE_EPOCH` for file times in the archive.
    pub epoch: u64,
    /// Scratch space for the format.
    pub work: &'a Path,
    /// Where the package goes.
    pub out: &'a Path,
}

/// A package format.
pub trait Format {
    /// The name used by `--formats`.
    fn name(&self) -> &'static str;
    /// Builds the package and returns its path.
    fn build(&self, p: &Payload<'_>) -> Result<PathBuf>;
}

/// Every known format.
pub fn all() -> Vec<Box<dyn Format>> {
    vec![
        Box::new(tar::Tar),
        Box::new(deb::Deb),
        Box::new(wheel::Wheel),
    ]
}

/// The machine name used in file names (`x86_64`) and Debian's (`amd64`).
pub fn arch() -> (&'static str, &'static str) {
    match std::env::consts::ARCH {
        "aarch64" => ("aarch64", "arm64"),
        "x86" => ("i686", "i386"),
        other => (other, if other == "x86_64" { "amd64" } else { other }),
    }
}

/// The highest `GLIBC_x.y` of the binary.
pub fn glibc_of(bin: &Path) -> Result<Vec<u32>> {
    let out = crate::util::capture(std::process::Command::new("objdump").arg("-T").arg(bin))
        .ok_or("`objdump -T` failed (binutils)")?;
    let mut best = vec![0];
    for tok in out.split_whitespace() {
        let t = tok.trim_start_matches('(').trim_end_matches(')');
        if let Some(v) = t.strip_prefix("GLIBC_") {
            let p: Vec<u32> = v.split('.').filter_map(|x| x.parse().ok()).collect();
            if !p.is_empty() && p > best {
                best = p;
            }
        }
    }
    Ok(best)
}

/// Copies a directory tree.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for p in crate::util::walk(from, &|_| true) {
        let rel = p.strip_prefix(from).map_err(|e| e.to_string())?;
        let dst = to.join(rel);
        if let Some(d) = dst.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::copy(&p, &dst).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(())
}

/// Installs the payload under `root` with the given prefix layout:
/// `<root>/<bin>/folio`, `<root>/<share>/folio/<tree>`, `<root>/<share>/doc/<pkg>/copyright`.
pub fn install(p: &Payload<'_>, root: &Path, bin: &str, share: &str) -> Result<()> {
    let _ = std::fs::remove_dir_all(root);
    if let Some(b) = p.binary {
        let d = root.join(bin);
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        let dst = d.join("folio");
        std::fs::copy(b, &dst).map_err(|e| format!("{}: {e}", b.display()))?;
        // the release profile keeps line tables for local backtraces; packages don't
        if crate::util::which("strip").is_some() {
            crate::util::run(std::process::Command::new("strip").arg(&dst))?;
        }
    }
    copy_tree(
        p.tree,
        &root.join(share).join("folio").join(p.tier.tree_dir()),
    )?;
    if p.binary.is_some() {
        // the pinned data-pack index beside the data tree (ADR-0013 §8)
        if let Some((ix, version)) = super::packs::pinned_index() {
            let d = root.join(share).join("folio/packs");
            std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
            std::fs::copy(&ix, d.join(format!("{version}.fpi"))).map_err(|e| e.to_string())?;
            let sig = ix.with_extension("fpi.minisig");
            if sig.is_file() {
                std::fs::copy(&sig, d.join(format!("{version}.fpi.minisig")))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let doc = root.join(share).join("doc").join(p.tier.package());
    std::fs::create_dir_all(&doc).map_err(|e| e.to_string())?;
    std::fs::write(doc.join("copyright"), p.copyright).map_err(|e| e.to_string())?;
    normalize_modes(root, p.epoch)
}

/// Directories and the binary 0755, other files 0644 (independent of the umask), and
/// every mtime `epoch` (reproducible archives whatever the archiver does with times).
fn normalize_modes(root: &Path, epoch: u64) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(epoch);
    let touch = |p: &Path| {
        std::fs::File::open(p)
            .and_then(|f| f.set_modified(time))
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let mut dirs = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", d.display()))?;
        dirs.push(d.clone());
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let exe = p
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n == "bin");
                let mode = if exe { 0o755 } else { 0o644 };
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))
                    .map_err(|e| format!("{}: {e}", p.display()))?;
                touch(&p)?;
            }
        }
    }
    // directories last: creating their entries changed their mtimes
    for d in dirs.iter().rev() {
        touch(d)?;
    }
    Ok(())
}
