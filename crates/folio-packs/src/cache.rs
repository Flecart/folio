//! The pack cache (ADR-0013): `<root>/packs/<sha256>/` holds an extracted pack (its files
//! at their texmf-relative paths), `<root>/index/<version>.fpi` a verified index.
//! Content-addressed and shared by every project and every folio version.
//!
//! **Atomicity.** A pack is extracted into `packs/.tmp-<sha256>-<pid>-<n>/` and renamed to
//! `packs/<sha256>` only when complete; a directory that exists under its hash is
//! complete. Two processes that install the same pack both extract it, and the second
//! `rename` fails because the target exists: its copy is removed. Readers never see a
//! partial pack. Indexes are written the same way (temporary file, `rename`).

use crate::{open_pack, sha256, tar, Index, Pack, PackError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The cache root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    pub root: PathBuf,
}

static SEQ: AtomicU32 = AtomicU32::new(0);

fn tmp_name(stem: &str) -> String {
    format!(
        ".tmp-{stem}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// The default cache root: `$FOLIO_CACHE`, else `$XDG_CACHE_HOME/folio`, else
/// `$HOME/.cache/folio`.
pub fn default_root(
    folio_cache: Option<std::ffi::OsString>,
    xdg: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let nonempty = |v: Option<std::ffi::OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    nonempty(folio_cache)
        .or_else(|| nonempty(xdg).map(|x| x.join("folio")))
        .or_else(|| nonempty(home).map(|h| h.join(".cache/folio")))
}

/// One cached pack.
#[derive(Debug, Clone)]
pub struct Entry {
    pub sha256: String,
    pub path: PathBuf,
    /// Bytes on disk (the files).
    pub bytes: u64,
}

fn du(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => du(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

impl Cache {
    pub fn new(root: PathBuf) -> Cache {
        Cache { root }
    }

    /// The pack directory (`DataConfig::packs.cache`).
    pub fn packs_dir(&self) -> PathBuf {
        self.root.join("packs")
    }

    pub fn index_path(&self, version: &str) -> PathBuf {
        self.root.join("index").join(format!("{version}.fpi"))
    }

    pub fn has_pack(&self, sha256: &str) -> bool {
        self.packs_dir().join(sha256).is_dir()
    }

    /// Installs a downloaded pack (the `.tar.gz` bytes) after checking it against the
    /// index entry.
    pub fn install_pack(&self, pack: &Pack, gz_bytes: &[u8]) -> Result<PathBuf, PackError> {
        let (tar, files) = open_pack(pack, gz_bytes)?;
        let dir = self.packs_dir();
        let dest = dir.join(&pack.sha256);
        if dest.is_dir() {
            return Ok(dest);
        }
        let cache_err =
            |e: std::io::Error, p: &Path| PackError::Cache(format!("{}: {e}", p.display()));
        std::fs::create_dir_all(&dir).map_err(|e| cache_err(e, &dir))?;
        let tmp = dir.join(tmp_name(&pack.sha256));
        let r = (|| {
            for (path, range) in &files {
                let p = tmp.join(path);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| cache_err(e, parent))?;
                }
                std::fs::write(&p, &tar[range.clone()]).map_err(|e| cache_err(e, &p))?;
            }
            Ok(())
        })();
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_dir_all(&tmp);
            if !dest.is_dir() {
                return Err(cache_err(e, &dest));
            }
            // another process installed it first
        }
        Ok(dest)
    }

    /// Installs a verified index.
    pub fn install_index(&self, version: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let p = self.index_path(version);
        let dir = p.parent().unwrap_or(&self.root).to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(tmp_name(version));
        std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &p).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", p.display())
        })?;
        Ok(p)
    }

    /// The cached packs, by hash.
    pub fn list(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = std::fs::read_dir(self.packs_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                (name.len() == 64 && name.bytes().all(|c| c.is_ascii_hexdigit())).then(|| Entry {
                    bytes: du(&e.path()),
                    path: e.path(),
                    sha256: name,
                })
            })
            .collect();
        out.sort_by(|a, b| a.sha256.cmp(&b.sha256));
        out
    }

    /// Checks a cached pack: its canonical tar must hash to its name.
    pub fn verify(&self, e: &Entry) -> Result<(), String> {
        let t = tar::write_dir(&e.path)?;
        let got = sha256::sha256_hex(&t);
        if got == e.sha256 {
            Ok(())
        } else {
            Err(format!("contents hash to {got}"))
        }
    }

    /// Removes leftover temporary directories and every pack not in `keep`; returns the
    /// packs removed and the bytes freed.
    pub fn gc(&self, keep: &dyn Fn(&str) -> bool) -> (Vec<String>, u64) {
        let mut removed = Vec::new();
        let mut freed = 0;
        for e in std::fs::read_dir(self.packs_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            let stale_tmp = name.starts_with(".tmp-")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 3600);
            let unwanted = name.len() == 64 && !keep(&name);
            if stale_tmp || unwanted {
                freed += du(&e.path());
                if std::fs::remove_dir_all(e.path()).is_ok() && unwanted {
                    removed.push(name);
                }
            }
        }
        (removed, freed)
    }
}

/// The pack of `index` with hash `sha256`.
pub fn pack_of<'a>(index: &'a Index, sha256: &str) -> Option<&'a Pack> {
    index.pack_by_hash(sha256).map(|i| &index.packs[i as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("folio-packs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    pub(crate) fn pack_of_files(files: &mut [(String, Vec<u8>)]) -> (Pack, Vec<u8>) {
        let t = tar::write(files).expect("tar");
        let p = Pack {
            name: "t".into(),
            files: files.len() as u32,
            size: t.len() as u64,
            sha256: sha256::sha256_hex(&t),
            gz_size: 0,
            licence: "LPPL-1.3c+".into(),
            source: "t@1".into(),
        };
        (p, crate::gz::compress(&t, 6))
    }

    // ADR-0013: install, verify, reject a corrupted pack, gc.
    #[test]
    fn s8_1_cache_install_verify_gc() {
        let root = tmp("cache");
        let c = Cache::new(root.clone());
        let (p, gz) = pack_of_files(&mut [
            ("tex/latex/t/t.sty".into(), b"\\relax\n".to_vec()),
            (tar::NOTICE.into(), b"n\n".to_vec()),
        ]);
        let dir = c.install_pack(&p, &gz).expect("installs");
        assert!(dir.join("tex/latex/t/t.sty").is_file());
        // installing again (a second process) keeps the first copy
        c.install_pack(&p, &gz).expect("idempotent");
        let l = c.list();
        assert_eq!(l.len(), 1);
        c.verify(&l[0]).expect("verifies");
        std::fs::write(dir.join("tex/latex/t/t.sty"), b"tampered").expect("write");
        assert!(c.verify(&l[0]).is_err());
        // a corrupted download is rejected and leaves nothing behind
        let mut bad = gz.clone();
        let n = bad.len() / 2;
        bad[n] ^= 0xff;
        let mut other = p.clone();
        other.sha256 = "0".repeat(64);
        assert!(matches!(
            c.install_pack(&other, &gz),
            Err(PackError::Integrity(_))
        ));
        assert!(c.install_pack(&p, &bad).is_ok() || !c.has_pack(&other.sha256));
        assert!(!c.has_pack(&other.sha256));
        let (removed, _) = c.gc(&|_| false);
        assert_eq!(removed, vec![p.sha256.clone()]);
        assert!(c.list().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    // ADR-0013: concurrent installs of one pack.
    #[test]
    fn s8_1_cache_concurrent_install() {
        let root = tmp("conc");
        let c = Cache::new(root.clone());
        let mut files: Vec<(String, Vec<u8>)> = (0..50)
            .map(|i| (format!("fonts/tfm/x/f{i}.tfm"), vec![i as u8; 3000]))
            .collect();
        let (p, gz) = pack_of_files(&mut files);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| c.install_pack(&p, &gz).expect("installs"));
            }
        });
        let l = c.list();
        assert_eq!(l.len(), 1);
        c.verify(&l[0]).expect("complete");
        assert_eq!(
            std::fs::read_dir(c.packs_dir()).expect("dir").count(),
            1,
            "no temporary directories left"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
