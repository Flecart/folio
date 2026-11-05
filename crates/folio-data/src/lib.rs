//! Where folio finds its data files (SPEC §8.1, ADR-0010).
//!
//! Folio reads TeX data files (TFM and VF metrics, Type 1 fonts, `.enc` and `.map`
//! files, `.fd` font definitions, hyphenation patterns, BibTeX styles, and the `.sty`
//! files it executes) by kpathsea's documented rules (SPEC §8.1), implemented here from
//! the kpathsea manual: `texmf.cnf` variables, path and brace expansion, `ls-R`
//! databases, suffixes and PK resolutions. It searches an ordered list of trees:
//!
//! 1. the **folio data tree** (the "bundle"), a texmf tree shipped with folio, with an
//!    `ls-R` index at its root. It is searched with a built-in configuration
//!    ([`bundle_cnf_lines`]): no `texmf.cnf` is read, so it works on a system without
//!    TeX Live;
//! 2. the **system tree**, an installed TeX Live found through its `texmf.cnf` (or, without
//!    one, `kpsewhich` or the standard roots), as a long-tail fallback for files the
//!    bundle does not have.
//!
//! [`Search`] is the chain; every lookup goes through [`Search::find`] or
//! [`Search::find_pk`], which can report each lookup and its result to a [`Trace`]
//! hook (the CLI's `--trace-files`). The data-tree discovery order of the CLI is
//! [`discover`].

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod cnf;
mod format;
mod lsr;
mod tree;

pub use format::FileFormat;
use tree::{Config, Tree as TreeSearch};

/// The name of the marker file at the root of a folio data tree.
pub const MARKER: &str = "FOLIO-DATA";

/// Where a [`Search`] tree comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKind {
    /// The folio data tree.
    Bundle,
    /// An installed TeX Live (kpathsea configuration from its `texmf.cnf`).
    System,
}

impl fmt::Display for TreeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TreeKind::Bundle => "bundle",
            TreeKind::System => "system",
        })
    }
}

/// Which trees a [`Search`] uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataConfig {
    /// The folio data tree, searched first.
    pub bundle: Option<PathBuf>,
    /// Further folio data trees searched after `bundle` (add-on packages such as
    /// `folio-fonts-extra`; see [`extra_trees`]).
    pub extra: Vec<PathBuf>,
    /// Search the system TeX installation after the bundle.
    pub system: bool,
}

impl DataConfig {
    /// The configuration of folio's libraries before data trees existed: the system
    /// TeX installation only.
    pub fn system_only() -> DataConfig {
        DataConfig {
            bundle: None,
            extra: Vec::new(),
            system: true,
        }
    }
}

/// One lookup, as reported to a [`Trace`] hook.
#[derive(Debug)]
pub struct Lookup<'a> {
    /// The kpathsea format name (`tfm`, `tex`, `pk`, ...).
    pub format: &'static str,
    /// The name looked up.
    pub name: &'a str,
    /// The file found, if any.
    pub path: Option<&'a Path>,
    /// The tree it was found in.
    pub tree: Option<TreeKind>,
}

/// A hook called with every lookup ([`Search::with_trace`]).
pub type Trace = Arc<dyn Fn(&Lookup<'_>) + Send + Sync>;

struct Tree {
    kind: TreeKind,
    root: Option<PathBuf>,
    search: TreeSearch,
}

/// A chain of trees: the folio data tree (and its add-on trees), then the system tree.
///
/// Clones share the trees, their `ls-R` databases and their lookup caches.
#[derive(Clone)]
pub struct Search {
    trees: Vec<Arc<Tree>>,
    trace: Option<Trace>,
    /// The configuration, for [`Search::for_program`].
    config: DataConfig,
    store: tree::DbStore,
}

impl fmt::Debug for Search {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Search")
            .field(
                "trees",
                &self
                    .trees
                    .iter()
                    .map(|t| (t.kind, &t.root))
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// The kpathsea configuration of a folio data tree rooted at `root`: the variables a
/// `texmf.cnf` would set, every path element restricted to the tree's `ls-R` (`!!`)
/// except the current directory, as pdfTeX searches it first.
pub fn bundle_cnf_lines(root: &Path) -> Vec<String> {
    let r = root.to_string_lossy();
    let db = |sub: &str| format!(".:!!{r}/{sub}");
    vec![
        format!("TEXMF = {r}"),
        format!("TEXMFDIST = {r}"),
        format!("TEXMFDBS = {r}"),
        format!("VARTEXFONTS = {r}/fonts"),
        format!("TEXINPUTS = {}", db("tex/{latex,generic,}//")),
        format!("TFMFONTS = {}", db("fonts/tfm//")),
        format!("VFFONTS = {}", db("fonts/vf//")),
        format!("T1FONTS = {}", db("fonts/type1//")),
        format!("AFMFONTS = {}", db("fonts/afm//")),
        format!("TTFONTS = {}", db("fonts/truetype//")),
        format!("OPENTYPEFONTS = {}", db("fonts/opentype//")),
        format!("ENCFONTS = {}", db("fonts/enc//")),
        format!("TEXFONTMAPS = {}", db("fonts/map//")),
        format!("SFDFONTS = {}", db("fonts/sfd//")),
        format!("MISCFONTS = {}", db("fonts/misc//")),
        format!("PKFONTS = {}", db("fonts/pk/{$MAKETEX_MODE,modeless}//")),
        format!("GLYPHFONTS = {}", db("fonts")),
        format!("TEXFONTS = {}", db("fonts")),
        format!("BSTINPUTS = {}", db("bibtex/{bst,csf}//")),
        format!("BIBINPUTS = {}", db("bibtex/bib//")),
    ]
}

impl Search {
    /// A search over the trees of `config`, for program name `progname`
    /// (`pdflatex`, `bibtex`). A system tree is only added when a `texmf.cnf` is
    /// found (see [`system_available`]).
    pub fn new(progname: &str, config: &DataConfig) -> Search {
        Search::build(progname, config, tree::DbStore::default())
    }

    fn build(progname: &str, config: &DataConfig, store: tree::DbStore) -> Search {
        let mut trees = Vec::new();
        for root in config.bundle.iter().chain(&config.extra) {
            trees.push(Arc::new(Tree {
                kind: TreeKind::Bundle,
                root: Some(root.clone()),
                search: TreeSearch::new(
                    Config::Lines(bundle_cnf_lines(root)),
                    progname,
                    store.clone(),
                ),
            }));
        }
        if config.system {
            let sys = system_config();
            if sys.is_some() || config.bundle.is_none() {
                trees.push(Arc::new(Tree {
                    kind: TreeKind::System,
                    root: None,
                    search: TreeSearch::new(
                        sys.unwrap_or(Config::StandardRoots),
                        progname,
                        store.clone(),
                    ),
                }));
            }
        }
        Search {
            trees,
            trace: None,
            config: config.clone(),
            store,
        }
    }

    /// The same trees for another program name (`bibtex`), sharing the `ls-R`
    /// databases already read, and the trace hook.
    #[must_use]
    pub fn for_program(&self, progname: &str) -> Search {
        let mut s = Search::build(progname, &self.config, self.store.clone());
        s.trace.clone_from(&self.trace);
        s
    }

    /// Reports every lookup to `trace`.
    #[must_use]
    pub fn with_trace(mut self, trace: Option<Trace>) -> Search {
        self.trace = trace;
        self
    }

    /// `kpse_init_prog` on every tree (pdfTeX: `"PDFTEX", 600, <mode>, NULL`).
    pub fn init_prog(&self, prefix: &str, dpi: u32) {
        for t in &self.trees {
            t.search.init_prog(prefix, dpi);
        }
    }

    /// Opt in to running `mktexpk` for missing PK fonts, in the system tree only
    /// (the bundle has no METAFONT; ADR-0005).
    pub fn enable_mktexpk(&self) {
        for t in self.trees.iter().filter(|t| t.kind == TreeKind::System) {
            t.search
                .mktexpk
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The trees searched, in order, with the bundle's root.
    pub fn trees(&self) -> impl Iterator<Item = (TreeKind, Option<&Path>)> {
        self.trees.iter().map(|t| (t.kind, t.root.as_deref()))
    }

    /// The value of configuration variable `name` in the first tree that defines it,
    /// with variables expanded (`folio doctor`, tests).
    pub fn var(&self, name: &str) -> Option<String> {
        self.trees.iter().find_map(|t| t.search.var(name))
    }

    /// Has the chain a system tree?
    pub fn has_system(&self) -> bool {
        self.trees.iter().any(|t| t.kind == TreeKind::System)
    }

    fn report(&self, fmt: &'static str, name: &[u8], hit: Option<(&Path, TreeKind)>) {
        if let Some(t) = &self.trace {
            let name = String::from_utf8_lossy(name);
            t(&Lookup {
                format: fmt,
                name: &name,
                path: hit.map(|h| h.0),
                tree: hit.map(|h| h.1),
            });
        }
    }

    /// Finds `name` in the first tree that has it.
    pub fn find(&self, name: impl AsRef<[u8]>, fmt: FileFormat) -> Option<PathBuf> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let hit = self
            .trees
            .iter()
            .find_map(|t| t.search.find(&n, fmt).map(|p| (p, t.kind)));
        self.report(
            fmt.name(),
            name,
            hit.as_ref().map(|(p, k)| (p.as_path(), *k)),
        );
        hit.map(|h| h.0)
    }

    /// Finds `name` in the trees of kind `kind` only.
    pub fn find_in(
        &self,
        kind: TreeKind,
        name: impl AsRef<[u8]>,
        fmt: FileFormat,
    ) -> Option<PathBuf> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let hit = self
            .trees
            .iter()
            .filter(|t| t.kind == kind)
            .find_map(|t| t.search.find(&n, fmt));
        self.report(fmt.name(), name, hit.as_deref().map(|p| (p, kind)));
        hit
    }

    /// Finds `name` in every tree that has it, in search order (map files, whose
    /// entries add up: SPEC §8.1).
    pub fn find_each(&self, name: impl AsRef<[u8]>, fmt: FileFormat) -> Vec<(TreeKind, PathBuf)> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let hits: Vec<(TreeKind, PathBuf)> = self
            .trees
            .iter()
            .filter_map(|t| t.search.find(&n, fmt).map(|p| (t.kind, p)))
            .collect();
        for (k, p) in &hits {
            self.report(fmt.name(), name, Some((p, *k)));
        }
        if hits.is_empty() {
            self.report(fmt.name(), name, None);
        }
        hits
    }

    /// Finds the PK font `name` at `dpi` (the resolution tolerance and fallback
    /// resolutions of SPEC §8.1) in the first tree that has it.
    pub fn find_pk(&self, name: impl AsRef<[u8]>, dpi: u32) -> Option<PathBuf> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let hit = self
            .trees
            .iter()
            .find_map(|t| t.search.find_pk(&n, dpi).map(|p| (p, t.kind)));
        let shown = format!("{}.{dpi}pk", String::from_utf8_lossy(name));
        self.report(
            "pk",
            shown.as_bytes(),
            hit.as_ref().map(|(p, k)| (p.as_path(), *k)),
        );
        hit.map(|h| h.0)
    }
}

/// How the system tree is configured (SPEC §8.1): its `texmf.cnf` files, else the
/// `kpsewhich` on `PATH`, else `None`.
fn system_config() -> Option<Config> {
    let files = system_cnf_files();
    if !files.is_empty() {
        return Some(Config::Files(files));
    }
    tree::which("kpsewhich").map(Config::Kpsewhich)
}

/// Does the system have a TeX installation (a `texmf.cnf` or a `kpsewhich`)?
pub fn system_available() -> bool {
    system_config().is_some()
}

/// The `texmf.cnf` files of the system installation, earlier ones taking precedence.
pub fn system_cnf_files() -> Vec<PathBuf> {
    tree::cnf_dirs(&tree::selfauto())
        .into_iter()
        .map(|d| d.join("texmf.cnf"))
        .filter(|f| f.is_file())
        .collect()
}

/// Is `dir` a folio data tree (it has the [`MARKER`] file and an `ls-R` index)?
pub fn is_data_tree(dir: &Path) -> bool {
    dir.join(MARKER).is_file() && dir.join("ls-R").is_file()
}

/// How [`discover`] found the data tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `--data-dir`.
    Flag,
    /// `$FOLIO_DATA`.
    Env,
    /// `<exe>/../share/folio/texmf`.
    Relative,
    /// `/usr/share/folio/texmf`.
    System,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Source::Flag => "--data-dir",
            Source::Env => "$FOLIO_DATA",
            Source::Relative => "<exe>/../share/folio/texmf",
            Source::System => "/usr/share/folio/texmf",
        })
    }
}

/// The default system-wide location of the folio data tree.
pub const SYSTEM_DATA_DIR: &str = "/usr/share/folio/texmf";

/// A data-tree candidate that is not a folio data tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotADataTree {
    /// Where the path came from.
    pub source: Source,
    /// The path.
    pub path: PathBuf,
}

impl fmt::Display for NotADataTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}) is not a folio data tree (no {} and ls-R)",
            self.path.display(),
            self.source,
            MARKER
        )
    }
}

/// Finds the folio data tree, in order (SPEC §8.1):
/// 1. `flag` (`--data-dir`);
/// 2. `env` (`$FOLIO_DATA`; empty means unset);
/// 3. `<exe>/../share/folio/texmf`, for `exe` the canonical path of the running
///    executable (relocatable installs: a tarball unpacked anywhere);
/// 4. `/usr/share/folio/texmf`.
///
/// An explicit `flag` or `env` path that is not a data tree is an error; the implicit
/// locations are skipped when they are not. `Ok(None)` when none is found.
pub fn discover(
    flag: Option<&Path>,
    env: Option<OsString>,
    exe: Option<&Path>,
) -> Result<Option<(PathBuf, Source)>, NotADataTree> {
    let explicit = [
        (flag.map(Path::to_path_buf), Source::Flag),
        (
            env.filter(|e| !e.is_empty()).map(PathBuf::from),
            Source::Env,
        ),
    ];
    for (p, source) in explicit {
        if let Some(p) = p {
            if is_data_tree(&p) {
                return Ok(Some((p, source)));
            }
            return Err(NotADataTree { source, path: p });
        }
    }
    let rel = exe
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|d| d.join("share/folio/texmf"));
    let implicit = [
        (rel, Source::Relative),
        (Some(PathBuf::from(SYSTEM_DATA_DIR)), Source::System),
    ];
    for (p, source) in implicit {
        if let Some(p) = p.filter(|p| is_data_tree(p)) {
            return Ok(Some((p, source)));
        }
    }
    Ok(None)
}

/// The add-on data trees installed next to `root`: its sibling directories named
/// `texmf-*` (e.g. `/usr/share/folio/texmf-extra` from `folio-fonts-extra`) that are
/// folio data trees, sorted by name.
pub fn extra_trees(root: &Path) -> Vec<PathBuf> {
    let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
        return Vec::new();
    };
    let prefix = format!("{}-", name.to_string_lossy());
    let mut out: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .filter(|p| is_data_tree(p))
        .collect();
    out.sort();
    out
}

/// Reads `key: value` lines of the data tree's [`MARKER`] file (its version and the
/// TeX Live release its files come from).
pub fn tree_info(root: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(root.join(MARKER))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(dir: &Path) {
        std::fs::create_dir_all(dir.join("fonts/tfm/x")).expect("temp dir");
        std::fs::create_dir_all(dir.join("tex/latex/y")).expect("temp dir");
        std::fs::write(dir.join("fonts/tfm/x/abc10.tfm"), b"tfm").expect("temp dir");
        std::fs::write(dir.join("tex/latex/y/foo.sty"), b"sty").expect("temp dir");
        std::fs::write(dir.join(MARKER), "version: test\ntexlive: 2023\n").expect("temp dir");
        std::fs::write(
            dir.join("ls-R"),
            "% ls-R -- filename database for kpathsea; do not change this line.\n\
             ./:\nfonts\ntex\n\n./fonts/tfm/x:\nabc10.tfm\n\n./tex/latex/y:\nfoo.sty\n",
        )
        .expect("temp dir");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("folio-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    // SPEC §8.1
    #[test]
    fn s8_1_bundle_search_needs_no_texmf_cnf() {
        let d = tmp("search");
        tree(&d);
        let s = Search::new(
            "pdflatex",
            &DataConfig {
                bundle: Some(d.clone()),
                extra: Vec::new(),
                system: false,
            },
        );
        assert_eq!(
            s.find("abc10", FileFormat::Tfm),
            Some(d.join("fonts/tfm/x/abc10.tfm"))
        );
        assert_eq!(
            s.find("foo.sty", FileFormat::Tex),
            Some(d.join("tex/latex/y/foo.sty"))
        );
        assert_eq!(s.find("nothere.sty", FileFormat::Tex), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    // SPEC §8.1
    #[test]
    fn s8_1_trace_reports_hits_and_misses() {
        let d = tmp("trace");
        tree(&d);
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l2 = log.clone();
        let s = Search::new(
            "pdflatex",
            &DataConfig {
                bundle: Some(d.clone()),
                extra: Vec::new(),
                system: false,
            },
        )
        .with_trace(Some(Arc::new(move |e: &Lookup<'_>| {
            l2.lock()
                .expect("not poisoned")
                .push((e.format, e.name.to_string(), e.tree));
        })));
        s.find("abc10", FileFormat::Tfm);
        s.find("zzz", FileFormat::Tfm);
        let got = log.lock().expect("not poisoned").clone();
        assert_eq!(
            got,
            vec![
                ("tfm", "abc10".to_string(), Some(TreeKind::Bundle)),
                ("tfm", "zzz".to_string(), None)
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    // SPEC §8.1
    #[test]
    fn s8_1_discovery_order() {
        let d = tmp("disc");
        tree(&d);
        let bin = d.join("bin/folio");
        let shared = d.join("share/folio/texmf");
        std::fs::create_dir_all(&shared).expect("temp dir");
        tree(&shared);
        // flag beats env beats <exe>/../share
        assert_eq!(
            discover(Some(&d), Some(shared.clone().into()), Some(&bin)),
            Ok(Some((d.clone(), Source::Flag)))
        );
        assert_eq!(
            discover(None, Some(d.clone().into()), Some(&bin)),
            Ok(Some((d.clone(), Source::Env)))
        );
        assert_eq!(
            discover(None, Some(OsString::new()), Some(&bin)),
            Ok(Some((shared.clone(), Source::Relative)))
        );
        // an explicit path that is not a tree is an error
        let bad = d.join("fonts");
        assert!(discover(Some(&bad), None, None).is_err());
        assert_eq!(tree_info(&d)[1], ("texlive".into(), "2023".into()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
