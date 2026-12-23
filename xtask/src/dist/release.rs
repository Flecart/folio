//! `cargo xtask dist release`: the reproducible release build (RELEASING.md).
//!
//! 1. The **complete corresponding source** `folio-<v>-source.tar.zst`: the git tree of
//!    the release commit (`git archive`), every Rust dependency (`cargo vendor`), and a
//!    `.cargo/config.toml` that builds it offline. The TeX data files are not in it; see
//!    `TEXLIVE-DATA.txt` (written by [`data_note`]) and RELEASING.md for why.
//! 2. The binary, built **from that tarball** in a `rust:1.86-bookworm` podman container
//!    with `--network=none` (glibc 2.36, so it runs on Debian 12+ and Ubuntu 22.04+).
//!    The build doubles as the proof that the source tarball builds offline.
//! 3. The data trees and the packages (`.deb` and `.tar.zst` of both tiers), with
//!    `SOURCE_DATE_EPOCH` = the commit time, sorted archive entries and fixed mtimes.
//!
//! Everything lands in `target/release-artifacts/<debian-version>/`, the directory that
//! `folio-apt/publish.sh` takes.

use super::version::Version;
use super::{formats, mib, package, Opts, PackageSpec};
use crate::dist::select::Tier;
use crate::util::{self, Result};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_IMAGE: &str = "docker.io/library/rust:1.86-bookworm";
/// The toolchain inside the image. Naming it overrides `rust-toolchain.toml`, whose
/// `components = [rustfmt, clippy]` would make rustup try the network.
const TOOLCHAIN: &str = "1.86.0-x86_64-unknown-linux-gnu";
/// The oldest glibc the packages promise (Ubuntu 22.04: 2.35; Debian 12: 2.36).
const MAX_GLIBC: [u32; 2] = [2, 35];

fn git(args: &[&str]) -> Result<String> {
    let mut c = Command::new("git");
    c.current_dir(util::root()).args(args);
    util::capture(&mut c)
        .map(|s| s.trim().to_string())
        .ok_or_else(|| format!("`{}` failed", util::display(&c)))
}

fn io<T>(r: std::io::Result<T>, what: &Path) -> Result<T> {
    r.map_err(|e| format!("{}: {e}", what.display()))
}

fn fresh_dir(d: &Path) -> Result<()> {
    if d.exists() {
        io(std::fs::remove_dir_all(d), d)?;
    }
    io(std::fs::create_dir_all(d), d)
}

/// The git tree to release: `HEAD`'s, or with `dirty` the working tree's (tracked and
/// untracked, not ignored), written through a temporary index so the real one is
/// untouched.
fn source_tree(dirty: bool, work: &Path) -> Result<String> {
    if !dirty {
        return git(&["rev-parse", "HEAD^{tree}"]);
    }
    let index = work.join("git-index");
    let _ = std::fs::remove_file(&index);
    for args in [&["read-tree", "HEAD"][..], &["add", "-A", "--", "."][..]] {
        util::run(
            Command::new("git")
                .current_dir(util::root())
                .env("GIT_INDEX_FILE", &index)
                .args(args),
        )?;
    }
    let mut c = Command::new("git");
    c.current_dir(util::root())
        .env("GIT_INDEX_FILE", &index)
        .arg("write-tree");
    util::capture(&mut c)
        .map(|s| s.trim().to_string())
        .ok_or_else(|| "`git write-tree` failed".to_string())
}

/// `.cargo/config.toml` of the source tarball: the repository's, made offline, plus the
/// `cargo vendor` source replacement and the commit for `folio --version`.
fn offline_config(original: &str, vendor_snippet: &str, commit: &str) -> String {
    let mut s = String::new();
    let mut net = false;
    for line in original.lines() {
        s.push_str(line);
        s.push('\n');
        if line.trim() == "[net]" {
            net = true;
            s.push_str("offline = true\n");
        }
    }
    s.push_str("\n# ---- added by `cargo xtask dist release`: build offline from vendor/ ----\n");
    if !net {
        s.push_str("[net]\noffline = true\n\n");
    }
    s.push_str(vendor_snippet.trim());
    let _ = write!(s, "\n\n[env]\nFOLIO_GIT_COMMIT = \"{commit}\"\n");
    s
}

/// The note on the TeX data files in the source tarball.
fn data_note(m: &super::manifest::Manifest, v: &str) -> String {
    format!(
        "folio {v}: the TeX data files\n\
         ================================\n\n\
         The packages folio_{v}_amd64.deb and folio-fonts-extra_{v}_all.deb (and the\n\
         matching .tar.zst) contain data trees (/usr/share/folio/texmf, texmf-extra) of\n\
         UNMODIFIED files of TeX Live {rel} (tlpdb revision {rev}), plus files generated\n\
         from them by this source (`cargo xtask dist`): the cut pdftex.map, ls-R,\n\
         FOLIO-DATA and the bbm PK fonts (METAFONT + gftopk at SOURCE_DATE_EPOCH).\n\n\
         They are not part of this tarball:\n\
         - They are separate works (fonts, metrics, patterns, BibTeX styles) aggregated\n\
         \x20 with folio, not part of the folio program.\n\
         - Each file is shipped verbatim, in the form its authors distribute it, so the\n\
         \x20 packages themselves carry it in its preferred form for modification. They are\n\
         \x20 published from the same place as this tarball (the GitHub release and the APT\n\
         \x20 pool), which is equivalent access to the source for the GPL-licensed ones\n\
         \x20 (cm-super, URW fonts; GPL-2 section 3).\n\
         - The LPPL/GFL works shipped in part are unmodified; the copyright file of each\n\
         \x20 package says where the complete work is (LPPL clause 6d).\n\n\
         Which files: dist/manifest.tsv (tier, TeX-Live-relative path, size, FNV-64 hash,\n\
         TeX Live package, licence), selected by dist/selection.txt; licences in\n\
         dist/licenses.tsv and dist/licenses/.\n\n\
         To obtain and rebuild them:\n\
         1. Install TeX Live {rel} (historic archive:\n\
         \x20  https://ftp.math.utah.edu/pub/tex/historic/systems/texlive/{rel}/), or\n\
         \x20  Debian 12 / Ubuntu 24.04's texlive packages (Debian's split trees are\n\
         \x20  searched too; gzipped documentation is decompressed).\n\
         2. cargo xtask dist --texmf-root <TL>/texmf-dist\n\
         \x20  It fails if any file's size or hash differs from the manifest.\n\
         The packages' /usr/share/doc/<package>/copyright lists every file's licence.\n",
        rel = m.release,
        rev = m.revision,
    )
}

/// The non-workspace crates linked into `folio` (`cargo tree`, offline against the
/// vendored source) and a copyright paragraph with their licence notices.
fn third_party(src: &Path, v: &str) -> Result<String> {
    let mut c = util::cargo();
    c.current_dir(src).env("RUSTUP_TOOLCHAIN", "1.86.0").args([
        "tree",
        "--offline",
        "--locked",
        "-p",
        "folio-cli",
        "-e",
        "normal",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--prefix",
        "none",
        "--no-dedupe",
        "--format",
        "{p}\t{l}",
    ]);
    let out = util::capture(&mut c).ok_or("`cargo tree` failed on the vendored source")?;
    let mut crates = BTreeMap::new();
    for line in out.lines() {
        let (p, l) = line.split_once('\t').unwrap_or((line, ""));
        let mut it = p.split_whitespace();
        let (Some(name), Some(ver)) = (it.next(), it.next()) else {
            continue;
        };
        let ver = ver.trim_start_matches('v');
        let dir = src.join("vendor").join(format!("{name}-{ver}"));
        if dir.is_dir() {
            crates.insert(format!("{name}-{ver}"), (l.to_string(), dir));
        }
    }
    // licence texts, deduplicated (most Apache-2.0 copies are identical)
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut list = String::new();
    for (id, (lic, dir)) in &crates {
        let _ = writeln!(list, " {id}: {}", if lic.is_empty() { "?" } else { lic });
        let mut files: Vec<PathBuf> = io(std::fs::read_dir(dir), dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name().is_some_and(|n| {
                        let n = n.to_string_lossy().to_ascii_uppercase();
                        n.starts_with("LICENSE")
                            || n.starts_with("LICENCE")
                            || n.starts_with("COPYING")
                            || n.starts_with("UNLICENSE")
                            || n.starts_with("NOTICE")
                    })
            })
            .collect();
        files.sort();
        for f in files {
            if let Ok(t) = std::fs::read_to_string(&f) {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned());
                texts
                    .entry(t)
                    .or_default()
                    .push(format!("{id}/{}", name.unwrap_or_default()));
            }
        }
    }
    let mut s = format!(
        "\nFiles: usr/bin/folio\n\
         Copyright: 2026 The folio authors, and the authors of the Rust crates below\n\
         License: (Expat or Apache-2.0) and GPL-2+\n\
         Comment: folio is MIT OR Apache-2.0 except for its GPL-derived files (NOTICE.md), \
         so the binary as a whole is under the GPL-2+. It statically links the following {} Rust crates. Their \
         complete source is in folio-{v}-source.tar.zst (vendor/); their licence notices \
         follow.\n .\n{list}",
        crates.len()
    );
    for (text, who) in &texts {
        let _ = writeln!(s, " .\n ---- {} ----", who.join(", "));
        for l in text.lines() {
            if l.trim().is_empty() {
                s.push_str(" .\n");
            } else {
                let _ = writeln!(s, " {}", l.trim_end());
            }
        }
    }
    Ok(s)
}

fn sha256(p: &Path) -> Result<String> {
    util::capture(Command::new("sha256sum").arg(p))
        .and_then(|s| s.split_whitespace().next().map(str::to_string))
        .ok_or_else(|| format!("sha256sum {} failed", p.display()))
}

/// `tar` of `dir` (relative to `base`) with sorted entries, root ownership, normalised
/// modes and `mtime`, compressed with zstd.
fn reproducible_tar(base: &Path, dir: &str, out: &Path, epoch: u64) -> Result<()> {
    let _ = std::fs::remove_file(out);
    util::run(
        Command::new("tar")
            .current_dir(base)
            .args([
                "--format=gnu",
                "--sort=name",
                "--owner=0",
                "--group=0",
                "--numeric-owner",
                "--mode=u=rwX,go=rX",
            ])
            .arg(format!("--mtime=@{epoch}"))
            .arg("--use-compress-program=zstd -19 -T0 -q")
            .arg("-cf")
            .arg(out)
            .arg(dir),
    )
}

pub fn release(o: &Opts) -> Result<()> {
    for t in [
        "git",
        "podman",
        "tar",
        "zstd",
        "dpkg-deb",
        "objdump",
        "sha256sum",
    ] {
        if util::which(t).is_none() {
            return Err(format!("`{t}` is needed for `dist release`"));
        }
    }
    let dirty = util::tree_dirty();
    if dirty && !o.allow_dirty {
        return Err(
            "the working tree has uncommitted changes; commit them, or pass \
             --allow-dirty for a test build (versioned +dirty, never to be published)"
                .into(),
        );
    }
    let mut v = Version::parse(env!("CARGO_PKG_VERSION"))?;
    if dirty {
        v.build = Some("dirty".into());
    }
    let (debv, tag) = (v.debian(), v.tag());
    let head = git(&["rev-parse", "HEAD"])?;
    let short = git(&["rev-parse", "--short=12", "HEAD"])?;
    let commit = if dirty {
        format!("{short}-dirty")
    } else {
        short
    };
    if !dirty {
        match git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{tag}^{{commit}}"),
        ]) {
            Ok(t) if t != head => {
                return Err(format!(
                    "tag {tag} is {t}, not HEAD ({head}); check out the tag to rebuild it"
                ))
            }
            Ok(_) => {}
            Err(_) => eprintln!(
                "warning: no tag {tag} yet; create it on this commit before publishing \
                 (`git tag -s {tag}`)"
            ),
        }
    }
    let epoch: u64 = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(e) => e.parse().map_err(|_| "bad SOURCE_DATE_EPOCH")?,
        Err(_) => git(&["log", "-1", "--format=%ct", "HEAD"])?
            .parse()
            .map_err(|_| "bad commit time")?,
    };
    let root = util::root();
    let art = root.join("target/release-artifacts").join(&debv);
    let work = root.join("target/release-work").join(&debv);
    fresh_dir(&art)?;
    fresh_dir(&work)?;
    let src_name = format!("folio-{debv}");
    println!(
        "folio {} (Debian {debv}, tag {tag}) at {commit}, SOURCE_DATE_EPOCH={epoch}",
        v.semver()
    );

    // ---- 1. complete corresponding source --------------------------------------------
    println!("[1/4] source: git archive + cargo vendor");
    let tree = source_tree(dirty, &work)?;
    let gtar = work.join("git.tar");
    util::run(
        Command::new("git")
            .current_dir(&root)
            .args(["archive", "--format=tar"])
            .arg(format!("--prefix={src_name}/"))
            .arg("-o")
            .arg(&gtar)
            .arg(&tree),
    )?;
    let sbase = work.join("src");
    fresh_dir(&sbase)?;
    util::run(
        Command::new("tar")
            .current_dir(&sbase)
            .arg("-xf")
            .arg(&gtar),
    )?;
    let src = sbase.join(&src_name);
    for need in [
        "COPYING",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "NOTICE.md",
        "Cargo.lock",
        "dist/manifest.tsv",
        "dist/selection.txt",
        "dist/licenses.tsv",
        "dist/licenses",
    ] {
        if !src.join(need).exists() {
            return Err(format!(
                "the release tree has no `{need}` (is it committed? the source tarball needs it)"
            ));
        }
    }
    // registry dependencies are vendored from crates.io; offline from the cache if that
    // fails
    let vendor = |offline: bool| {
        let mut c = util::cargo();
        c.current_dir(&src).env("RUSTUP_TOOLCHAIN", "1.86.0").args([
            "vendor",
            "--locked",
            "--versioned-dirs",
        ]);
        if offline {
            c.arg("--offline");
        }
        c.arg("vendor").stderr(Stdio::inherit());
        eprintln!("$ {}", util::display(&c));
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let snippet = vendor(false)
        .or_else(|| {
            eprintln!("warning: `cargo vendor` failed online; retrying from the local cache");
            vendor(true)
        })
        .ok_or("`cargo vendor` failed")?;
    let cfg = src.join(".cargo/config.toml");
    let original = std::fs::read_to_string(&cfg).unwrap_or_default();
    io(std::fs::create_dir_all(src.join(".cargo")), &src)?;
    io(
        std::fs::write(&cfg, offline_config(&original, &snippet, &commit)),
        &cfg,
    )?;
    let m = super::manifest::read(&super::read(&src.join("dist/manifest.tsv"))?)?;
    let note = src.join("TEXLIVE-DATA.txt");
    io(std::fs::write(&note, data_note(&m, &debv)), &note)?;
    let src_tar = art.join(format!("folio-{debv}-source.tar.zst"));
    reproducible_tar(&sbase, &src_name, &src_tar, epoch)?;
    let extra_copyright = third_party(&src, &debv)?;

    // ---- 2. the binary, from the tarball, offline, in bookworm ------------------------
    let image = o.image.clone().unwrap_or_else(|| DEFAULT_IMAGE.into());
    println!("[2/4] binary: build the source tarball in {image}, --network=none");
    if util::capture(Command::new("podman").args(["image", "exists", &image])).is_none() {
        util::run(Command::new("podman").args(["pull", "-q", &image]))?;
    }
    let digest = util::capture(Command::new("podman").args([
        "image",
        "inspect",
        "--format",
        "{{.Digest}}",
        &image,
    ]))
    .map(|s| s.trim().to_string())
    .unwrap_or_default();
    let bbase = work.join("build");
    fresh_dir(&bbase)?;
    util::run(
        Command::new("tar")
            .current_dir(&bbase)
            .arg("--zstd")
            .arg("-xf")
            .arg(&src_tar),
    )?;
    let target = work.join("target");
    io(std::fs::create_dir_all(&target), &target)?;
    let script = "set -eu; cargo build --release --locked --offline -p folio-cli; \
                  strip -o /target/folio /target/release/folio; \
                  rustc --version > /target/rustc-version";
    let mut podman = Command::new("podman");
    podman.args(["run", "--rm", "--network=none"]);
    // keep: parallelism and the memory cap change no output byte (codegen units are fixed
    // by the profile); a machine with little RAM sets them to keep the build from OOM
    if let Ok(jobs) = std::env::var("CARGO_BUILD_JOBS") {
        podman.args(["-e", &format!("CARGO_BUILD_JOBS={jobs}")]);
    }
    if let Ok(mem) = std::env::var("FOLIO_RELEASE_MEMORY") {
        podman.arg(format!("--memory={mem}"));
    }
    util::run(
        podman
            .arg("-v")
            .arg(format!("{}:/src:ro", bbase.join(&src_name).display()))
            .arg("-v")
            .arg(format!("{}:/target", target.display()))
            .args(["-w", "/src"])
            .args(["-e", &format!("RUSTUP_TOOLCHAIN={TOOLCHAIN}")])
            .args(["-e", "CARGO_TARGET_DIR=/target"])
            .args(["-e", &format!("SOURCE_DATE_EPOCH={epoch}")])
            .args([
                "-e",
                &format!(
                    "RUSTFLAGS=--remap-path-prefix=/src=/usr/src/folio-{} \
                     --remap-path-prefix=/usr/local/cargo=/cargo",
                    v.semver()
                ),
            ])
            .arg(&image)
            .args(["sh", "-c", script]),
    )?;
    let bin = target.join("folio");
    let glibc = formats::glibc_of(&bin)?;
    if glibc.as_slice() > MAX_GLIBC.as_slice() {
        return Err(format!(
            "the binary needs GLIBC_{glibc:?}, newer than {MAX_GLIBC:?} (Ubuntu 22.04)"
        ));
    }
    let rustc = std::fs::read_to_string(target.join("rustc-version")).unwrap_or_default();

    // ---- 3. data trees and packages ---------------------------------------------------
    println!("[3/4] packages");
    let spec = PackageSpec {
        tiers: Tier::ALL.to_vec(),
        formats: None,
        version: debv.clone(),
        pep440: v.pep440(),
        epoch,
        out: art.clone(),
        work: work.join("pkg"),
        extra_copyright,
    };
    let built = package(o, &bin, &spec)?;
    let (machine, _) = formats::arch();
    let pep = v.pep440();
    let expected = [
        format!("folio_{debv}_amd64.deb"),
        format!("folio-fonts-extra_{debv}_all.deb"),
        format!("folio-{debv}-{machine}-linux.tar.zst"),
        format!("folio-fonts-extra-{debv}.tar.zst"),
        format!("folio-{debv}-source.tar.zst"),
        format!(
            "folio_tex-{pep}-py3-none-manylinux_2_{}_{machine}.whl",
            glibc.get(1).copied().unwrap_or(0)
        ),
        format!("folio_tex_fonts_extra-{pep}-py3-none-any.whl"),
    ];
    for e in &expected {
        if !art.join(e).is_file() {
            return Err(format!(
                "expected artifact {e} was not built (got {built:?})"
            ));
        }
    }

    // ---- 4. build record --------------------------------------------------------------
    println!("[4/4] summary");
    let mut info = format!(
        "folio {} (Debian {debv}, tag {tag})\ncommit: {head}{}\nsource tree: {tree}\n\
         SOURCE_DATE_EPOCH: {epoch} ({})\nimage: {image}@{digest}\n{}\n\
         glibc: >= {}\n\nsha256:\n",
        v.semver(),
        if dirty { " + uncommitted changes" } else { "" },
        util::iso8601(epoch),
        rustc.trim(),
        glibc
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".")
    );
    println!();
    for e in &expected {
        let p = art.join(e);
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let h = sha256(&p)?;
        let _ = writeln!(info, "{h}  {e}");
        println!("  {e:<48} {:>10}", mib(size));
    }
    io(
        std::fs::write(art.join(format!("folio-{debv}.buildinfo")), &info),
        &art,
    )?;
    println!("\nartifacts: {}", art.display());
    if dirty {
        println!(
            "\nThis is a +dirty test build of uncommitted changes: do NOT publish it \
             (publish.sh refuses +dirty versions)."
        );
    } else {
        println!(
            "\nTo publish (GitHub release {tag} + APT suite `{}`):\n  ~/folio-apt/publish.sh '{debv}' '{}'",
            v.channel().suite(),
            art.display()
        );
    }
    println!(
        "dry run:\n  DRY_RUN=1 ~/folio-apt/publish.sh '{debv}' '{}'",
        art.display()
    );
    if !dirty {
        println!(
            "PyPI (RELEASING.md \"PyPI\"; TestPyPI first):\n  twine upload --repository testpypi {0}/*.whl\n  twine upload {0}/*.whl",
            art.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::offline_config;

    #[test]
    fn offline_config_merges_net_and_adds_vendor() {
        let orig = "[alias]\nxtask = \"run\"\n\n[net]\ngit-fetch-with-cli = true\n";
        let snip = "[source.crates-io]\nreplace-with = \"vendored-sources\"\n\n\
                    [source.vendored-sources]\ndirectory = \"vendor\"\n";
        let c = offline_config(orig, snip, "abc");
        assert_eq!(c.matches("[net]").count(), 1);
        assert!(c.contains("[net]\noffline = true\ngit-fetch-with-cli = true"));
        assert!(c.contains("directory = \"vendor\""));
        assert!(c.ends_with("[env]\nFOLIO_GIT_COMMIT = \"abc\"\n"));
        let c = offline_config("", snip, "abc");
        assert!(c.contains("[net]\noffline = true"));
    }
}
