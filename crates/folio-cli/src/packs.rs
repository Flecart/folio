//! On-demand data packs in the CLI (ADR-0013, SPEC §8.1).
//!
//! The libraries only *read* the pack index and cache, and record the packs a run needed
//! that are not cached (`folio_data::Search::pack_misses`). This module decides what to
//! do about them, and is the only place that downloads (ADR-0005):
//!
//! 1. [`pack_config`] gives the data configuration its pack tier: the index of the
//!    version in use (`folio.lock`'s, else the pinned one) from `$FOLIO_PACKS_INDEX`, the
//!    cache, or the copy shipped beside the data tree, and the cache directory.
//! 2. After a compile, [`after_compile`] looks at the misses. When fetching is on and
//!    there are new ones, it returns [`RETRY`]: `main` then calls [`fetch_pending`],
//!    which downloads the packs in parallel (and the index, if it is missing), and
//!    compiles again. The discovery run's PDF and diagnostics are dropped, so the output
//!    never depends on what was cached before. At most [`MAX_ROUNDS`] rounds.
//! 3. Otherwise it reports what is still missing: `W0803` (offline), `W0804` (fetch
//!    failed), `E0805` (a pack or index that is not what the signed index says), `W0806`
//!    (only in TeX Live packages left out of the packs for their licence).
//!
//! Commands: `folio fetch` and `folio cache` ([`fetch_cmd`], [`cache_cmd`]).

use folio_diag::{codes, DiagSink, Diagnostic};
use folio_packs::cache::Cache;
use folio_packs::lock::{self, Lock};
use folio_packs::pin::Pin;
use folio_packs::{trust, PackError};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The exit code `run` returns when packs must be fetched and the document compiled
/// again (never the process's exit status).
pub const RETRY: u8 = 254;

/// The most compile rounds (a fetched `.fd` can name fonts in further packs).
pub const MAX_ROUNDS: u32 = 6;

/// Parallel downloads.
const JOBS: usize = 8;

/// Where the index in use came from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum IndexFrom {
    /// `$FOLIO_PACKS_INDEX` (verified at start).
    Explicit,
    /// The cache (verified when it was installed).
    Cache,
    /// Shipped with the data tree (`<share>/folio/packs/<version>.fpi`).
    Shipped,
    /// Not available yet: fetched at the first lookup that needs it.
    Missing,
}

#[derive(Debug)]
struct Session {
    cache: Cache,
    version: String,
    index: PathBuf,
    from: IndexFrom,
    mirrors: Vec<String>,
    offline: bool,
    pin: Pin,
    lock: Option<Lock>,
    /// Packs to fetch before the next round.
    pending: Vec<folio_data::Pack>,
    need_index: bool,
    /// Packs (by hash) that failed, with the error, and the file they were needed for.
    failed: Vec<(folio_data::Pack, PackError, String)>,
    index_error: Option<(bool, String)>,
    rounds: u32,
    fetched: Vec<folio_data::Pack>,
    quiet: bool,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn env_on(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1" | "yes" | "on" | "true")
    )
}

/// The mirrors: `$FOLIO_PACKS_URL` (whitespace- or comma-separated) else the pin's;
/// `http://` only with `FOLIO_PACKS_ALLOW_HTTP=1`.
fn mirrors(pin: &Pin) -> Vec<String> {
    let allow_http = env_on("FOLIO_PACKS_ALLOW_HTTP");
    let list: Vec<String> = match std::env::var("FOLIO_PACKS_URL") {
        Ok(v) if !v.trim().is_empty() => v
            .split([',', ' ', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => pin.urls.clone(),
    };
    list.into_iter()
        .filter(|u| u.starts_with("https://") || (allow_http && u.starts_with("http://")))
        .collect()
}

fn cache_root() -> Option<PathBuf> {
    folio_packs::cache::default_root(
        std::env::var_os("FOLIO_CACHE"),
        std::env::var_os("XDG_CACHE_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Is fetching off (`--offline`, `FOLIO_OFFLINE=1`)?
pub fn offline() -> bool {
    env_on("FOLIO_OFFLINE")
}

fn read_lock() -> Option<Lock> {
    let p = std::env::current_dir().ok()?.join(lock::FILE);
    let t = std::fs::read_to_string(&p).ok()?;
    match Lock::parse(&t) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("warning: {e}; ignored");
            None
        }
    }
}

fn verify_file(index: &Path, version: &str, pin: &Pin) -> Result<(), String> {
    let bytes = std::fs::read(index).map_err(|e| format!("{}: {e}", index.display()))?;
    let mut sig_path = index.as_os_str().to_owned();
    sig_path.push(".minisig");
    let sig = std::fs::read_to_string(PathBuf::from(sig_path)).ok();
    let keys = trust::trusted_keys(pin, std::env::var("FOLIO_PACKS_PUBKEY").ok().as_deref());
    trust::verify_index(&bytes, version, sig.as_deref(), pin, &keys).map_err(|e| e.0)
}

fn start(bundle: Option<&Path>) -> Option<Session> {
    if matches!(
        std::env::var("FOLIO_PACKS").as_deref(),
        Ok("never" | "0" | "off" | "no")
    ) {
        return None;
    }
    let cache = Cache::new(cache_root()?);
    let pin = Pin::builtin();
    let lock = read_lock();
    let version = lock
        .as_ref()
        .and_then(|l| l.index.as_ref().map(|i| i.0.clone()))
        .unwrap_or_else(|| pin.index.clone());
    let mut index_error = None;
    let (index, from) =
        if let Some(p) = std::env::var_os("FOLIO_PACKS_INDEX").filter(|p| !p.is_empty()) {
            let p = PathBuf::from(p);
            // the version is the file's own
            let v = folio_data::packs::Index::open(&p).map(|i| i.version);
            match v.and_then(|v| verify_file(&p, &v, &pin).map(|()| v)) {
                Ok(_) => (p, IndexFrom::Explicit),
                Err(e) => {
                    index_error = Some((true, e));
                    (p, IndexFrom::Missing)
                }
            }
        } else {
            let cached = cache.index_path(&version);
            let shipped = bundle
                .and_then(Path::parent)
                .map(|d| d.join("packs").join(format!("{version}.fpi")));
            if cached.is_file() {
                (cached, IndexFrom::Cache)
            } else if let Some(s) = shipped.filter(|s| s.is_file()) {
                (s, IndexFrom::Shipped)
            } else {
                (cached, IndexFrom::Missing)
            }
        };
    // No index on disk and no trusted key to verify a downloaded one: the release index
    // is not published yet (or this build pins none), so the tier is off rather than
    // trying a download that can only fail.
    if matches!(from, IndexFrom::Missing)
        && index_error.is_none()
        && trust::trusted_keys(&pin, std::env::var("FOLIO_PACKS_PUBKEY").ok().as_deref()).is_empty()
    {
        return None;
    }
    Some(Session {
        mirrors: mirrors(&pin),
        cache,
        version,
        index,
        from,
        offline: offline(),
        pin,
        lock,
        pending: Vec::new(),
        need_index: false,
        failed: Vec::new(),
        index_error,
        rounds: 0,
        fetched: Vec::new(),
        quiet: false,
    })
}

/// The pack tier for the data configuration (`None` when packs are off or there is no
/// cache directory).
pub fn pack_config(bundle: Option<&Path>) -> Option<folio_data::PackConfig> {
    let mut s = SESSION.lock().ok()?;
    if s.is_none() {
        *s = start(bundle);
    }
    let s = s.as_ref()?;
    if s.index_error.as_ref().is_some_and(|e| e.0) {
        return None;
    }
    Some(folio_data::PackConfig {
        index: s.index.clone(),
        cache: s.cache.packs_dir(),
    })
}

/// Silences the fetch notes (`--quiet`).
pub fn set_quiet(q: bool) {
    if let Ok(mut s) = SESSION.lock() {
        if let Some(s) = s.as_mut() {
            s.quiet = q;
        }
    }
}

/// After a compile: [`RETRY`] when packs are to be fetched first; otherwise the
/// diagnostics for what is missing are added to `sink`.
#[allow(clippy::too_many_lines)] // the retry decision, then one report per kind of miss
pub fn after_compile(search: &folio_data::Search, sink: &mut DiagSink) -> Option<u8> {
    let mut guard = SESSION.lock().ok()?;
    let s = guard.as_mut()?;
    if let Some((true, e)) = &s.index_error {
        sink.emit(Diagnostic::new(
            codes::PACK_INTEGRITY,
            format!("the data-pack index {} was rejected: {e}", s.version),
        ));
        return None;
    }
    let mut misses = search.pack_misses();
    // a font from a pack has its map line in the generated map, which the next round
    // would ask for: fetch it in the same batch
    if !s.offline
        && misses
            .iter()
            .any(|m| m.files.iter().any(|f| f.starts_with("fonts/tfm/")))
    {
        let _ = search.find_in(
            folio_data::TreeKind::Pack,
            "pdftex.map",
            folio_data::FileFormat::FontMap,
        );
        misses = search.pack_misses();
    }
    let index_missing = search.pack_index_needed() && s.from == IndexFrom::Missing;
    let fetch = !s.offline && s.rounds + 1 < MAX_ROUNDS;
    if fetch && index_missing && !s.need_index && s.index_error.is_none() {
        s.need_index = true;
        s.rounds += 1;
        return Some(RETRY);
    }
    let failed: BTreeSet<&str> = s.failed.iter().map(|f| f.0.sha256.as_str()).collect();
    let new: Vec<folio_data::Pack> = misses
        .iter()
        .filter(|m| !failed.contains(m.pack.sha256.as_str()))
        .map(|m| m.pack.clone())
        .collect();
    if fetch && !new.is_empty() {
        s.pending = new;
        s.rounds += 1;
        return Some(RETRY);
    }
    // report
    if index_missing {
        let why = if s.offline {
            "fetching is off (--offline / FOLIO_OFFLINE=1)".to_string()
        } else {
            s.index_error
                .as_ref()
                .map_or_else(|| "it could not be fetched".to_string(), |e| e.1.clone())
        };
        let code = if s.offline {
            codes::PACK_OFFLINE
        } else {
            codes::PACK_FETCH
        };
        sink.emit(
            Diagnostic::new(
                code,
                format!("the data-pack index {} is not available: {why}", s.version),
            )
            .with_note("run `folio fetch <doc>.tex` once online, then compile offline"),
        );
    }
    for m in &misses {
        let file = m.files.first().cloned().unwrap_or_default();
        if let Some((_, e, _)) = s.failed.iter().find(|f| f.0.sha256 == m.pack.sha256) {
            let (code, what) = match e {
                PackError::Integrity(_) => (codes::PACK_INTEGRITY, "was rejected"),
                PackError::Fetch(_) | PackError::Cache(_) => {
                    (codes::PACK_FETCH, "could not be fetched")
                }
            };
            sink.emit(Diagnostic::new(
                code,
                format!("data pack `{}` (for `{file}`) {what}: {e}", m.pack.name),
            ));
        } else {
            sink.emit(
                Diagnostic::new(
                    codes::PACK_OFFLINE,
                    format!(
                        "`{file}` is in data pack `{}` ({}), which is not in the cache, and \
                         fetching is off",
                        m.pack.name,
                        size(m.pack.gz_size)
                    ),
                )
                .with_note(
                    "compile without --offline (FOLIO_OFFLINE), or run `folio fetch <doc>.tex` \
                     once online",
                ),
            );
        }
    }
    for x in search.pack_excluded() {
        sink.emit(Diagnostic::new(
            codes::PACK_EXCLUDED,
            format!(
                "`{}` is only in the TeX Live package `{}`, which the data packs leave out: {}",
                x.file, x.package, x.reason
            ),
        ).with_note("install TeX Live (it is searched after the packs), or put the file in a texmf tree named by --data-dir"));
    }
    if let Some(rec) = std::env::var_os("FOLIO_PACKS_RECORD").filter(|r| !r.is_empty()) {
        let mut text = String::new();
        for p in search.packs_used() {
            let _ = writeln!(text, "pack {} {}", p.name, p.sha256);
        }
        let _ = std::fs::write(rec, text);
    }
    None
}

/// The data tree `folio` would use without `--data-dir` (for the subcommands, which
/// find the index shipped beside it).
fn discovered_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    folio_data::discover(None, std::env::var_os("FOLIO_DATA"), exe.as_deref())
        .ok()
        .flatten()
        .map(|f| f.0)
}

#[allow(clippy::cast_precision_loss)] // a size for people
fn size(b: u64) -> String {
    if b == 0 {
        return "0 bytes".into();
    }
    if b >= 1024 * 1024 {
        format!("{:.1} MiB", b as f64 / 1_048_576.0)
    } else {
        format!("{:.0} KiB", (b as f64 / 1024.0).max(1.0))
    }
}

/// Downloads and installs the index of `s.version`.
fn fetch_index(s: &mut Session, client: &folio_packs::net::Client) -> Result<(), (bool, String)> {
    let v = s.version.clone();
    let gz = client
        .get_any(&|m| folio_packs::index_url(m, &v), 64 << 20)
        .map_err(|e| (false, e))?;
    let sig = client
        .get_any(&|m| folio_packs::index_sig_url(m, &v), 1 << 16)
        .map_err(|e| (false, e))?;
    let bytes = folio_packs::gz::decompress(&gz, 512 << 20).map_err(|e| (true, e))?;
    let sig = String::from_utf8(sig).map_err(|e| (true, e.to_string()))?;
    let keys = trust::trusted_keys(&s.pin, std::env::var("FOLIO_PACKS_PUBKEY").ok().as_deref());
    trust::verify_index(&bytes, &v, Some(&sig), &s.pin, &keys).map_err(|e| (true, e.0))?;
    folio_data::packs::Index::parse(bytes.clone()).map_err(|e| (true, e))?;
    let p = s.cache.install_index(&v, &bytes).map_err(|e| (false, e))?;
    let _ = std::fs::write(p.with_extension("fpi.minisig"), sig);
    s.index = p;
    s.from = IndexFrom::Cache;
    Ok(())
}

/// Fetches what the last round found missing.
pub fn fetch_pending() {
    let Ok(mut guard) = SESSION.lock() else {
        return;
    };
    let Some(s) = guard.as_mut() else { return };
    let client = folio_packs::net::Client::new(s.mirrors.clone());
    let t = std::time::Instant::now();
    if s.need_index && s.from == IndexFrom::Missing {
        if !s.quiet {
            eprintln!("note: fetching the data-pack index {}", s.version);
        }
        if let Err(e) = fetch_index(s, &client) {
            s.index_error = Some((e.0, e.1));
        }
    }
    let pending = std::mem::take(&mut s.pending);
    if pending.is_empty() {
        return;
    }
    if !s.quiet {
        let total: u64 = pending.iter().map(|p| p.gz_size).sum();
        let names: Vec<&str> = pending.iter().map(|p| p.name.as_str()).take(6).collect();
        eprintln!(
            "note: fetching {} data pack(s), {}: {}{}",
            pending.len(),
            size(total),
            names.join(", "),
            if pending.len() > 6 { ", ..." } else { "" }
        );
    }
    let results = client.fetch_all(&s.cache, &s.version, &pending, JOBS);
    for (p, r) in pending.into_iter().zip(results) {
        match r {
            Ok(()) => s.fetched.push(p),
            Err(e) => s.failed.push((p, e, String::new())),
        }
    }
    if !s.quiet {
        eprintln!("note: fetched in {:.2} s", t.elapsed().as_secs_f64());
    }
}

/// `folio --version` / `folio doctor`: the pinned index and the pack tier in use.
pub fn print_status(config: Option<&folio_data::PackConfig>) {
    let pin = Pin::builtin();
    println!(
        "data packs: index {} (pinned, sha256 {})",
        pin.index, &pin.sha256
    );
    let Ok(guard) = SESSION.lock() else { return };
    match (config, guard.as_ref()) {
        (Some(c), Some(s)) => {
            let from = match s.from {
                IndexFrom::Explicit => "$FOLIO_PACKS_INDEX",
                IndexFrom::Cache => "cache",
                IndexFrom::Shipped => "shipped with the data tree",
                IndexFrom::Missing => "not yet fetched",
            };
            println!(
                "data packs: index {} ({from}: {}), cache {}, {}",
                s.version,
                s.index.display(),
                c.cache.display(),
                if s.offline {
                    "fetching off".to_string()
                } else {
                    format!("fetching from {}", s.mirrors.join(", "))
                }
            );
        }
        _ => println!(
            "data packs: off (FOLIO_PACKS=never, no cache directory, or no trusted index key yet)"
        ),
    }
}

// ---- folio fetch ---------------------------------------------------------------

const FETCH_USAGE: &str =
    "usage: folio fetch [--lock] <doc>.tex..   compile each document, fetching every \
                           data pack it needs (--lock: record them in ./folio.lock)
       folio fetch --locked                fetch exactly the packs of ./folio.lock";

/// `folio fetch`.
pub fn fetch_cmd(args: impl Iterator<Item = String>) -> u8 {
    let mut docs = Vec::new();
    let (mut write_lock, mut locked) = (false, false);
    let mut pass = Vec::new();
    let mut it = args;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--lock" => write_lock = true,
            "--locked" => locked = true,
            "-h" | "--help" => {
                println!("{FETCH_USAGE}");
                return 0;
            }
            "--data-dir" => {
                pass.push(a.clone());
                pass.extend(it.next());
            }
            s if s.starts_with("--") => pass.push(a.clone()),
            _ => docs.push(PathBuf::from(a)),
        }
    }
    if offline() {
        eprintln!("fatal: `folio fetch` needs the network, but fetching is off (FOLIO_OFFLINE)");
        return 2;
    }
    if locked {
        return fetch_locked(&pass);
    }
    if docs.is_empty() {
        eprintln!("fatal: no document\n{FETCH_USAGE}");
        return 2;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("fatal: {e}");
            return 2;
        }
    };
    let tmp = std::env::temp_dir().join(format!("folio-fetch-{}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        eprintln!("fatal: {}: {e}", tmp.display());
        return 2;
    }
    let mut used: BTreeSet<(String, String)> = BTreeSet::new();
    let mut status = 0;
    for (i, d) in docs.iter().enumerate() {
        let rec = tmp.join(format!("used-{i}"));
        let st = std::process::Command::new(&exe)
            .arg(d)
            .arg("-o")
            .arg(tmp.join(format!("out-{i}.pdf")))
            .arg("--quiet")
            .args(&pass)
            .env("FOLIO_PACKS_RECORD", &rec)
            .status();
        match st {
            Ok(st) if st.code().is_some_and(|c| c <= 1) => {}
            Ok(st) => {
                eprintln!("{}: compile failed ({st})", d.display());
                status = 1;
            }
            Err(e) => {
                eprintln!("fatal: {e}");
                return 2;
            }
        }
        let text = std::fs::read_to_string(&rec).unwrap_or_default();
        let mine: Vec<(String, String)> = Lock::parse(&text).map(|l| l.packs).unwrap_or_default();
        println!("{}: {} data pack(s)", d.display(), mine.len());
        for (n, h) in &mine {
            println!("  {n} {}", &h[..12]);
        }
        used.extend(mine);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if write_lock {
        let Some(s) = start(discovered_bundle().as_deref()) else {
            eprintln!("fatal: data packs are off");
            return 2;
        };
        let hash = std::fs::read(&s.index)
            .map(|b| folio_packs::sha256::sha256_hex(&b))
            .unwrap_or_default();
        let mut l = read_lock().unwrap_or_default();
        l.index = Some((s.version.clone(), hash));
        l.packs.extend(used);
        l.packs.sort();
        l.packs.dedup();
        if let Err(e) = std::fs::write(lock::FILE, l.write()) {
            eprintln!("fatal: {}: {e}", lock::FILE);
            return 2;
        }
        println!(
            "wrote {} ({} packs, index {})",
            lock::FILE,
            l.packs.len(),
            s.version
        );
    }
    status
}

fn fetch_locked(_pass: &[String]) -> u8 {
    let Some(lock) = read_lock() else {
        eprintln!("fatal: no readable ./{}", lock::FILE);
        return 2;
    };
    let Some(mut s) = start(discovered_bundle().as_deref()) else {
        eprintln!("fatal: data packs are off");
        return 2;
    };
    let client = folio_packs::net::Client::new(s.mirrors.clone());
    if s.from == IndexFrom::Missing {
        if let Err(e) = fetch_index(&mut s, &client) {
            eprintln!(
                "error[{}]: index {}: {}",
                if e.0 { "E0805" } else { "W0804" },
                s.version,
                e.1
            );
            return 1;
        }
    }
    let bytes = std::fs::read(&s.index).unwrap_or_default();
    if let Some((v, h)) = &lock.index {
        let got = folio_packs::sha256::sha256_hex(&bytes);
        if *h != got {
            eprintln!(
                "error[E0805]: index {v} hashes to {got}, {} records {h}",
                lock::FILE
            );
            return 1;
        }
    }
    let ix = match folio_data::packs::Index::parse(bytes) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("fatal: {e}");
            return 2;
        }
    };
    let mut packs = Vec::new();
    for (n, h) in &lock.packs {
        let Some(p) = folio_packs::cache::pack_of(&ix, h) else {
            eprintln!(
                "error[E0805]: pack {n} {h} of {} is not in index {}",
                lock::FILE,
                ix.version
            );
            return 1;
        };
        packs.push(p.clone());
    }
    let t = std::time::Instant::now();
    let results = client.fetch_all(&s.cache, &s.version, &packs, JOBS);
    let mut status = 0;
    for (p, r) in packs.iter().zip(results) {
        if let Err(e) = r {
            eprintln!("error: pack {}: {e}", p.name);
            status = 1;
        }
    }
    println!(
        "{} pack(s) of {} in the cache ({:.2} s)",
        packs.len(),
        lock::FILE,
        t.elapsed().as_secs_f64()
    );
    status
}

// ---- folio cache ---------------------------------------------------------------

const CACHE_USAGE: &str = "usage: folio cache list|verify|dir
       folio cache gc [--all]   remove packs that the index in use does not list (--all: every pack)";

/// `folio cache`.
pub fn cache_cmd(mut args: impl Iterator<Item = String>) -> u8 {
    let sub = args.next().unwrap_or_default();
    let rest: Vec<String> = args.collect();
    let Some(s) = start(discovered_bundle().as_deref()) else {
        eprintln!("fatal: data packs are off (FOLIO_PACKS=never, no cache directory, or no trusted index key yet)");
        return 2;
    };
    let ix = folio_data::packs::Index::open(&s.index).ok();
    let name_of = |h: &str| {
        ix.as_ref()
            .and_then(|i| folio_packs::cache::pack_of(i, h))
            .map_or_else(
                || format!("(not in index {})", s.version),
                |p| p.name.clone(),
            )
    };
    match sub.as_str() {
        "dir" => {
            println!("{}", s.cache.root.display());
            0
        }
        "list" => {
            let l = s.cache.list();
            let total: u64 = l.iter().map(|e| e.bytes).sum();
            for e in &l {
                println!(
                    "{}  {:>10}  {}",
                    &e.sha256[..12],
                    size(e.bytes),
                    name_of(&e.sha256)
                );
            }
            println!(
                "{} pack(s), {} in {}",
                l.len(),
                size(total),
                s.cache.packs_dir().display()
            );
            0
        }
        "verify" => {
            let mut bad = 0;
            let l = s.cache.list();
            for e in &l {
                if let Err(why) = s.cache.verify(e) {
                    bad += 1;
                    println!("BAD  {} {}: {why}", e.sha256, name_of(&e.sha256));
                }
            }
            if s.from == IndexFrom::Cache {
                if let Err(e) = verify_file(&s.index, &s.version, &s.pin) {
                    bad += 1;
                    println!("BAD  index {}: {e}", s.index.display());
                }
            }
            println!("{} pack(s) checked, {bad} bad", l.len());
            u8::from(bad > 0)
        }
        "gc" => {
            let all = rest.iter().any(|a| a == "--all");
            let keep_lock: BTreeSet<String> = s
                .lock
                .iter()
                .flat_map(|l| l.packs.iter().map(|p| p.1.clone()))
                .collect();
            let (removed, freed) = s.cache.gc(&|h| {
                !all && (keep_lock.contains(h)
                    || ix.as_ref().is_some_and(|i| i.pack_by_hash(h).is_some()))
            });
            println!("removed {} pack(s), freed {}", removed.len(), size(freed));
            0
        }
        _ => {
            eprintln!("{CACHE_USAGE}");
            2
        }
    }
}
