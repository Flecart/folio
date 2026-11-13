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
pub mod derived;
mod format;
mod lsr;
pub mod packs;
mod tree;

pub use format::FileFormat;
pub use packs::{ExcludedFile, Pack, PackConfig, PackMiss};
use tree::{Config, Tree as TreeSearch};

/// The name of the marker file at the root of a folio data tree.
pub const MARKER: &str = "FOLIO-DATA";

/// Where a [`Search`] tree comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKind {
    /// The folio data tree.
    Bundle,
    /// The pack cache (on-demand data packs, ADR-0013).
    Pack,
    /// An installed TeX Live (kpathsea configuration from its `texmf.cnf`).
    System,
}

impl fmt::Display for TreeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TreeKind::Bundle => "bundle",
            TreeKind::Pack => "pack",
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
    /// The pack index and cache, searched after the data trees and before the system
    /// tree (ADR-0013).
    pub packs: Option<PackConfig>,
}

impl DataConfig {
    /// The configuration of folio's libraries before data trees existed: the system
    /// TeX installation only.
    pub fn system_only() -> DataConfig {
        DataConfig {
            bundle: None,
            extra: Vec::new(),
            system: true,
            packs: None,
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
    /// The pack tier, shared by the searches of a run ([`Search::for_program`]).
    packs: Option<Arc<packs::PackTier>>,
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
    ///
    /// The trees are initialised lazily: a tree's configuration and `ls-R` databases are
    /// read at the first lookup that reaches it. The system tree is reached only by a
    /// lookup the data trees cannot answer, so a run that the data trees satisfy never
    /// reads TeX Live's `texmf.cnf` or its multi-megabyte `ls-R` files.
    pub fn new(progname: &str, config: &DataConfig) -> Search {
        Search::build(progname, config, tree::DbStore::default())
    }

    fn build(progname: &str, config: &DataConfig, store: tree::DbStore) -> Search {
        let system = Config::System {
            or_standard: config.bundle.is_none(),
        };
        Search::build_with(progname, config, store, system)
    }

    fn build_with(
        progname: &str,
        config: &DataConfig,
        store: tree::DbStore,
        system: Config,
    ) -> Search {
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
            // its configuration is found at the first lookup that reaches it
            trees.push(Arc::new(Tree {
                kind: TreeKind::System,
                root: None,
                search: TreeSearch::new(system, progname, store.clone()),
            }));
        }
        Search {
            trees,
            trace: None,
            config: config.clone(),
            store,
            packs: config
                .packs
                .clone()
                .map(|p| Arc::new(packs::PackTier::new(p))),
        }
    }

    /// The same trees for another program name (`bibtex`), sharing the `ls-R`
    /// databases already read, and the trace hook.
    #[must_use]
    pub fn for_program(&self, progname: &str) -> Search {
        let mut s = Search::build(progname, &self.config, self.store.clone());
        s.trace.clone_from(&self.trace);
        s.packs.clone_from(&self.packs);
        s
    }

    /// Reports every lookup to `trace`.
    #[must_use]
    pub fn with_trace(mut self, trace: Option<Trace>) -> Search {
        self.trace = trace;
        self
    }

    /// Reads every tree's configuration and `ls-R` databases now, as the first lookups
    /// would. A run calls it on a worker thread at its start, so that reading the
    /// databases (tens of milliseconds for TeX Live's) overlaps the parse; a lookup
    /// meanwhile waits for the database it needs.
    pub fn preload(&self) {
        for t in &self.trees {
            t.search.preload();
        }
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
        let system = self.has_system();
        let bundles = self
            .trees
            .iter()
            .filter(|t| t.kind == TreeKind::Bundle)
            .map(|t| (t.kind, t.root.as_deref()));
        let pack = self.packs.iter().map(|p| (TreeKind::Pack, Some(p.cache())));
        let sys = self
            .trees
            .iter()
            .filter(move |t| t.kind == TreeKind::System && system)
            .map(|t| (t.kind, t.root.as_deref()));
        bundles.chain(pack).chain(sys)
    }

    /// Has a tree of kind `kind` been initialised by a lookup (its configuration read,
    /// its `ls-R` databases found)? A run that the data trees satisfy never initialises
    /// the system tree.
    pub fn loaded(&self, kind: TreeKind) -> bool {
        if kind == TreeKind::Pack {
            return self.packs.as_ref().is_some_and(|p| p.loaded());
        }
        self.trees
            .iter()
            .any(|t| t.kind == kind && t.search.loaded())
    }

    /// The value of configuration variable `name` in the first tree that defines it,
    /// with variables expanded (`folio doctor`, tests).
    pub fn var(&self, name: &str) -> Option<String> {
        self.trees.iter().find_map(|t| t.search.var(name))
    }

    /// Has the chain a system tree (a TeX installation was found, or there is no data
    /// tree and the standard roots are searched)?
    pub fn has_system(&self) -> bool {
        self.config.system && (self.config.bundle.is_none() || system_available())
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

    /// The trees of kind `kind`.
    fn of(&self, kind: TreeKind) -> impl Iterator<Item = &Arc<Tree>> {
        self.trees.iter().filter(move |t| t.kind == kind)
    }

    /// The candidate names of `name` for the pack tier (none for an explicit path,
    /// which is never searched: SPEC §8.1).
    fn pack_names(name: &str, fmt: FileFormat) -> Option<Vec<String>> {
        let explicit = name.starts_with('/') || name.starts_with("./") || name.starts_with("../");
        (!explicit && !name.is_empty()).then(|| fmt.candidates(name))
    }

    /// Looks `names` up in the pack tier.
    fn pack_find(&self, names: Option<&[String]>, fmt: FileFormat) -> packs::Found {
        match (&self.packs, names) {
            (Some(p), Some(n)) => p.find(fmt, n),
            _ => packs::Found::Absent,
        }
    }

    /// The pack-tier lookup of `names` in the chain: a cached pack answers; a pack that
    /// is not cached is noted, and recorded as a miss when the system tree does not
    /// answer either (`system`, called only then).
    fn with_packs(
        &self,
        names: Option<&[String]>,
        fmt: FileFormat,
        system: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<(PathBuf, TreeKind)> {
        match self.pack_find(names, fmt) {
            packs::Found::Hit(p) => Some((p, TreeKind::Pack)),
            other => {
                let hit = system().map(|p| (p, TreeKind::System));
                if hit.is_none() {
                    if let Some(t) = &self.packs {
                        t.record(&other);
                    }
                }
                hit
            }
        }
    }

    /// Finds `name` in the first tree that has it: the data trees, then the pack cache,
    /// then the system tree (SPEC §8.1).
    pub fn find(&self, name: impl AsRef<[u8]>, fmt: FileFormat) -> Option<PathBuf> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let hit = self
            .of(TreeKind::Bundle)
            .find_map(|t| t.search.find(&n, fmt).map(|p| (p, TreeKind::Bundle)))
            .or_else(|| {
                let names = Self::pack_names(&n, fmt);
                self.with_packs(names.as_deref(), fmt, || {
                    self.of(TreeKind::System)
                        .find_map(|t| t.search.find(&n, fmt))
                })
            });
        self.report(
            fmt.name(),
            name,
            hit.as_ref().map(|(p, k)| (p.as_path(), *k)),
        );
        hit.map(|h| h.0)
    }

    /// Finds the installed `name` (a data tree, else the system tree; not the current
    /// directory, not the pack cache): the distributed file a document's local copy is
    /// compared with (SPEC §5.8 "Local copies of native classes"). Not traced.
    pub fn find_installed(&self, name: impl AsRef<[u8]>, fmt: FileFormat) -> Option<PathBuf> {
        let n = String::from_utf8_lossy(name.as_ref());
        self.of(TreeKind::Bundle)
            .chain(self.of(TreeKind::System))
            .find_map(|t| t.search.find_installed(&n, fmt))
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
        let hit = if kind == TreeKind::Pack {
            let names = Self::pack_names(&n, fmt);
            self.with_packs(names.as_deref(), fmt, || None).map(|h| h.0)
        } else {
            self.of(kind).find_map(|t| t.search.find(&n, fmt))
        };
        self.report(fmt.name(), name, hit.as_deref().map(|p| (p, kind)));
        hit
    }

    /// Finds `name`, a companion of the file `beside` (a font's VF beside its TFM,
    /// microtype's per-family configuration beside `microtype.cfg`): when `beside` is in
    /// a data tree, only the data trees are searched, as they ship such files with the
    /// file they belong to; when it is in a pack, the data trees and the packs
    /// (SPEC §8.1); otherwise every tree is.
    pub fn find_beside(
        &self,
        name: impl AsRef<[u8]>,
        fmt: FileFormat,
        beside: &Path,
    ) -> Option<PathBuf> {
        if self.in_bundle(beside) {
            self.find_in(TreeKind::Bundle, name, fmt)
        } else if self.in_pack_cache(beside) {
            let name = name.as_ref();
            let n = String::from_utf8_lossy(name);
            let hit = self
                .of(TreeKind::Bundle)
                .find_map(|t| t.search.find(&n, fmt).map(|p| (p, TreeKind::Bundle)))
                .or_else(|| {
                    let names = Self::pack_names(&n, fmt);
                    self.with_packs(names.as_deref(), fmt, || None)
                });
            self.report(
                fmt.name(),
                name,
                hit.as_ref().map(|(p, k)| (p.as_path(), *k)),
            );
            hit.map(|h| h.0)
        } else {
            self.find(name, fmt)
        }
    }

    fn in_bundle(&self, path: &Path) -> bool {
        self.of(TreeKind::Bundle)
            .any(|t| t.root.as_deref().is_some_and(|r| path.starts_with(r)))
    }

    fn in_pack_cache(&self, path: &Path) -> bool {
        self.packs
            .as_ref()
            .is_some_and(|p| path.starts_with(p.cache()))
    }

    /// Is `path` in one of the folio data trees (or the pack cache)?
    pub fn in_data_tree(&self, path: &Path) -> bool {
        self.in_bundle(path) || self.in_pack_cache(path)
    }

    /// Does a folio data tree (or a pack) have the PK font `name` at `dpi` (with the
    /// resolution tolerance of [`Search::find_pk`])? Not reported to the trace hook: the
    /// font backend asks this to know that a font is a bitmap font before it looks the
    /// PK file up (SPEC §8.1). A pack answers whether or not it is cached.
    pub fn data_tree_has_pk(&self, name: impl AsRef<[u8]>, dpi: u32) -> bool {
        let n = String::from_utf8_lossy(name.as_ref());
        self.of(TreeKind::Bundle)
            .any(|t| t.search.find_pk(&n, dpi).is_some())
            || self.packs.as_ref().is_some_and(|p| {
                matches!(
                    p.find(FileFormat::Pk, &pk_names(&n, dpi)),
                    packs::Found::Hit(_) | packs::Found::Pending(..)
                )
            })
    }

    /// Finds `name` in every tree that has it, in search order (map files, whose
    /// entries add up: SPEC §8.1). A pack that is not cached is recorded as a miss
    /// when no tree after the data trees has the file.
    pub fn find_each(&self, name: impl AsRef<[u8]>, fmt: FileFormat) -> Vec<(TreeKind, PathBuf)> {
        let name = name.as_ref();
        let n = String::from_utf8_lossy(name);
        let mut hits: Vec<(TreeKind, PathBuf)> = self
            .of(TreeKind::Bundle)
            .filter_map(|t| t.search.find(&n, fmt).map(|p| (t.kind, p)))
            .collect();
        let names = Self::pack_names(&n, fmt);
        let pack = self.pack_find(names.as_deref(), fmt);
        if let packs::Found::Hit(p) = &pack {
            hits.push((TreeKind::Pack, p.clone()));
        }
        let before = hits.len();
        hits.extend(
            self.of(TreeKind::System)
                .filter_map(|t| t.search.find(&n, fmt).map(|p| (t.kind, p))),
        );
        if hits.len() == before {
            if let Some(t) = &self.packs {
                t.record(&pack);
            }
        }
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
            .of(TreeKind::Bundle)
            .find_map(|t| t.search.find_pk(&n, dpi).map(|p| (p, TreeKind::Bundle)))
            .or_else(|| {
                let names = pk_names(&n, dpi);
                self.with_packs(Some(&names), FileFormat::Pk, || {
                    self.of(TreeKind::System)
                        .find_map(|t| t.search.find_pk(&n, dpi))
                })
            });
        let shown = format!("{}.{dpi}pk", String::from_utf8_lossy(name));
        self.report(
            "pk",
            shown.as_bytes(),
            hit.as_ref().map(|(p, k)| (p.as_path(), *k)),
        );
        hit.map(|h| h.0)
    }

    /// The packs this run needed that are not in the cache, with the files it looked up
    /// in them (empty without a pack tier). The CLI fetches them and compiles again
    /// (ADR-0013).
    pub fn pack_misses(&self) -> Vec<PackMiss> {
        self.packs.as_ref().map(|p| p.misses()).unwrap_or_default()
    }

    /// The cached packs this run read files from.
    pub fn packs_used(&self) -> Vec<Pack> {
        self.packs.as_ref().map(|p| p.used()).unwrap_or_default()
    }

    /// Files that only TeX Live packages left out of the packs have (non-free or
    /// unknown licences), with the reason.
    pub fn pack_excluded(&self) -> Vec<ExcludedFile> {
        self.packs
            .as_ref()
            .map(|p| p.excluded())
            .unwrap_or_default()
    }

    /// Did a lookup that no tree answered find the pack index unreadable (not installed
    /// yet)? The CLI then fetches the index and compiles again.
    pub fn pack_index_needed(&self) -> bool {
        self.packs.as_ref().is_some_and(|p| p.index_needed())
    }

    /// Why the pack index could not be read, if it was needed and could not be.
    pub fn pack_index_error(&self) -> Option<String> {
        let p = self.packs.as_ref()?;
        if !p.loaded() {
            return None;
        }
        p.index().err().map(str::to_string)
    }
}

/// The PK file names tried for `name` at `dpi` in the pack tier: `dpi`, then the
/// resolutions within the tolerance (SPEC §8.1).
fn pk_names(name: &str, dpi: u32) -> Vec<String> {
    let tol = dpi / 500 + 1;
    std::iter::once(dpi)
        .chain((dpi.saturating_sub(tol)..=dpi + tol).filter(|&d| d != dpi))
        .map(|d| format!("{name}.{d}pk"))
        .collect()
}

/// How the system tree is configured (SPEC §8.1): its `texmf.cnf` files, else the
/// `kpsewhich` on `PATH`, else `None`.
pub(crate) fn system_config() -> Option<Config> {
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
                packs: None,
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
                packs: None,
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

    // SPEC §8.1: the system tree is initialised at the first lookup the data trees
    // cannot answer, and never when they answer every lookup.
    #[test]
    fn s8_1_system_tree_is_read_only_on_a_bundle_miss() {
        let d = tmp("lazy");
        let bundle = d.join("bundle");
        tree(&bundle);
        // a system tree with the bundle's files and more
        let sys = d.join("sys");
        tree(&sys);
        std::fs::create_dir_all(sys.join("fonts/vf/x")).expect("temp dir");
        std::fs::write(sys.join("fonts/vf/x/abc10.vf"), b"vf").expect("temp dir");
        std::fs::write(sys.join("tex/latex/y/sys.sty"), b"sty").expect("temp dir");
        std::fs::write(
            sys.join("ls-R"),
            "% ls-R\n./fonts/tfm/x:\nabc10.tfm\n\n./fonts/vf/x:\nabc10.vf\n\n\
             ./tex/latex/y:\nfoo.sty\nsys.sty\n",
        )
        .expect("temp dir");
        let r = sys.display();
        let system = Config::Lines(vec![
            format!("TEXMFDBS = {r}"),
            format!("TFMFONTS = !!{r}/fonts/tfm//"),
            format!("VFFONTS = !!{r}/fonts/vf//"),
            format!("TEXINPUTS = !!{r}/tex//"),
        ]);
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l2 = log.clone();
        let config = DataConfig {
            bundle: Some(bundle.clone()),
            extra: Vec::new(),
            system: true,
            packs: None,
        };
        let s = Search::build_with("pdflatex", &config, tree::DbStore::default(), system)
            .with_trace(Some(Arc::new(move |e: &Lookup<'_>| {
                l2.lock()
                    .expect("not poisoned")
                    .push((e.name.to_string(), e.tree));
            })));
        let tfm = s.find("abc10.tfm", FileFormat::Tfm).expect("in the bundle");
        assert_eq!(s.find("foo.sty", FileFormat::Tex).map(|_| ()), Some(()));
        // a VF beside a bundle TFM: the bundle only (the system's VF is not used)
        assert_eq!(s.find_beside("abc10.vf", FileFormat::Vf, &tfm), None);
        assert!(!s.data_tree_has_pk("abc10", 600));
        assert!(!s.loaded(TreeKind::System), "the system tree was read");
        assert!(s.loaded(TreeKind::Bundle));
        assert!(log
            .lock()
            .expect("not poisoned")
            .iter()
            .all(|(_, t)| *t != Some(TreeKind::System)));
        // a miss: the system tree answers
        assert_eq!(
            s.find("sys.sty", FileFormat::Tex),
            Some(sys.join("tex/latex/y/sys.sty"))
        );
        assert!(s.loaded(TreeKind::System));
        assert_eq!(
            log.lock().expect("not poisoned").last(),
            Some(&("sys.sty".to_string(), Some(TreeKind::System)))
        );
        // a VF beside a system file is searched in every tree
        assert_eq!(
            s.find_beside("abc10.vf", FileFormat::Vf, &sys.join("x")),
            Some(sys.join("fonts/vf/x/abc10.vf"))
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

    // SPEC §8.1, ADR-0013: the pack tier answers after the data trees and before the
    // system tree; an uncached pack is a miss only when the system tree misses too.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn s8_1_pack_tier_order_and_misses() {
        let d = tmp("packtier");
        let bundle = d.join("bundle");
        tree(&bundle);
        let cache = d.join("cache");
        let alpha = cache.join("a".repeat(64));
        std::fs::create_dir_all(alpha.join("tex/latex/alpha")).expect("temp dir");
        std::fs::write(alpha.join("tex/latex/alpha/alpha.sty"), b"a").expect("temp dir");
        let index = d.join("index.fpi");
        std::fs::write(&index, packs::tests::sample()).expect("temp dir");
        let config = DataConfig {
            bundle: Some(bundle.clone()),
            extra: Vec::new(),
            system: false,
            packs: Some(PackConfig {
                index,
                cache: cache.clone(),
            }),
        };
        let s = Search::new("pdflatex", &config);
        // the bundle answers without reading the index
        assert!(s.find("foo.sty", FileFormat::Tex).is_some());
        assert!(!s.loaded(TreeKind::Pack));
        // a cached pack answers
        assert_eq!(
            s.find("alpha", FileFormat::Tex),
            None,
            "alpha.tex is not alpha.sty"
        );
        assert_eq!(
            s.find("alpha.sty", FileFormat::Tex),
            Some(alpha.join("tex/latex/alpha/alpha.sty"))
        );
        assert!(s.in_data_tree(&alpha.join("tex/latex/alpha/alpha.sty")));
        // an uncached pack is a miss, recorded with the file
        assert_eq!(s.find("beta.sty", FileFormat::Tex), None);
        assert_eq!(s.find("gamma.sty", FileFormat::Tex), None);
        let m = s.pack_misses();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pack.name, "beta");
        assert_eq!(m[0].files, vec!["tex/latex/beta/beta.sty"]);
        assert_eq!(s.packs_used()[0].name, "alpha");
        let x = s.pack_excluded();
        assert_eq!(x[0].package, "gamma");
        // the bibtex search shares the tier
        let b = s.for_program("bibtex");
        b.find("common.sty", FileFormat::Tex);
        assert_eq!(s.pack_misses()[0].files.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
