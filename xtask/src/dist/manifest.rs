//! `dist/manifest.tsv`: every file of the folio data tree with its tier, size, hash,
//! TeX Live package and licence (ADR-0010), generated from `dist/selection.txt` and the
//! TeX Live package database (`texlive.tlpdb`).

use super::select::{self, Tier};
use crate::util::{Fnv, Result};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One manifest entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub tier: Tier,
    /// Path in the data tree (= texmf-dist-relative path in TeX Live).
    pub path: String,
    /// Size in bytes (`None` for generated files).
    pub size: Option<u64>,
    /// FNV-1a of the content (drift detection, not security).
    pub hash: Option<String>,
    /// TeX Live package (`name` in the tlpdb); generated files name their origin.
    pub package: String,
    /// Debian licence short name (from `dist/licenses.tsv`).
    pub license: String,
    /// The tlpdb `catalogue-license` of the package (`-` if none).
    pub catalogue: String,
    /// How a generated file is made (`-` for copied files).
    pub generated: String,
}

/// A row of `dist/licenses.tsv`.
#[derive(Debug, Clone)]
pub struct License {
    /// The Debian licence short name (`GPL-2+`, `LPPL-1.3c+`, ...).
    pub id: String,
    pub copyright: String,
    pub note: String,
}

/// Licences a bundled file may have (redistributable, and allowed to be aggregated with
/// folio in one package). Anything else fails `dist manifest`.
pub const ALLOWED: &[&str] = &[
    "GPL-2+",
    "LGPL-2.1+",
    "LPPL-1.3c+",
    "OFL-1.1",
    "GFL-1.0",
    "Knuth",
    "Expat",
    "BSD-3-clause",
    "EC-fonts",
    "bbm",
    "public-domain",
];

/// Parses `dist/licenses.tsv`: package -> licence.
pub fn read_licenses(text: &str) -> Result<BTreeMap<String, License>> {
    let mut out = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 3 {
            return Err(format!(
                "licenses.tsv:{}: expected package, licence, copyright",
                n + 1
            ));
        }
        for l in f[1].split(" and ") {
            if !ALLOWED.contains(&l) {
                return Err(format!(
                    "licenses.tsv:{}: licence `{l}` of `{}` is not on the allow-list",
                    n + 1,
                    f[0]
                ));
            }
        }
        out.insert(
            f[0].to_string(),
            License {
                id: f[1].to_string(),
                copyright: f[2].to_string(),
                note: f.get(3).copied().unwrap_or("").to_string(),
            },
        );
    }
    Ok(out)
}

/// What the tlpdb says about the files.
#[derive(Debug, Default)]
pub struct Tlpdb {
    /// texmf-dist-relative path -> package.
    pub files: BTreeMap<String, String>,
    /// package -> catalogue licence.
    pub catalogue: BTreeMap<String, String>,
    /// `release/NNNN` and `revision/NNNN` of `00texlive.config`.
    pub release: String,
    pub revision: String,
}

/// Parses a `texlive.tlpdb`.
pub fn read_tlpdb(text: &str) -> Tlpdb {
    let mut db = Tlpdb::default();
    let mut cur = String::new();
    let mut in_files = false;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("name ") {
            cur = n.to_string();
            in_files = false;
            continue;
        }
        if let Some(f) = line.strip_prefix(' ') {
            if in_files {
                let f = f.split_whitespace().next().unwrap_or("");
                let f = f.strip_prefix("RELOC/").unwrap_or(f);
                let f = f.strip_prefix("texmf-dist/").unwrap_or(f);
                db.files.insert(f.to_string(), cur.clone());
            }
            continue;
        }
        in_files = line.starts_with("runfiles")
            || line.starts_with("docfiles")
            || line.starts_with("srcfiles");
        if let Some(l) = line.strip_prefix("catalogue-license ") {
            db.catalogue.insert(cur.clone(), l.to_string());
        }
        if cur == "00texlive.config" {
            if let Some(r) = line.strip_prefix("depend release/") {
                db.release = r.to_string();
            }
            if let Some(r) = line.strip_prefix("depend revision/") {
                db.revision = r.to_string();
            }
        }
    }
    db
}

/// The content of a TeX Live file on this machine (Debian's gzipped documentation is
/// decompressed, so the tree holds TeX Live's file).
pub fn read_source(p: &Path) -> Result<Vec<u8>> {
    if p.extension().is_some_and(|e| e == "gz") && p.to_string_lossy().contains("/doc/") {
        let out = std::process::Command::new("gzip")
            .arg("-dc")
            .arg(p)
            .output()
            .map_err(|e| format!("gzip -dc {}: {e}", p.display()))?;
        if !out.status.success() {
            return Err(format!("gzip -dc {} failed", p.display()));
        }
        return Ok(out.stdout);
    }
    std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
}

pub fn hash_file(p: &Path) -> Result<(u64, String)> {
    let b = read_source(p)?;
    let mut h = Fnv::default();
    h.update(&b);
    Ok((b.len() as u64, h.hex()))
}

/// The generated files of the tree (map, PK fonts).
pub fn generated_entries(rules: &[select::Rule]) -> Vec<Entry> {
    let mut out = Vec::new();
    for t in Tier::ALL {
        out.push(Entry {
            tier: t,
            path: super::build::MAP_PATH.to_string(),
            size: None,
            hash: None,
            package: "00texlive.image".to_string(),
            license: String::new(),
            catalogue: "-".to_string(),
            generated: "pdftex.map of TeX Live, restricted to the tier's fonts".to_string(),
        });
    }
    for (tier, font, dpi) in select::pk_fonts(rules) {
        out.push(Entry {
            tier,
            path: super::build::pk_path(&font, dpi),
            size: None,
            hash: None,
            package: "bbm".to_string(),
            license: String::new(),
            catalogue: "-".to_string(),
            generated: format!("mf mode=ljfour mag={dpi}/600 {font}; gftopk"),
        });
    }
    out
}

/// Builds the manifest from the selection, the local TeX Live (`roots`) and the tlpdb.
pub fn build(
    rules: &[select::Rule],
    roots: &[PathBuf],
    db: &Tlpdb,
    lic: &BTreeMap<String, License>,
) -> Result<Vec<Entry>> {
    let sel = select::select(rules, roots);
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for (rel, s) in &sel {
        let (size, hash) = hash_file(&s.source)?;
        let Some(pkg) = db.files.get(rel) else {
            problems.push(format!("{rel}: not in the tlpdb (not a TeX Live file?)"));
            continue;
        };
        let Some(l) = lic.get(pkg) else {
            problems.push(format!(
                "{rel}: package `{pkg}` has no row in dist/licenses.tsv"
            ));
            continue;
        };
        out.push(Entry {
            tier: s.tier,
            path: rel.clone(),
            size: Some(size),
            hash: Some(hash),
            package: pkg.clone(),
            license: l.id.clone(),
            catalogue: db.catalogue.get(pkg).cloned().unwrap_or_else(|| "-".into()),
            generated: "-".to_string(),
        });
    }
    for mut g in generated_entries(rules) {
        let Some(l) = lic.get(&g.package) else {
            problems.push(format!(
                "{}: `{}` has no row in dist/licenses.tsv",
                g.path, g.package
            ));
            continue;
        };
        g.license.clone_from(&l.id);
        g.catalogue = db
            .catalogue
            .get(&g.package)
            .cloned()
            .unwrap_or_else(|| "-".into());
        out.push(g);
    }
    if !problems.is_empty() {
        return Err(format!("manifest problems:\n  {}", problems.join("\n  ")));
    }
    out.sort_by(|a, b| (a.tier, &a.path).cmp(&(b.tier, &b.path)));
    Ok(out)
}

pub fn write(entries: &[Entry], db: &Tlpdb) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "# folio data tree manifest (ADR-0010), generated by `cargo xtask dist manifest`; do not edit.\n\
         # source: TeX Live {} (tlpdb revision {})\n\
         # tier\tpath\tsize\tfnv64\tpackage\tlicence\tcatalogue-licence\tgenerated",
        db.release, db.revision
    );
    for e in entries {
        let _ = writeln!(
            s,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            e.tier.name(),
            e.path,
            e.size.map_or_else(|| "-".to_string(), |x| x.to_string()),
            e.hash.as_deref().unwrap_or("-"),
            e.package,
            e.license,
            e.catalogue,
            e.generated
        );
    }
    s
}

/// The manifest and its source release.
#[derive(Debug)]
pub struct Manifest {
    pub entries: Vec<Entry>,
    pub release: String,
    pub revision: String,
}

pub fn read(text: &str) -> Result<Manifest> {
    let mut m = Manifest {
        entries: Vec::new(),
        release: String::new(),
        revision: String::new(),
    };
    for (n, line) in text.lines().enumerate() {
        if let Some(src) = line.strip_prefix("# source: TeX Live ") {
            let mut it = src.split_whitespace();
            m.release = it.next().unwrap_or("").to_string();
            m.revision = it.nth(2).unwrap_or("").trim_end_matches(')').to_string();
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 8 {
            return Err(format!("manifest.tsv:{}: expected 8 fields", n + 1));
        }
        let opt = |s: &str| (s != "-").then(|| s.to_string());
        m.entries.push(Entry {
            tier: Tier::parse(f[0]).ok_or_else(|| format!("manifest.tsv:{}: bad tier", n + 1))?,
            path: f[1].to_string(),
            size: opt(f[2]).and_then(|s| s.parse().ok()),
            hash: opt(f[3]),
            package: f[4].to_string(),
            license: f[5].to_string(),
            catalogue: f[6].to_string(),
            generated: f[7].to_string(),
        });
    }
    Ok(m)
}

/// Per-tier totals: (files, bytes of copied files).
pub fn totals(entries: &[Entry]) -> BTreeMap<Tier, (usize, u64)> {
    let mut t: BTreeMap<Tier, (usize, u64)> = BTreeMap::new();
    for e in entries {
        let x = t.entry(e.tier).or_default();
        x.0 += 1;
        x.1 += e.size.unwrap_or(0);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tlpdb_and_manifest_round_trip() {
        let db = read_tlpdb(
            "name 00texlive.config\ndepend release/2023\ndepend revision/70616\n\n\
             name cm\ncatalogue-license knuth\nrunfiles size=1\n RELOC/fonts/tfm/public/cm/cmr10.tfm\n",
        );
        assert_eq!(db.files["fonts/tfm/public/cm/cmr10.tfm"], "cm");
        assert_eq!(db.catalogue["cm"], "knuth");
        assert_eq!(
            (db.release.as_str(), db.revision.as_str()),
            ("2023", "70616")
        );
        let e = Entry {
            tier: Tier::Core,
            path: "fonts/tfm/public/cm/cmr10.tfm".into(),
            size: Some(1),
            hash: Some("ab".into()),
            package: "cm".into(),
            license: "Knuth".into(),
            catalogue: "knuth".into(),
            generated: "-".into(),
        };
        let m = read(&write(std::slice::from_ref(&e), &db)).expect("round trip");
        assert_eq!(m.entries, vec![e]);
        assert_eq!((m.release.as_str(), m.revision.as_str()), ("2023", "70616"));
    }

    #[test]
    fn licences_outside_the_allow_list_are_rejected() {
        assert!(read_licenses("cm\tKnuth\t1979 Donald E. Knuth\n").is_ok());
        assert!(read_licenses("x\tCC-BY-NC\tsomeone\n").is_err());
    }
}
