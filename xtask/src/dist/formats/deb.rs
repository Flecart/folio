//! A Debian package built with `dpkg-deb --build` from a generated `DEBIAN/control`
//! (no cargo-deb). The core package depends only on the C runtime; TeX Live is a
//! `Suggests` (the long-tail fallback tree and the `pdflatex` fallback engine, ADR-0010).

use super::{arch, install, Format, Payload};
use crate::dist::select::Tier;
use crate::util::{self, Result};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Deb;

/// The shared libraries the binary needs (`readelf -d`).
fn needed(bin: &Path) -> Result<Vec<String>> {
    let out = util::capture(Command::new("readelf").arg("-d").arg(bin))
        .ok_or("`readelf -d` failed (binutils is needed to compute Depends)")?;
    Ok(out
        .lines()
        .filter(|l| l.contains("(NEEDED)"))
        .filter_map(|l| l.split('[').nth(1)?.split(']').next().map(str::to_string))
        .collect())
}

/// The highest `GLIBC_x.y` symbol version the binary uses (`objdump -T`).
fn glibc_version(bin: &Path) -> Result<String> {
    let out = util::capture(Command::new("objdump").arg("-T").arg(bin))
        .ok_or("`objdump -T` failed (binutils is needed to compute Depends)")?;
    let mut best: Vec<u32> = vec![2, 17];
    for tok in out.split_whitespace() {
        let v = tok.trim_start_matches('(').trim_end_matches(')');
        if let Some(v) = v.strip_prefix("GLIBC_") {
            let parts: Vec<u32> = v.split('.').filter_map(|x| x.parse().ok()).collect();
            if !parts.is_empty() && parts > best {
                best = parts;
            }
        }
    }
    Ok(best
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("."))
}

/// `Depends` of the binary: the Debian packages of its shared libraries.
fn depends(bin: &Path) -> Result<String> {
    let glibc = glibc_version(bin)?;
    let mut deps = BTreeSet::new();
    for lib in needed(bin)? {
        let dep = match lib.as_str() {
            "libc.so.6"
            | "libm.so.6"
            | "libpthread.so.0"
            | "libdl.so.2"
            | "librt.so.1"
            | "ld-linux-x86-64.so.2"
            | "ld-linux-aarch64.so.1" => format!("libc6 (>= {glibc})"),
            "libgcc_s.so.1" => "libgcc-s1 (>= 4.2)".to_string(),
            other => {
                return Err(format!(
                    "no Debian package known for `{other}` (formats/deb.rs)"
                ))
            }
        };
        deps.insert(dep);
    }
    Ok(deps.into_iter().collect::<Vec<_>>().join(", "))
}

impl Format for Deb {
    fn name(&self) -> &'static str {
        "deb"
    }

    fn build(&self, p: &Payload<'_>) -> Result<PathBuf> {
        if util::which("dpkg-deb").is_none() {
            return Err("dpkg-deb is not installed".into());
        }
        let (_, debarch) = arch();
        let root = p.work.join("deb").join(p.tier.package());
        install(p, &root, "usr/bin", "usr/share")?;
        let installed_kib = crate::dist::build::du(&root).div_ceil(1024);
        let (arch_field, deps, extra) = match p.tier {
            Tier::Core => {
                let bin = p.binary.ok_or("the core package needs the binary")?;
                (
                    debarch,
                    depends(bin)?,
                    "Suggests: folio-fonts-extra, texlive-latex-base, texlive-latex-recommended\n",
                )
            }
            Tier::Extra => ("all", format!("folio (>= {})", p.version), ""),
        };
        let desc = match p.tier {
            Tier::Core => {
                "spec-first LaTeX document compiler\n \
                 folio compiles LaTeX documents to PDF with its own consistent\n \
                 semantics; it is written from scratch in Rust.\n \
                 .\n \
                 This package is self-contained and needs no TeX Live: it ships\n \
                 folio's curated data tree in /usr/share/folio/texmf (Computer\n \
                 Modern, AMS, Latin Modern, the EC metrics with the common cm-super\n \
                 shapes, URW Times/Helvetica/Courier, hyphenation patterns for twelve\n \
                 languages and the standard BibTeX styles).\n \
                 .\n \
                 An installed TeX Live, if any, is used for files the data tree does\n \
                 not have, and its pdflatex is the fallback engine for documents\n \
                 outside folio's language."
            }
            Tier::Extra => {
                "extra fonts for folio\n \
                 The rest of cm-super (all EC shapes and sizes), every Latin Modern\n \
                 encoding and the other PSNFSS families (Palatino, New Century\n \
                 Schoolbook, Bookman, Avant Garde, Zapf Chancery), as a folio data\n \
                 tree in /usr/share/folio/texmf-extra."
            }
        };
        let mut control = String::new();
        let _ = write!(
            control,
            "Package: {}\nVersion: {}\nArchitecture: {arch_field}\n\
             Maintainer: folio developers <folio@users.noreply.github.com>\n\
             Installed-Size: {installed_kib}\nDepends: {deps}\n{extra}\
             Section: tex\nPriority: optional\nHomepage: https://github.com/Flecart/folio\n\
             Description: {desc}\n",
            p.tier.package(),
            p.version
        );
        let debian = root.join("DEBIAN");
        std::fs::create_dir_all(&debian).map_err(|e| e.to_string())?;
        std::fs::write(debian.join("control"), control).map_err(|e| e.to_string())?;
        // md5sums (dpkg --verify, lintian)
        if util::which("md5sum").is_some() {
            let files: Vec<PathBuf> = util::walk(&root, &|_| true)
                .into_iter()
                .filter(|f| !f.starts_with(&debian))
                .collect();
            let mut sums = String::new();
            for chunk in files.chunks(500) {
                let mut c = Command::new("md5sum");
                c.current_dir(&root);
                for f in chunk {
                    c.arg(f.strip_prefix(&root).map_err(|e| e.to_string())?);
                }
                sums.push_str(&util::capture(&mut c).ok_or("md5sum failed")?);
            }
            std::fs::write(debian.join("md5sums"), sums).map_err(|e| e.to_string())?;
        }
        let name = format!(
            "{}_{}_{}.deb",
            p.tier.package(),
            p.version,
            if p.tier == Tier::Core { debarch } else { "all" }
        );
        let out = p.out.join(name);
        let _ = std::fs::remove_file(&out);
        let mut cmd = Command::new("dpkg-deb");
        cmd.env("SOURCE_DATE_EPOCH", p.epoch.to_string())
            .args(["--root-owner-group", "-Zxz", "--build"])
            .arg(&root)
            .arg(&out)
            .stdout(std::process::Stdio::null());
        util::run(&mut cmd)?;
        Ok(out)
    }
}
