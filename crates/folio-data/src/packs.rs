//! The data-pack index and the pack tier of the search (SPEC §8.1, ADR-0013).
//!
//! A **pack** is a set of unmodified TeX Live files, about one TeX Live package, shipped
//! as an archive that the CLI downloads on demand into a content-addressed cache
//! (`<cache>/<sha256>/`, the files at their texmf-relative paths). The **index** maps
//! every file of every pack to its pack, and records each pack's hash, size, licence and
//! TeX Live origin. It is one text file (format version 1):
//!
//! ```text
//! folio-pack-index 1
//! index tl2023.1                  the index version (immutable)
//! texlive 2023 70616              the TeX Live release and tlpdb revision
//! packs N                         counts of the four sections that follow
//! excluded M
//! dirs D
//! files F
//! P<TAB>name<TAB>files<TAB>tar-size<TAB>tar-sha256<TAB>gz-size<TAB>licence<TAB>tlpkg@rev   (N lines, sorted by name)
//! X<TAB>tlpkg<TAB>reason          (M lines: TeX Live packages left out, and why)
//! D<TAB>dir                       (D lines, sorted; texmf-relative directories)
//! name<TAB>dir<TAB>pack           (F lines, sorted by name, then dir; pack is a P line
//!                                  number, or `x` and an X line number)
//! ```
//!
//! Lookups binary-search the file lines by name (the buffer is kept as read, plus one
//! `u32` per file line), so loading the index is one read and one pass over it. Nothing
//! here verifies signatures or downloads anything (ADR-0005): the CLI verifies the index
//! when it installs it, and verifies each pack before it enters the cache. The library
//! only reads the index and the cache, and records which packs a run needed and did not
//! find in the cache ([`crate::Search::pack_misses`]).

use crate::format::FileFormat;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The first line of a version-1 index.
pub const MAGIC: &str = "folio-pack-index 1";

/// Where a [`crate::Search`] finds the pack index and the pack cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackConfig {
    /// The index file (already verified by whoever installed it).
    pub index: PathBuf,
    /// The pack cache: pack `h` is the directory `<cache>/<h>`.
    pub cache: PathBuf,
}

/// One pack, as the index describes it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pack {
    /// The pack name (`cm-super`, `cm-super@sfrm`).
    pub name: String,
    /// The number of files.
    pub files: u32,
    /// The size of the canonical tar (the uncompressed pack).
    pub size: u64,
    /// The SHA-256 of the canonical tar, in lowercase hex: the pack's identity.
    pub sha256: String,
    /// The size of the compressed archive that is downloaded.
    pub gz_size: u64,
    /// The licence (Debian short names, ` and `-joined).
    pub licence: String,
    /// The TeX Live package and revision (`cm-super@15878`).
    pub source: String,
}

/// What a file line refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackRef {
    /// A pack (its index in [`Index::packs`]).
    Pack(u32),
    /// A TeX Live package left out of the packs (its index in [`Index::excluded`]).
    Excluded(u32),
}

/// A parsed index. The file lines are not kept: each file is one entry (its name's
/// 64-bit hash, directory and pack), sorted by hash, so a lookup is a binary search and
/// the index costs 16 bytes per file in memory.
pub struct Index {
    /// The index version (`tl2023.1`).
    pub version: String,
    /// The TeX Live release and tlpdb revision (`2023 70616`).
    pub texlive: String,
    /// The packs, sorted by name.
    pub packs: Vec<Pack>,
    /// The TeX Live packages left out, with the reason.
    pub excluded: Vec<(String, String)>,
    /// The directories, concatenated; directory `i` ends at `dir_ends[i]`.
    dir_bytes: String,
    dir_ends: Vec<u32>,
    /// The files, sorted by name hash (stable: a name's directories stay in order).
    entries: Vec<Entry>,
}

/// One file of the index.
#[derive(Clone, Copy, Debug)]
struct Entry {
    hash: u64,
    dir: u32,
    /// The pack, or `EXCLUDED | x` for left-out package `x`.
    pack: u32,
}

const EXCLUDED: u32 = 1 << 31;

impl fmt::Debug for Index {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Index")
            .field("version", &self.version)
            .field("packs", &self.packs.len())
            .field("files", &self.entries.len())
            .finish_non_exhaustive()
    }
}

fn field<'a>(it: &mut impl Iterator<Item = &'a str>, what: &str) -> Result<&'a str, String> {
    it.next().ok_or_else(|| format!("missing {what}"))
}

fn num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    s.parse().map_err(|_| format!("bad {what} `{s}`"))
}

/// The hash of a file name in the index (the `ls-R` index's hash, SPEC §8.1).
fn name_hash(name: &[u8]) -> u64 {
    crate::lsr::hash(name)
}

impl Index {
    /// Reads and parses the index at `path`, line by line (the file is never held in
    /// memory whole).
    pub fn open(path: &Path) -> Result<Index, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Index::read(std::io::BufReader::with_capacity(64 * 1024, f))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Parses an index held in memory.
    pub fn parse(buf: Vec<u8>) -> Result<Index, String> {
        Index::read(std::io::Cursor::new(buf))
    }

    /// Parses an index from `r`.
    #[allow(clippy::too_many_lines)]
    pub fn read(mut r: impl std::io::BufRead) -> Result<Index, String> {
        let mut line = String::new();
        let mut lineno = 0usize;
        let mut next = |line: &mut String| -> Result<bool, String> {
            line.clear();
            let n = r.read_line(line).map_err(|e| e.to_string())?;
            if line.ends_with('\n') {
                line.pop();
            }
            lineno += 1;
            Ok(n > 0)
        };
        if !next(&mut line)? || line != MAGIC {
            return Err(format!("not a folio pack index (expected `{MAGIC}`)"));
        }
        let mut version = String::new();
        let mut texlive = String::new();
        let mut counts: HashMap<String, usize> = HashMap::new();
        // header: `key value` lines up to and including `files N`
        loop {
            if !next(&mut line)? {
                return Err("truncated header".into());
            }
            let (k, v) = line.split_once(' ').unwrap_or((&line, ""));
            match k {
                "index" => version = v.to_string(),
                "texlive" => texlive = v.to_string(),
                "packs" | "excluded" | "dirs" | "files" => {
                    counts.insert(k.to_string(), num(v, k)?);
                }
                _ => {} // later minor versions may add header lines
            }
            if k == "files" {
                break;
            }
        }
        if version.is_empty() {
            return Err("no `index` line".into());
        }
        let count = |k: &str| counts.get(k).copied().ok_or(format!("no `{k}` count"));
        let (np, nx, nd, nf) = (
            count("packs")?,
            count("excluded")?,
            count("dirs")?,
            count("files")?,
        );
        if np >= EXCLUDED as usize || nx >= EXCLUDED as usize {
            return Err("too many packs".into());
        }
        let mut packs = Vec::with_capacity(np);
        for i in 0..np {
            let err = |e: String| format!("pack line {}: {e}", i + 1);
            if !next(&mut line)? {
                return Err("truncated pack list".into());
            }
            let mut it = line.split('\t');
            if it.next() != Some("P") {
                return Err(err("expected a `P` line".into()));
            }
            let name = field(&mut it, "name").map_err(err)?.to_string();
            let files = num(field(&mut it, "files").map_err(err)?, "count").map_err(err)?;
            let size = num(field(&mut it, "size").map_err(err)?, "size").map_err(err)?;
            let sha256 = field(&mut it, "sha256").map_err(err)?.to_string();
            if sha256.len() != 64 || !sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(err(format!("bad sha256 `{sha256}`")));
            }
            let gz_size = num(field(&mut it, "gz-size").map_err(err)?, "size").map_err(err)?;
            let licence = field(&mut it, "licence").map_err(err)?.to_string();
            let source = field(&mut it, "source").map_err(err)?.to_string();
            if packs.last().is_some_and(|p: &Pack| p.name >= name) {
                return Err(err("packs out of order".into()));
            }
            packs.push(Pack {
                name,
                files,
                size,
                sha256,
                gz_size,
                licence,
                source,
            });
        }
        let mut excluded = Vec::with_capacity(nx);
        for _ in 0..nx {
            if !next(&mut line)? {
                return Err("truncated exclusions".into());
            }
            let mut it = line.splitn(3, '\t');
            if it.next() != Some("X") {
                return Err("expected an `X` line".into());
            }
            let pkg = it.next().unwrap_or_default().to_string();
            let why = it.next().unwrap_or_default().to_string();
            excluded.push((pkg, why));
        }
        let mut dir_bytes = String::new();
        let mut dir_ends = Vec::with_capacity(nd);
        for _ in 0..nd {
            if !next(&mut line)? {
                return Err("truncated directories".into());
            }
            let d = line.strip_prefix("D\t").ok_or("expected a `D` line")?;
            dir_bytes.push_str(d);
            dir_ends.push(dir_bytes.len() as u32);
        }
        // the file lines, as bytes (most of the file: no UTF-8 check, no `str` split)
        let dec = |b: &[u8]| -> Option<u32> {
            if b.is_empty() || b.len() > 9 {
                return None;
            }
            b.iter().try_fold(0u32, |n, &c| {
                c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0'))
            })
        };
        let mut entries = Vec::with_capacity(nf);
        let mut buf = Vec::with_capacity(256);
        loop {
            buf.clear();
            if r.read_until(b'\n', &mut buf).map_err(|e| e.to_string())? == 0 {
                break;
            }
            if buf.last() == Some(&b'\n') {
                buf.pop();
            }
            if buf.is_empty() {
                continue;
            }
            let bad = || format!("bad file line {}", entries.len() + 1);
            let t1 = buf.iter().position(|&c| c == b'\t').ok_or_else(bad)?;
            let rest = &buf[t1 + 1..];
            let t2 = rest.iter().position(|&c| c == b'\t').ok_or_else(bad)?;
            let dir = dec(&rest[..t2]).ok_or_else(bad)?;
            let p = &rest[t2 + 1..];
            let pack = match p.split_first() {
                Some((b'x', x)) => EXCLUDED | dec(x).ok_or_else(bad)?,
                _ => dec(p).ok_or_else(bad)?,
            };
            let ok_ref = if pack & EXCLUDED == 0 {
                (pack as usize) < np
            } else {
                ((pack & !EXCLUDED) as usize) < nx
            };
            if dir as usize >= nd || !ok_ref {
                return Err(format!("file line {} refers to nothing", entries.len() + 1));
            }
            entries.push(Entry {
                hash: name_hash(&buf[..t1]),
                dir,
                pack,
            });
        }
        if entries.len() != nf {
            return Err(format!(
                "{} file lines, the header says {nf}",
                entries.len()
            ));
        }
        // a name's lines are in directory order, and directory ids are sorted
        entries.sort_unstable_by_key(|e| (e.hash, e.dir));
        Ok(Index {
            version,
            texlive,
            packs,
            excluded,
            dir_bytes,
            dir_ends,
            entries,
        })
    }

    /// The number of files.
    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    /// The bytes held in memory (the tables and strings).
    pub fn memory(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.dir_bytes.capacity()
            + self.dir_ends.capacity() * 4
            + self
                .packs
                .iter()
                .map(|p| {
                    std::mem::size_of::<Pack>()
                        + p.name.len()
                        + p.sha256.len()
                        + p.licence.len()
                        + p.source.len()
                })
                .sum::<usize>()
            + self
                .excluded
                .iter()
                .map(|(a, b)| 48 + a.len() + b.len())
                .sum::<usize>()
    }

    /// Directory `i`.
    pub fn dir(&self, i: u32) -> &str {
        let i = i as usize;
        let a = if i == 0 {
            0
        } else {
            self.dir_ends[i - 1] as usize
        };
        &self.dir_bytes[a..self.dir_ends[i] as usize]
    }

    /// The files named `base`, as (directory, pack), in index order. A name is known by
    /// its 64-bit hash only; the caller checks that a cached file exists, so a collision
    /// can at worst add a candidate.
    pub fn entries<'a>(&'a self, base: &str) -> impl Iterator<Item = (&'a str, PackRef)> + 'a {
        let h = name_hash(base.as_bytes());
        let lo = self.entries.partition_point(|e| e.hash < h);
        self.entries[lo..]
            .iter()
            .take_while(move |e| e.hash == h)
            .map(move |e| {
                let r = if e.pack & EXCLUDED == 0 {
                    PackRef::Pack(e.pack)
                } else {
                    PackRef::Excluded(e.pack & !EXCLUDED)
                };
                (self.dir(e.dir), r)
            })
    }

    /// The pack named `name`.
    pub fn pack_by_name(&self, name: &str) -> Option<u32> {
        self.packs
            .binary_search_by(|p| p.name.as_str().cmp(name))
            .ok()
            .map(|i| i as u32)
    }

    /// The pack whose hash is `sha256`.
    pub fn pack_by_hash(&self, sha256: &str) -> Option<u32> {
        self.packs
            .iter()
            .position(|p| p.sha256 == sha256)
            .map(|i| i as u32)
    }
}

/// The texmf-relative search path of a format in the pack tier: (directory, with
/// subdirectories), from the data tree's built-in configuration
/// ([`crate::bundle_cnf_lines`]) without its current-directory element.
fn elements(fmt: FileFormat) -> Vec<(String, bool)> {
    static ROOT: &str = "/folio-pack-tier";
    static CACHE: OnceLock<HashMap<FileFormat, Vec<(String, bool)>>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let t = crate::tree::Tree::new(
                crate::tree::Config::Lines(crate::bundle_cnf_lines(Path::new(ROOT))),
                "pdflatex",
                crate::tree::DbStore::default(),
            );
            t.elements_all()
                .into_iter()
                .map(|(f, els)| {
                    let rel = els
                        .into_iter()
                        .filter_map(|(d, sub)| {
                            let r = d.strip_prefix(ROOT).ok()?;
                            Some((r.to_string_lossy().into_owned(), sub))
                        })
                        .collect();
                    (f, rel)
                })
                .collect()
        })
        .get(&fmt)
        .cloned()
        .unwrap_or_default()
}

/// Does directory `dir` (of a file found under the name with directory part `dpart`)
/// match element `rel` (SPEC §8.1: a name with a directory part matches files whose
/// directory ends in that part)?
fn matches(dir: &str, dpart: &str, rel: &str, subdirs: bool) -> bool {
    let prefix = if dpart.is_empty() {
        dir
    } else if dir == dpart {
        ""
    } else if let Some(p) = dir.strip_suffix(dpart).and_then(|p| p.strip_suffix('/')) {
        p
    } else {
        return false;
    };
    if subdirs {
        rel.is_empty()
            || prefix == rel
            || prefix.strip_prefix(rel).is_some_and(|r| r.starts_with('/'))
    } else {
        prefix == rel
    }
}

/// The result of a lookup in the pack tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// In a cached pack.
    Hit(PathBuf),
    /// In pack `.0`, which is not in the cache; `.1` is the texmf-relative path.
    Pending(u32, String),
    /// Only in TeX Live packages left out of the packs.
    Excluded(u32, String),
    /// Not in the index.
    Absent,
    /// The index could not be read (it is not installed yet).
    NoIndex,
}

/// A pack a run needed that is not in the cache, and the files it was needed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackMiss {
    /// The pack.
    pub pack: Pack,
    /// The texmf-relative paths looked up in it.
    pub files: Vec<String>,
}

/// A file that only a left-out TeX Live package has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcludedFile {
    /// The texmf-relative path.
    pub file: String,
    /// The TeX Live package.
    pub package: String,
    /// Why it was left out.
    pub reason: String,
}

#[derive(Default)]
struct State {
    /// pack -> is its directory in the cache?
    cached: HashMap<u32, bool>,
    misses: BTreeMap<u32, BTreeSet<String>>,
    used: BTreeSet<u32>,
    excluded: BTreeMap<String, u32>,
    /// A lookup that no tier answered was made while the index was unreadable.
    no_index_miss: bool,
}

/// The pack tier of a search, shared by the searches of a run.
pub(crate) struct PackTier {
    config: PackConfig,
    index: OnceLock<Result<Index, String>>,
    state: Mutex<State>,
}

impl PackTier {
    pub fn new(config: PackConfig) -> PackTier {
        PackTier {
            config,
            index: OnceLock::new(),
            state: Mutex::new(State::default()),
        }
    }

    /// The index, read at the first lookup that reaches the tier.
    pub fn index(&self) -> Result<&Index, &str> {
        self.index
            .get_or_init(|| Index::open(&self.config.index))
            .as_ref()
            .map_err(String::as_str)
    }

    pub fn loaded(&self) -> bool {
        self.index.get().is_some()
    }

    pub fn cache(&self) -> &Path {
        &self.config.cache
    }

    fn pack_dir(&self, ix: &Index, p: u32) -> PathBuf {
        self.config.cache.join(&ix.packs[p as usize].sha256)
    }

    fn is_cached(&self, ix: &Index, p: u32) -> bool {
        let Ok(mut s) = self.state.lock() else {
            return false;
        };
        *s.cached
            .entry(p)
            .or_insert_with(|| self.pack_dir(ix, p).is_dir())
    }

    /// Looks `names` (candidates, tried in order with every element) up in the index.
    pub fn find(&self, fmt: FileFormat, names: &[String]) -> Found {
        let Ok(ix) = self.index() else {
            return Found::NoIndex;
        };
        let mut excluded = None;
        for (rel, subdirs) in elements(fmt) {
            for n in names {
                let (dpart, base) = n.rsplit_once('/').unwrap_or(("", n));
                for (dir, r) in ix.entries(base) {
                    if !matches(dir, dpart, &rel, subdirs) {
                        continue;
                    }
                    let path = format!("{dir}/{base}");
                    match r {
                        PackRef::Pack(p) => {
                            if self.is_cached(ix, p) {
                                let f = self.pack_dir(ix, p).join(&path);
                                // a name-hash collision names a file the pack lacks
                                if !f.is_file() {
                                    continue;
                                }
                                if let Ok(mut s) = self.state.lock() {
                                    s.used.insert(p);
                                }
                                return Found::Hit(f);
                            }
                            return Found::Pending(p, path);
                        }
                        PackRef::Excluded(x) => {
                            excluded.get_or_insert((x, path));
                        }
                    }
                }
            }
        }
        excluded.map_or(Found::Absent, |(x, p)| Found::Excluded(x, p))
    }

    /// Records a lookup that only an uncached pack (or a left-out package) answers.
    pub fn record(&self, f: &Found) {
        let Ok(mut s) = self.state.lock() else {
            return;
        };
        match f {
            Found::Pending(p, path) => {
                s.misses.entry(*p).or_default().insert(path.clone());
            }
            Found::Excluded(x, path) => {
                s.excluded.insert(path.clone(), *x);
            }
            Found::NoIndex => s.no_index_miss = true,
            Found::Hit(_) | Found::Absent => {}
        }
    }

    /// Did a lookup that no tier answered need the (unreadable) index?
    pub fn index_needed(&self) -> bool {
        self.loaded() && self.index().is_err() && self.state.lock().is_ok_and(|s| s.no_index_miss)
    }

    pub fn misses(&self) -> Vec<PackMiss> {
        if !self.loaded() {
            return Vec::new();
        }
        let (Ok(ix), Ok(s)) = (self.index(), self.state.lock()) else {
            return Vec::new();
        };
        s.misses
            .iter()
            .map(|(p, files)| PackMiss {
                pack: ix.packs[*p as usize].clone(),
                files: files.iter().cloned().collect(),
            })
            .collect()
    }

    pub fn used(&self) -> Vec<Pack> {
        if !self.loaded() {
            return Vec::new();
        }
        let (Ok(ix), Ok(s)) = (self.index(), self.state.lock()) else {
            return Vec::new();
        };
        s.used
            .iter()
            .map(|p| ix.packs[*p as usize].clone())
            .collect()
    }

    pub fn excluded(&self) -> Vec<ExcludedFile> {
        if !self.loaded() {
            return Vec::new();
        }
        let (Ok(ix), Ok(s)) = (self.index(), self.state.lock()) else {
            return Vec::new();
        };
        s.excluded
            .iter()
            .map(|(f, x)| {
                let (pkg, why) = &ix.excluded[*x as usize];
                ExcludedFile {
                    file: f.clone(),
                    package: pkg.clone(),
                    reason: why.clone(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> String {
        let h = |c: char| c.to_string().repeat(64);
        format!(
            "{MAGIC}\nindex test.1\ntexlive 2023 70616\npacks 2\nexcluded 1\ndirs 3\nfiles 5\n\
             P\talpha\t2\t3072\t{}\t100\tLPPL-1.3c+\talpha@1\n\
             P\tbeta\t2\t3072\t{}\t100\tGPL-2+\tbeta@2\n\
             X\tgamma\tlicence `nosell` is not free\n\
             D\tfonts/tfm/public/alpha\n\
             D\ttex/latex/alpha\n\
             D\ttex/latex/beta\n\
             alpha.sty\t1\t0\n\
             alpha10.tfm\t0\t0\n\
             beta.sty\t2\t1\n\
             common.sty\t2\t1\n\
             gamma.sty\t2\tx0\n",
            h('a'),
            h('b')
        )
    }

    // SPEC §8.1: the index format.
    #[test]
    fn s8_1_index_parses_and_finds_by_name() {
        let ix = Index::parse(sample().into_bytes()).expect("valid index");
        assert_eq!(ix.version, "test.1");
        assert_eq!(ix.packs.len(), 2);
        assert_eq!(ix.file_count(), 5);
        let e: Vec<_> = ix.entries("beta.sty").collect();
        assert_eq!(e, vec![("tex/latex/beta", PackRef::Pack(1))]);
        assert_eq!(ix.entries("nothing.sty").count(), 0);
        assert_eq!(ix.entries("alpha10.tfm").count(), 1);
        assert_eq!(ix.pack_by_name("beta"), Some(1));
        assert_eq!(ix.dir(0), "fonts/tfm/public/alpha");
        assert_eq!(ix.dir(2), "tex/latex/beta");
        assert!(Index::parse(b"not an index\n".to_vec()).is_err());
        // a dangling reference is rejected
        let bad = sample().replace("common.sty\t2\t1", "common.sty\t9\t1");
        assert!(Index::parse(bad.into_bytes()).is_err());
    }

    // SPEC §8.1: the pack tier follows the data tree's paths.
    #[test]
    fn s8_1_pack_tier_paths() {
        assert!(elements(FileFormat::Tfm).contains(&("fonts/tfm".to_string(), true)));
        let tex = elements(FileFormat::Tex);
        assert_eq!(tex[0], ("tex/latex".to_string(), true));
        assert!(matches("tex/latex/beta", "", "tex/latex", true));
        assert!(matches("tex/latex/beta", "beta", "tex/latex", true));
        assert!(!matches("tex/latex/beta", "alpha", "tex/latex", true));
        assert!(!matches("fonts/tfm/x", "", "tex", true));
    }
}
