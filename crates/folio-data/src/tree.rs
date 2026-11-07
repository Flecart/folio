//! One searched tree: its configuration, `ls-R` databases, disk cache and the search
//! algorithm of SPEC §8.1.

use crate::cnf::{parse_path, Cnf, Element};
use crate::format::FileFormat;
use crate::lsr::Db;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Where a tree's configuration comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Config {
    /// Built-in lines (the folio data tree).
    Lines(Vec<String>),
    /// `texmf.cnf` files, earlier ones first.
    Files(Vec<PathBuf>),
    /// No `texmf.cnf`: the roots from one `kpsewhich -var-value=TEXMF` call (run at the
    /// first lookup), with the default per-format paths.
    Kpsewhich(PathBuf),
    /// No `texmf.cnf` and no `kpsewhich`: the standard roots.
    StandardRoots,
    /// The system installation, found at the first lookup ([`crate::system_config`]):
    /// its `texmf.cnf` files, else `kpsewhich`, else the standard roots when
    /// `or_standard`, else nothing (the tree is empty).
    System {
        /// Use the standard roots when no installation is found.
        or_standard: bool,
    },
    /// No configuration: the tree has no paths.
    Empty,
}

struct DbSlot {
    root: PathBuf,
    db: std::sync::Arc<OnceLock<Option<Db>>>,
}

/// Parsed `ls-R` databases by root, shared by the trees of related searches so that
/// each file is read once per run.
pub(crate) type DbStore =
    std::sync::Arc<Mutex<HashMap<PathBuf, std::sync::Arc<OnceLock<Option<Db>>>>>>;

/// The state that is computed at the first lookup.
struct Ready {
    cnf: Cnf,
    paths: HashMap<FileFormat, Vec<Element>>,
    dbs: Vec<DbSlot>,
}

pub(crate) struct Tree {
    config: Config,
    store: DbStore,
    progname: String,
    /// `kpse_init_prog` settings: (prefix, base dpi).
    prog: Mutex<(Option<String>, u32)>,
    ready: OnceLock<Ready>,
    /// Subdirectory lists for `dir//` disk searches.
    subdirs: Mutex<HashMap<PathBuf, std::sync::Arc<Vec<PathBuf>>>>,
    /// Lookup results.
    cache: Mutex<HashMap<(FileFormat, String), Option<PathBuf>>>,
    pub mktexpk: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tree")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// The default `TEXMFCNF` directories (SPEC §8.1).
pub(crate) fn cnf_dirs(selfauto: &HashMap<String, String>) -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("TEXMFCNF").filter(|v| !v.is_empty()) {
        let mut c = Cnf::new("kpsewhich");
        c.builtins.clone_from(selfauto);
        let v = c.expand(&v.to_string_lossy(), 0);
        return parse_path(&v, home().as_deref())
            .into_iter()
            .map(|e| e.dir)
            .collect();
    }
    let mut dirs: Vec<PathBuf> = [
        "/etc/texmf/web2c",
        "/usr/local/share/texmf/web2c",
        "/usr/share/texmf/web2c",
        "/usr/share/texlive/texmf-dist/web2c",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    for (var, sub) in [
        ("SELFAUTOPARENT", "texmf-dist/web2c"),
        ("SELFAUTOGRANDPARENT", "texmf-dist/web2c"),
        ("SELFAUTOPARENT", "texmf-local/web2c"),
        ("SELFAUTOGRANDPARENT", "texmf-local/web2c"),
    ] {
        if let Some(v) = selfauto.get(var) {
            let d = Path::new(v).join(sub);
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    dirs
}

/// `SELFAUTOLOC` and friends, from the `kpsewhich` (or `pdftex`) on `PATH`.
pub(crate) fn selfauto() -> HashMap<String, String> {
    let bin = which("kpsewhich")
        .or_else(|| which("pdftex"))
        .and_then(|p| std::fs::canonicalize(p).ok());
    let loc = bin
        .as_deref()
        .and_then(Path::parent)
        .map_or_else(|| PathBuf::from("/usr/bin"), Path::to_path_buf);
    let up = |p: &Path| {
        p.parent()
            .map_or_else(|| PathBuf::from("/"), Path::to_path_buf)
    };
    let dir = up(&loc);
    let parent = up(&dir);
    let grand = up(&parent);
    let s = |p: &Path| p.to_string_lossy().into_owned();
    HashMap::from([
        ("SELFAUTOLOC".to_string(), s(&loc)),
        ("SELFAUTODIR".to_string(), s(&dir)),
        ("SELFAUTOPARENT".to_string(), s(&parent)),
        ("SELFAUTOGRANDPARENT".to_string(), s(&grand)),
    ])
}

/// The first `name` on `PATH`.
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The standard roots used when no configuration exists (SPEC §8.1).
fn standard_roots() -> String {
    let home_tree = std::env::var("TEXMFHOME")
        .ok()
        .or_else(|| home().map(|h| h.join("texmf").to_string_lossy().into_owned()));
    let mut roots = Vec::new();
    if let Some(h) = home_tree {
        roots.push(h);
    }
    for r in [
        "/usr/local/share/texmf",
        "/var/lib/texmf",
        "/usr/share/texmf",
        "/usr/share/texlive/texmf-dist",
    ] {
        if Path::new(r).join("ls-R").is_file() {
            roots.push(format!("!!{r}"));
        } else {
            roots.push(r.to_string());
        }
    }
    format!("{{{}}}", roots.join(","))
}

/// Configuration lines with the default per-format paths over `$TEXMF`.
fn default_lines(texmf: &str) -> Vec<String> {
    let mut l = vec![format!("TEXMF = {texmf}"), format!("TEXMFDBS = {texmf}")];
    for f in [
        FileFormat::Tfm,
        FileFormat::Vf,
        FileFormat::Type1,
        FileFormat::Enc,
        FileFormat::FontMap,
        FileFormat::Pk,
        FileFormat::Tex,
        FileFormat::Bst,
        FileFormat::Bib,
        FileFormat::MiscFonts,
        FileFormat::TrueType,
        FileFormat::OpenType,
    ] {
        l.push(format!(
            "{} = .:$TEXMF/{}",
            f.vars()[0],
            f.default_subpath()
        ));
    }
    l
}

impl Tree {
    pub fn new(config: Config, progname: &str, store: DbStore) -> Tree {
        Tree {
            config,
            store,
            progname: progname.to_string(),
            prog: Mutex::new((None, 600)),
            ready: OnceLock::new(),
            subdirs: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            mktexpk: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// pdfTeX's `kpse_init_prog(prefix, dpi, NULL, NULL)`: the base resolution and the
    /// `<PREFIX>FONTS` variable for PK fonts. Must be called before the first lookup.
    pub fn init_prog(&self, prefix: &str, dpi: u32) {
        if let Ok(mut p) = self.prog.lock() {
            *p = (Some(prefix.to_string()), dpi);
        }
    }

    fn ready(&self) -> &Ready {
        self.ready.get_or_init(|| self.build())
    }

    /// Initialises the tree and opens all its `ls-R` databases ([`crate::Search::preload`]).
    pub fn preload(&self) {
        for slot in &self.ready().dbs {
            slot.db.get_or_init(|| Db::open(&slot.root));
        }
    }

    /// Has the tree been initialised (its configuration read, its databases found) by a
    /// lookup?
    pub fn loaded(&self) -> bool {
        self.ready.get().is_some()
    }

    /// The configuration, with [`Config::System`] resolved.
    fn effective(&self) -> std::borrow::Cow<'_, Config> {
        match &self.config {
            Config::System { or_standard } => {
                std::borrow::Cow::Owned(crate::system_config().unwrap_or(if *or_standard {
                    Config::StandardRoots
                } else {
                    Config::Empty
                }))
            }
            c => std::borrow::Cow::Borrowed(c),
        }
    }

    fn build(&self) -> Ready {
        let config = self.effective();
        if *config == Config::Empty {
            return Ready {
                cnf: Cnf::new(&self.progname),
                paths: HashMap::new(),
                dbs: Vec::new(),
            };
        }
        self.build_from(&config)
    }

    fn build_from(&self, config: &Config) -> Ready {
        let mut cnf = Cnf::new(&self.progname);
        // a data tree's configuration is self-contained: no `PATH` probing for it
        if !matches!(config, Config::Lines(_)) {
            cnf.builtins = selfauto();
        }
        let (prefix, dpi) = self.prog.lock().map(|p| p.clone()).unwrap_or((None, 600));
        cnf.builtins.insert("MAKETEX_MODE".into(), "ljfour".into());
        cnf.builtins
            .insert("MAKETEX_BASE_DPI".into(), dpi.to_string());
        cnf.builtins
            .insert("progname".into(), self.progname.clone());
        cnf.builtins.insert("engine".into(), "pdftex".into());
        match config {
            Config::System { .. } | Config::Empty => {}
            Config::Lines(lines) => {
                for l in lines {
                    cnf.add_line(l);
                }
            }
            Config::Files(files) => {
                for f in files {
                    if let Ok(t) = std::fs::read_to_string(f) {
                        cnf.add_text(&t);
                    }
                }
            }
            Config::Kpsewhich(bin) => {
                let texmf = std::process::Command::new(bin)
                    .arg("-var-value=TEXMF")
                    .stderr(std::process::Stdio::null())
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(standard_roots);
                for l in default_lines(&texmf) {
                    cnf.add_line(&l);
                }
            }
            Config::StandardRoots => {
                for l in default_lines(&standard_roots()) {
                    cnf.add_line(&l);
                }
            }
        }
        let home = home();
        let mut paths = HashMap::new();
        for f in [
            FileFormat::Tfm,
            FileFormat::Vf,
            FileFormat::Type1,
            FileFormat::Enc,
            FileFormat::FontMap,
            FileFormat::Pk,
            FileFormat::Tex,
            FileFormat::Bst,
            FileFormat::Bib,
            FileFormat::MiscFonts,
            FileFormat::TrueType,
            FileFormat::OpenType,
        ] {
            let mut vars: Vec<String> = Vec::new();
            if f == FileFormat::Pk {
                if let Some(p) = &prefix {
                    vars.push(format!("{p}FONTS"));
                }
            }
            vars.extend(f.vars().iter().map(|v| (*v).to_string()));
            let value = vars
                .iter()
                .find_map(|v| cnf.value(v))
                .or_else(|| {
                    cnf.value("TEXMF")
                        .map(|t| format!(".:{t}/{}", cnf.expand(f.default_subpath(), 0)))
                })
                .unwrap_or_else(|| ".".to_string());
            paths.insert(f, parse_path(&value, home.as_deref()));
        }
        let dbs = cnf
            .value("TEXMFDBS")
            .map(|v| parse_path(&v, home.as_deref()))
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.dir)
            .filter(|d| d.join("ls-R").is_file() || d.join("ls-r").is_file())
            .map(|root| {
                let db = self
                    .store
                    .lock()
                    .map(|mut m| m.entry(root.clone()).or_default().clone())
                    .unwrap_or_default();
                DbSlot { root, db }
            })
            .collect();
        Ready { cnf, paths, dbs }
    }

    /// The configuration variable `name`, expanded (for diagnostics and tests).
    pub fn var(&self, name: &str) -> Option<String> {
        self.ready().cnf.value(name)
    }

    /// The database covering `dir`, and `dir` relative to its root.
    fn covering(&self, dir: &Path) -> Option<(&Db, String)> {
        let r = self.ready();
        for slot in &r.dbs {
            if let Ok(rel) = dir.strip_prefix(&slot.root) {
                let db = slot.db.get_or_init(|| Db::open(&slot.root)).as_ref()?;
                return Some((db, rel.to_string_lossy().into_owned()));
            }
        }
        None
    }

    fn list_subdirs(&self, dir: &Path) -> std::sync::Arc<Vec<PathBuf>> {
        if let Ok(c) = self.subdirs.lock() {
            if let Some(v) = c.get(dir) {
                return v.clone();
            }
        }
        let mut out = Vec::new();
        walk(dir, &mut out, 0);
        let v = std::sync::Arc::new(out);
        if let Ok(mut c) = self.subdirs.lock() {
            c.insert(dir.to_path_buf(), v.clone());
        }
        v
    }

    fn disk(&self, el: &Element, name: &str) -> Option<PathBuf> {
        if el.subdirs {
            self.list_subdirs(&el.dir)
                .iter()
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        } else {
            let p = el.dir.join(name);
            p.is_file().then_some(p)
        }
    }

    fn db(db: &Db, rel: &str, el: &Element, name: &str) -> Option<PathBuf> {
        let (dpart, base) = match name.rsplit_once('/') {
            Some((d, b)) => (d, b),
            None => ("", name),
        };
        for dir in db.lookup(base.as_bytes()) {
            let Ok(dir) = std::str::from_utf8(dir) else {
                continue;
            };
            let prefix = if dpart.is_empty() {
                dir
            } else if dir == dpart {
                ""
            } else if let Some(p) = dir.strip_suffix(dpart).and_then(|p| p.strip_suffix('/')) {
                p
            } else {
                continue;
            };
            let ok = if el.subdirs {
                rel.is_empty()
                    || prefix == rel
                    || prefix.strip_prefix(rel).is_some_and(|r| r.starts_with('/'))
            } else {
                prefix == rel
            };
            if ok {
                let p = db.root.join(dir).join(base);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    /// Every format's path elements, as (directory, with subdirectories) (the pack tier
    /// follows the data tree's paths).
    pub fn elements_all(&self) -> Vec<(FileFormat, Vec<(PathBuf, bool)>)> {
        self.ready()
            .paths
            .iter()
            .map(|(f, els)| (*f, els.iter().map(|e| (e.dir.clone(), e.subdirs)).collect()))
            .collect()
    }

    /// Searches `names` (tried in order with every element) along the path of `fmt`.
    fn search(&self, fmt: FileFormat, names: &[String]) -> Option<PathBuf> {
        self.search_where(fmt, names, |_| true)
    }

    /// [`Tree::search`] along the elements `keep` accepts.
    fn search_where(
        &self,
        fmt: FileFormat,
        names: &[String],
        keep: impl Fn(&Element) -> bool,
    ) -> Option<PathBuf> {
        let els = self.ready().paths.get(&fmt)?;
        let els: Vec<&Element> = els.iter().filter(|e| keep(e)).collect();
        for el in els.iter().copied() {
            match self.covering(&el.dir) {
                Some((db, rel)) => {
                    if let Some(p) = names.iter().find_map(|n| Self::db(db, &rel, el, n)) {
                        return Some(p);
                    }
                }
                None if !el.db_only => {
                    if let Some(p) = names.iter().find_map(|n| self.disk(el, n)) {
                        return Some(p);
                    }
                }
                None => {}
            }
        }
        // second pass: elements under a database that may also be searched on disk
        for el in els.iter().copied().filter(|e| !e.db_only) {
            if self.covering(&el.dir).is_some() {
                if let Some(p) = names.iter().find_map(|n| self.disk(el, n)) {
                    return Some(p);
                }
            }
        }
        None
    }

    /// Finds `name` of format `fmt` (SPEC §8.1).
    pub fn find(&self, name: &str, fmt: FileFormat) -> Option<PathBuf> {
        if name.is_empty() {
            return None;
        }
        let key = (fmt, name.to_string());
        if let Some(r) = self.cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return r;
        }
        let explicit = name.starts_with('/') || name.starts_with("./") || name.starts_with("../");
        let r = if explicit {
            fmt.candidates(name)
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
        } else {
            self.search(fmt, &fmt.candidates(name))
        };
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, r.clone());
        }
        r
    }

    /// [`Tree::find`] without the path elements relative to the current directory
    /// (`.`): the installed file, not a document's own copy of it (SPEC §5.8 "Local
    /// copies of native classes"). Not cached.
    pub fn find_installed(&self, name: &str, fmt: FileFormat) -> Option<PathBuf> {
        if name.is_empty() || name.contains('/') {
            return None;
        }
        self.search_where(fmt, &fmt.candidates(name), |el| el.dir.is_absolute())
    }

    /// Finds the PK font `name` at `dpi` (SPEC §8.1).
    pub fn find_pk(&self, name: &str, dpi: u32) -> Option<PathBuf> {
        let key = (FileFormat::Pk, format!("{name}.{dpi}pk"));
        if let Some(Some(r)) = self.cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return Some(r);
        }
        let tol = dpi / 500 + 1;
        let mut tries = vec![dpi];
        tries.extend((dpi.saturating_sub(tol)..=dpi + tol).filter(|&d| d != dpi));
        if let Some(sizes) = self.var("TEXSIZES") {
            tries.extend(
                sizes
                    .split([':', ';'])
                    .filter_map(|s| s.trim().parse::<u32>().ok()),
            );
        }
        let mut hit = tries
            .iter()
            .find_map(|d| self.search(FileFormat::Pk, &[format!("{name}.{d}pk")]));
        if hit.is_none() && self.mktexpk.load(std::sync::atomic::Ordering::Relaxed) {
            hit = self.run_mktexpk(name, dpi);
        }
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, hit.clone());
        }
        hit
    }

    /// Runs `mktexpk` (ADR-0005; SPEC §8.1).
    fn run_mktexpk(&self, name: &str, dpi: u32) -> Option<PathBuf> {
        if !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return None;
        }
        let bin = which("mktexpk")?;
        let base = self
            .var("MAKETEX_BASE_DPI")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(600);
        let mode = self.var("MAKETEX_MODE").unwrap_or_else(|| "ljfour".into());
        let out = std::process::Command::new(bin)
            .args(["--mfmode", &mode, "--bdpi", &base.to_string()])
            .args([
                "--mag",
                &format!("{dpi}/{base}"),
                "--dpi",
                &dpi.to_string(),
                name,
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let p = PathBuf::from(text.lines().last()?.trim());
        p.is_file().then_some(p)
    }
}

/// `dir` and its subdirectories, depth first, in name order.
fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 30 || !dir.is_dir() {
        return;
    }
    out.push(dir.to_path_buf());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subs.sort();
    for s in subs {
        walk(&s, out, depth + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("folio-tree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn put(p: &Path) {
        std::fs::create_dir_all(p.parent().expect("has parent")).expect("temp dir");
        std::fs::write(p, b"x").expect("temp file");
    }

    // SPEC §8.1: `!!` elements use only ls-R; `//` on disk finds subdirectories;
    // a name with a directory part matches the directory's tail.
    #[test]
    fn s8_1_db_only_and_disk_search() {
        let d = tmp("db");
        put(&d.join("db/fonts/tfm/a/x.tfm"));
        put(&d.join("db/fonts/tfm/a/notindb.tfm"));
        put(&d.join("db/tex/latex/pkg/sub/s.sty"));
        put(&d.join("disk/fonts/tfm/deep/er/y.tfm"));
        std::fs::write(
            d.join("db/ls-R"),
            "% ls-R\n./fonts/tfm/a:\nx.tfm\n\n./tex/latex/pkg/sub:\ns.sty\n",
        )
        .expect("temp file");
        let db = d.join("db").display().to_string();
        let disk = d.join("disk").display().to_string();
        let t = Tree::new(
            Config::Lines(vec![
                format!("TEXMFDBS = {db}"),
                format!("TFMFONTS = !!{db}/fonts/tfm//:{disk}/fonts/tfm//"),
                format!("TEXINPUTS = !!{db}/tex//"),
            ]),
            "pdflatex",
            DbStore::default(),
        );
        assert_eq!(
            t.find("x", FileFormat::Tfm),
            Some(d.join("db/fonts/tfm/a/x.tfm"))
        );
        assert_eq!(t.find("notindb", FileFormat::Tfm), None);
        assert_eq!(
            t.find("y.tfm", FileFormat::Tfm),
            Some(d.join("disk/fonts/tfm/deep/er/y.tfm"))
        );
        assert_eq!(
            t.find("sub/s.sty", FileFormat::Tex),
            Some(d.join("db/tex/latex/pkg/sub/s.sty"))
        );
        assert_eq!(t.find("other/s.sty", FileFormat::Tex), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    // SPEC §8.1: PK fonts within the resolution tolerance.
    #[test]
    fn s8_1_pk_tolerance() {
        let d = tmp("pk");
        put(&d.join("fonts/pk/ljfour/x/abc.601pk"));
        let root = d.display().to_string();
        let t = Tree::new(
            Config::Lines(vec![format!("PKFONTS = {root}/fonts/pk/$MAKETEX_MODE//")]),
            "pdflatex",
            DbStore::default(),
        );
        t.init_prog("FOLIOTEST", 600);
        assert_eq!(
            t.find_pk("abc", 600),
            Some(d.join("fonts/pk/ljfour/x/abc.601pk"))
        );
        assert_eq!(t.find_pk("abc", 700), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
