//! Assembling the folio data trees from the manifest (ADR-0010): copying the files from
//! the local TeX Live, generating the font map and the PK fonts, and writing the
//! `ls-R` index, the `FOLIO-DATA` marker and the Debian copyright file.

use super::manifest::{Entry, License, Manifest};
use super::select::Tier;
use crate::util::{self, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where each tree's generated `pdftex.map` goes.
pub const MAP_PATH: &str = "fonts/map/pdftex/folio/pdftex.map";

/// The tree path of a generated PK font (kpathsea's `$MAKETEX_MODE` layout).
pub fn pk_path(font: &str, dpi: u32) -> String {
    let family = font.trim_end_matches(|c: char| c.is_ascii_digit());
    format!("fonts/pk/ljfour/public/{family}/{font}.{dpi}pk")
}

/// Build options.
#[derive(Debug)]
pub struct Options {
    /// texmf roots of the local TeX Live, searched in order.
    pub roots: Vec<PathBuf>,
    /// The TeX Live `pdftex.map` the tier maps are cut from.
    pub map: PathBuf,
    /// Accept files whose content differs from the manifest (another TL release).
    pub allow_drift: bool,
    /// `SOURCE_DATE_EPOCH` for METAFONT and the archives.
    pub epoch: u64,
}

/// Finds `rel` under the roots (or Debian's gzipped copy of a documentation file).
pub(crate) fn source(roots: &[PathBuf], rel: &str) -> Option<PathBuf> {
    roots
        .iter()
        .flat_map(|r| [r.join(rel), r.join(format!("{rel}.gz"))])
        .find(|p| p.is_file())
}

/// Copies the manifest's files of `tier` into `tree`; returns the drift messages.
fn copy_files(m: &Manifest, tier: Tier, tree: &Path, o: &Options) -> Result<Vec<String>> {
    let mut drift = Vec::new();
    let mut missing = Vec::new();
    for e in m
        .entries
        .iter()
        .filter(|e| e.tier == tier && e.generated == "-")
    {
        let Some(src) = source(&o.roots, &e.path) else {
            missing.push(e.path.clone());
            continue;
        };
        let (size, hash) = super::manifest::hash_file(&src)?;
        if Some(size) != e.size || Some(&hash) != e.hash.as_ref() {
            drift.push(format!(
                "{}: {} bytes {} (manifest: {} {})",
                e.path,
                size,
                hash,
                e.size.unwrap_or(0),
                e.hash.as_deref().unwrap_or("-")
            ));
        }
        let dst = tree.join(&e.path);
        if let Some(d) = dst.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let bytes = super::manifest::read_source(&src)?;
        std::fs::write(&dst, bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    if !missing.is_empty() {
        return Err(format!(
            "{} manifest file(s) are not in the TeX Live roots {:?}:\n  {}",
            missing.len(),
            o.roots,
            missing.join("\n  ")
        ));
    }
    Ok(drift)
}

/// The quoted-aware tokens of a map line.
fn map_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The files a map line needs: (tfm, [font and encoding files]).
fn map_needs(line: &str) -> Option<(String, Vec<String>)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with(['%', '#', ';', '*']) {
        return None;
    }
    let toks = map_tokens(t);
    let tfm = toks.first()?.clone();
    let files = toks[1..]
        .iter()
        .filter(|x| x.starts_with('<'))
        .map(|x| x.trim_start_matches(['<', '[']).to_string())
        .filter(|x| !x.is_empty())
        .collect();
    Some((tfm, files))
}

/// File names (basenames) of the given tiers, by extension-less TFM name and full name.
fn names(entries: &[Entry], tiers: &[Tier]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut tfm = BTreeSet::new();
    let mut files = BTreeSet::new();
    for e in entries.iter().filter(|e| tiers.contains(&e.tier)) {
        let base = e.path.rsplit('/').next().unwrap_or(&e.path).to_string();
        if let Some(s) = base.strip_suffix(".tfm") {
            tfm.insert(s.to_string());
        }
        files.insert(base);
    }
    (tfm, files)
}

/// Cuts the tier maps from TeX Live's map: a line goes to the first tier whose files
/// (with the lower tiers') provide its TFM, font file and encoding.
pub fn tier_maps(map: &str, entries: &[Entry]) -> BTreeMap<Tier, String> {
    let mut out: BTreeMap<Tier, String> = BTreeMap::new();
    let mut avail = Vec::new();
    let mut taken = BTreeSet::new();
    for t in Tier::ALL {
        avail.push(t);
        let (tfm, files) = names(entries, &avail);
        let s = out.entry(t).or_default();
        let _ = writeln!(
            s,
            "% pdftex.map of the folio data tree ({} tier), cut from TeX Live's pdftex.map by\n\
             % `cargo xtask dist` (ADR-0010): the entries whose fonts are in this tree.",
            t.name()
        );
        for line in map.lines() {
            let Some((name, need)) = map_needs(line) else {
                continue;
            };
            if taken.contains(&name) || !tfm.contains(&name) {
                continue;
            }
            if need.iter().all(|f| files.contains(f)) {
                taken.insert(name);
                s.push_str(line.trim_end());
                s.push('\n');
            }
        }
    }
    out
}

/// METAFONT's `mag` for a PK font at `dpi` (base 600), as TeX Live's on-the-fly
/// generation chooses it: a resolution within 1 dpi of a half magstep
/// (600 x 1.2^(m/2), rounded) is generated at that exact magstep, so the bundled
/// `bbm10.657pk` matches a TeX Live installation's byte for byte; others use `dpi/600`.
fn pk_mag(dpi: u32) -> String {
    for m in 1..=40i32 {
        let real = 600.0 * 1.2f64.powf(f64::from(m) / 2.0);
        if (real.round() - f64::from(dpi)).abs() <= 1.0 {
            return format!("magstep({}.{})", m / 2, (m % 2) * 5);
        }
    }
    format!("{dpi}/600")
}

/// Generates the PK font `font` at `dpi` into `dst` with METAFONT and gftopk.
fn make_pk(font: &str, dpi: u32, dst: &Path, epoch: u64) -> Result<()> {
    let tmp =
        std::env::temp_dir().join(format!("folio-dist-pk-{}-{font}-{dpi}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut mf = Command::new("mf");
    mf.current_dir(&tmp)
        .env("SOURCE_DATE_EPOCH", epoch.to_string())
        .env("FORCE_SOURCE_DATE", "1")
        .arg(format!(
            "\\mode:=ljfour; mag:={}; nonstopmode; input {font}",
            pk_mag(dpi)
        ))
        .stdout(std::process::Stdio::null());
    util::run(&mut mf)?;
    let gf = tmp.join(format!("{font}.{dpi}gf"));
    let pk = tmp.join(format!("{font}.{dpi}pk"));
    util::run(
        Command::new("gftopk")
            .arg(&gf)
            .arg(&pk)
            .stdout(std::process::Stdio::null()),
    )?;
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::copy(&pk, dst).map_err(|e| format!("{}: {e}", pk.display()))?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

/// Writes kpathsea's `ls-R` for `tree`.
pub fn write_ls_r(tree: &Path) -> Result<()> {
    let mut dirs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut stack = vec![(tree.to_path_buf(), String::from("."))];
    while let Some((d, rel)) = stack.pop() {
        let mut names: Vec<String> = std::fs::read_dir(&d)
            .map_err(|e| format!("{}: {e}", d.display()))?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "ls-R")
            .collect();
        names.sort();
        for n in &names {
            let p = d.join(n);
            if p.is_dir() {
                stack.push((p, format!("{rel}/{n}")));
            }
        }
        dirs.insert(rel, names);
    }
    let mut s =
        String::from("% ls-R -- filename database for kpathsea; do not change this line.\n");
    for (rel, names) in &dirs {
        let _ = writeln!(s, "{rel}:");
        for n in names {
            s.push_str(n);
            s.push('\n');
        }
        s.push('\n');
    }
    std::fs::write(tree.join("ls-R"), s).map_err(|e| e.to_string())
}

/// Assembles the tree of `tier` under `tree`; returns the drift messages.
pub fn assemble(
    m: &Manifest,
    tier: Tier,
    tree: &Path,
    version: &str,
    o: &Options,
) -> Result<Vec<String>> {
    let _ = std::fs::remove_dir_all(tree);
    std::fs::create_dir_all(tree).map_err(|e| format!("{}: {e}", tree.display()))?;
    let drift = copy_files(m, tier, tree, o)?;
    if !drift.is_empty() && !o.allow_drift {
        return Err(format!(
            "{} file(s) differ from dist/manifest.tsv (TeX Live {} rev {}); refresh the \
             manifest (`cargo xtask dist manifest`, ADR-0010) or pass --allow-drift:\n  {}",
            drift.len(),
            m.release,
            m.revision,
            drift.join("\n  ")
        ));
    }
    let map = std::fs::read_to_string(&o.map).map_err(|e| format!("{}: {e}", o.map.display()))?;
    let maps = tier_maps(&map, &m.entries);
    let mp = tree.join(MAP_PATH);
    if let Some(d) = mp.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&mp, maps.get(&tier).cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
    for e in m
        .entries
        .iter()
        .filter(|e| e.tier == tier && e.generated.starts_with("mf "))
    {
        let file = e.path.rsplit('/').next().unwrap_or("");
        let (font, dpi) = file
            .strip_suffix("pk")
            .and_then(|s| s.rsplit_once('.'))
            .ok_or_else(|| format!("bad PK path {}", e.path))?;
        let dpi: u32 = dpi.parse().map_err(|_| format!("bad PK path {}", e.path))?;
        make_pk(font, dpi, &tree.join(&e.path), o.epoch)?;
    }
    let files = m.entries.iter().filter(|e| e.tier == tier).count();
    std::fs::write(
        tree.join(folio_marker()),
        format!(
            "folio data tree\nversion: {version}\ntier: {}\ntexlive: {} (tlpdb revision {})\nfiles: {files}\n",
            tier.name(),
            m.release,
            m.revision
        ),
    )
    .map_err(|e| e.to_string())?;
    write_ls_r(tree)?;
    Ok(drift)
}

fn folio_marker() -> &'static str {
    "FOLIO-DATA"
}

/// Total size in bytes of the files under `dir`.
pub fn du(dir: &Path) -> u64 {
    util::walk(dir, &|_| true)
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum()
}

/// The Debian machine-readable copyright file of a package
/// (<https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/>).
/// `prefix` is the install path of the tree (`usr/share/folio/texmf`).
pub fn copyright(
    m: &Manifest,
    tier: Tier,
    prefix: &str,
    lic: &BTreeMap<String, License>,
    texts: &BTreeMap<String, String>,
) -> String {
    let mut s = String::from(
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n\
         Upstream-Name: folio\n\
         Source: https://github.com/Flecart/folio\n",
    );
    let _ = writeln!(
        s,
        "Comment: The data tree {prefix} holds unmodified files of TeX Live {} (tlpdb \
         revision {}), selected by folio's dist/selection.txt (ADR-0010), plus files \
         generated from them (the font map and PK fonts).\n \
         .\n \
         Several of these TeX Live packages are shipped in part. For the packages under \
         the LaTeX Project Public License (LPPL) or the GUST Font License, a partial copy \
         is a Derived Work under LPPL clause 6, whose condition 6d is met by this notice: \
         the complete, unmodified work is available from CTAN (https://ctan.org/pkg/<package>) \
         and in TeX Live {}. No file has been changed.",
        m.release, m.revision, m.release
    );
    if tier == Tier::Core {
        s.push_str(
            "\nFiles: *\n\
             Copyright: 2026 The folio authors\n\
             License: (Expat or Apache-2.0) and GPL-2+\n\
             Comment: folio is MIT OR Apache-2.0; the files that follow GPL sources \
             (pdfTeX's microtype and virtual-font code, web2c's bibtex.ch) are \
             GPL-2.0-or-later, so the folio binary as a whole is under the GPL-2+ \
             (NOTICE.md and docs/adr/0003-license.md in the source).\n",
        );
    }
    // one paragraph per package
    let mut by_pkg: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    for e in m.entries.iter().filter(|e| e.tier == tier) {
        by_pkg.entry(e.package.as_str()).or_default().push(e);
    }
    let tier_paths: BTreeSet<&str> = m
        .entries
        .iter()
        .filter(|e| e.tier == tier)
        .map(|e| e.path.as_str())
        .collect();
    let mut used = BTreeSet::new();
    for (pkg, es) in &by_pkg {
        let l = lic.get(*pkg);
        let mut dirs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for e in es {
            let (d, f) = e.path.rsplit_once('/').unwrap_or(("", &e.path));
            dirs.entry(d).or_default().push(f);
        }
        let mut pats = Vec::new();
        for (d, fs) in &dirs {
            let all_here = tier_paths
                .iter()
                .filter(|p| p.rsplit_once('/').map(|x| x.0) == Some(*d))
                .count();
            if all_here == fs.len() {
                pats.push(format!("{prefix}/{d}/*"));
            } else {
                for f in fs {
                    pats.push(format!("{prefix}/{d}/{f}"));
                }
            }
        }
        let license = l.map_or("UNKNOWN", |l| l.id.as_str());
        for x in license.split(" and ") {
            used.insert(x.to_string());
        }
        let _ = writeln!(
            s,
            "\nFiles: {}\nCopyright: {}\nLicense: {license}",
            pats.join("\n "),
            l.map_or("unknown", |l| l.copyright.as_str())
        );
        let gen: Vec<&str> = es
            .iter()
            .filter(|e| e.generated != "-")
            .map(|e| e.generated.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut comment = if pkg.starts_with("00texlive") {
            format!("TeX Live infrastructure (`{pkg}`).")
        } else {
            format!("TeX Live package `{pkg}` (https://ctan.org/pkg/{pkg}).")
        };
        if let Some(l) = l.filter(|l| !l.note.is_empty()) {
            let _ = write!(comment, " {}", l.note);
        }
        if !gen.is_empty() {
            let _ = write!(comment, " Generated: {}.", gen.join("; "));
        }
        let _ = writeln!(s, "Comment: {comment}");
    }
    for id in &used {
        let text = texts.get(id).map_or_else(
            || format!(" See /usr/share/common-licenses/{}.", common_license(id)),
            |t| {
                t.lines()
                    .map(|l| {
                        if l.trim().is_empty() {
                            " .".to_string()
                        } else {
                            format!(" {l}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            },
        );
        let _ = writeln!(s, "\nLicense: {id}\n{text}");
    }
    if tier == Tier::Core && !used.contains("GPL-2+") {
        let _ = writeln!(
            s,
            "\nLicense: GPL-2+\n See /usr/share/common-licenses/GPL-2."
        );
    }
    if tier == Tier::Core {
        s.push_str(&folio_licenses());
    }
    s
}

/// The `License:` paragraphs of folio's own licences in the core package's copyright
/// file: the MIT licence (Debian's `Expat`) from `LICENSE-MIT` without its title and
/// copyright line, and Apache-2.0 by reference to Debian's common licences.
fn folio_licenses() -> String {
    let mit = include_str!("../../../LICENSE-MIT");
    let body = mit.find("Permission").map_or(mit, |i| &mit[i..]);
    let mut s = String::from("\nLicense: Expat");
    for l in body.trim_end().lines() {
        if l.trim().is_empty() {
            s.push_str("\n .");
        } else {
            let _ = write!(s, "\n {l}");
        }
    }
    s.push_str("\n\nLicense: Apache-2.0\n See /usr/share/common-licenses/Apache-2.0.\n");
    s
}

fn common_license(id: &str) -> &'static str {
    match id {
        "LGPL-2.1+" => "LGPL-2.1",
        _ => "GPL-2",
    }
}

/// The licence texts in `dist/licenses/<id>.txt`.
pub fn license_texts(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in util::walk(dir, &|p| p.extension().is_some_and(|e| e == "txt")) {
        if let (Some(stem), Ok(t)) = (p.file_stem(), std::fs::read_to_string(&p)) {
            out.insert(stem.to_string_lossy().into_owned(), t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pk_mag_snaps_to_half_magsteps_like_tex_live() {
        assert_eq!(pk_mag(657), "magstep(0.5)"); // 11pt documents
        assert_eq!(pk_mag(720), "magstep(1.0)");
        assert_eq!(pk_mag(864), "magstep(2.0)");
        assert_eq!(pk_mag(600), "600/600");
        assert_eq!(pk_mag(650), "650/600");
    }

    fn entry(tier: Tier, path: &str) -> Entry {
        Entry {
            tier,
            path: path.into(),
            size: Some(1),
            hash: None,
            package: "p".into(),
            license: "GPL-2+".into(),
            catalogue: "-".into(),
            generated: "-".into(),
        }
    }

    #[test]
    fn folio_licence_paragraphs_are_debian_continuation_lines() {
        let s = folio_licenses();
        assert!(s.starts_with("\nLicense: Expat\n Permission is hereby granted"));
        assert!(s.contains("\n .\n THE SOFTWARE IS PROVIDED"));
        assert!(s.contains("License: Apache-2.0\n See /usr/share/common-licenses/Apache-2.0."));
        assert!(s
            .lines()
            .skip(1)
            .all(|l| l.is_empty() || l.starts_with(' ') || l.starts_with("License:")));
    }

    #[test]
    fn map_lines_go_to_the_tier_that_has_their_files() {
        let es = vec![
            entry(Tier::Core, "fonts/tfm/a/cmr10.tfm"),
            entry(Tier::Core, "fonts/type1/a/cmr10.pfb"),
            entry(Tier::Core, "fonts/tfm/a/ecxc1000.tfm"),
            entry(Tier::Extra, "fonts/type1/a/sfxc1000.pfb"),
            entry(Tier::Core, "fonts/enc/a/cm-super-t1.enc"),
        ];
        let map = "cmr10 CMR10 <cmr10.pfb\n\
                   ecxc1000 SFXC1000 \" T1Encoding ReEncodeFont \" <[cm-super-t1.enc <sfxc1000.pfb\n\
                   zzz ZZZ <zzz.pfb\n";
        let m = tier_maps(map, &es);
        assert!(m[&Tier::Core].contains("cmr10 CMR10"));
        assert!(!m[&Tier::Core].contains("ecxc1000"));
        assert!(m[&Tier::Extra].contains("ecxc1000"));
        assert!(!m[&Tier::Extra].contains("cmr10 CMR10"));
        assert!(!m[&Tier::Extra].contains("zzz"));
    }

    #[test]
    fn pk_paths() {
        assert_eq!(
            pk_path("bbm10", 600),
            "fonts/pk/ljfour/public/bbm/bbm10.600pk"
        );
    }
}
