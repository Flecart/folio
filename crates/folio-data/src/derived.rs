//! The derived-data cache (SPEC §8.1 "Derived-data cache"): indexes that folio computes
//! from large, rarely changing data files (the `ls-R` databases, the font map, the
//! `ToUnicode` glyph list, the hyphenation patterns) are kept on disk between runs, as
//! pdfTeX keeps its patterns in the format file. An entry is the computed bytes and the
//! identity of the file they were computed from (its path, size, modification time and
//! inode); a run uses an entry only when the file still has that identity, and computes
//! the index from the file otherwise. The cache never changes what is computed, only
//! whether it is computed again.
//!
//! The directory is `<cache root>/derived/` (the cache root of the data packs:
//! `$FOLIO_CACHE`, else `$XDG_CACHE_HOME/folio`, else `~/.cache/folio`).
//! `FOLIO_DERIVED_CACHE=off` turns it off. Files under 16 KB are not cached. A failure to read or write the cache is
//! silent: the index is computed as without it.

use std::path::{Path, PathBuf};

/// Files smaller than this are read as fast as an entry would be: not cached.
const MIN_SIZE: u64 = 16 * 1024;

/// The file magic; the second half is the layout version of the entry header.
const MAGIC: &[u8; 8] = b"FOLIOIX1";

/// The cache directory, or `None` when the cache is off or there is no cache root.
fn dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        if var("FOLIO_DERIVED_CACHE").is_some_and(|v| v == "off" || v == "0") {
            return None;
        }
        var("FOLIO_CACHE")
            .map(PathBuf::from)
            .or_else(|| var("XDG_CACHE_HOME").map(|x| PathBuf::from(x).join("folio")))
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".cache/folio")))
            .map(|r| r.join("derived"))
    })
    .clone()
}

/// The identity of a source file: size, modification time and (on Unix) device and
/// inode.
fn identity(src: &Path) -> Option<[u64; 5]> {
    let m = std::fs::metadata(src)
        .ok()
        .filter(|m| m.len() >= MIN_SIZE)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some([
            m.size(),
            m.mtime() as u64,
            m.mtime_nsec() as u64,
            m.dev(),
            m.ino(),
        ])
    }
    #[cfg(not(unix))]
    {
        let t = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some([m.len(), t.as_secs(), u64::from(t.subsec_nanos()), 0, 0])
    }
}

/// FNV-1a, 64 bits: the entry's file name from the kind and the source path.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for &b in *p {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        h = (h ^ 0xff).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn entry_path(dir: &Path, kind: &str, src: &Path) -> PathBuf {
    let h = fnv(&[kind.as_bytes(), src.as_os_str().as_encoded_bytes()]);
    dir.join(format!("{kind}-{h:016x}.bin"))
}

/// The header of an entry: magic, kind, source path and identity.
fn header(kind: &str, src: &Path, id: &[u64; 5]) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(MAGIC);
    w.blob(kind.as_bytes());
    w.blob(src.as_os_str().as_encoded_bytes());
    for v in id {
        w.u64(*v);
    }
    w.0
}

/// An entry's payload: the bytes of the entry file after its header (not copied out).
#[derive(Debug)]
pub struct Payload {
    buf: Vec<u8>,
    start: usize,
}

impl Payload {
    /// The entry's bytes and where the payload starts in them.
    pub fn into_parts(self) -> (Vec<u8>, usize) {
        (self.buf, self.start)
    }
}

impl From<Vec<u8>> for Payload {
    fn from(buf: Vec<u8>) -> Payload {
        Payload { buf, start: 0 }
    }
}

impl std::ops::Deref for Payload {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.buf[self.start..]
    }
}

/// The cached bytes of index `kind` (a name with its format version, e.g. `lsr2`)
/// computed from `src`, if there is an entry and `src` has not changed since.
pub fn load(kind: &str, src: &Path) -> Option<Payload> {
    let dir = dir()?;
    let id = identity(src)?;
    let data = std::fs::read(entry_path(&dir, kind, src)).ok()?;
    let head = header(kind, src, &id);
    let body = data.strip_prefix(head.as_slice())?;
    let mut r = Reader::new(body);
    let n = usize::try_from(r.u64()?).ok()?;
    r.take(n)?;
    if !r.is_empty() {
        return None;
    }
    let start = head.len() + 8;
    Some(Payload { buf: data, start })
}

/// Stores `payload` as index `kind` of `src` (written to a temporary file and renamed,
/// so a concurrent run reads a whole entry or none).
pub fn store(kind: &str, src: &Path, payload: &[u8]) {
    let Some(dir) = dir() else { return };
    let Some(id) = identity(src) else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut data = header(kind, src, &id);
    data.reserve(payload.len() + 8);
    data.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    data.extend_from_slice(payload);
    let path = entry_path(&dir, kind, src);
    let tmp = dir.join(format!(
        ".tmp-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The index `kind` of `src`: the cached one when it decodes, else `build()`, which is
/// then stored.
pub fn get_or_build<T>(
    kind: &str,
    src: &Path,
    decode: impl FnOnce(Payload) -> Option<T>,
    encode: impl FnOnce(&T) -> Vec<u8>,
    build: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if let Some(v) = load(kind, src).and_then(decode) {
        return Some(v);
    }
    let v = build()?;
    if dir().is_some() {
        store(kind, src, &encode(&v));
    }
    Some(v)
}

/// Little-endian encoding of an index.
#[derive(Debug, Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
    /// A length-prefixed byte string.
    pub fn blob(&mut self, b: &[u8]) {
        self.u64(b.len() as u64);
        self.bytes(b);
    }
    pub fn u32s(&mut self, v: &[u32]) {
        self.u64(v.len() as u64);
        self.0.reserve(v.len() * 4);
        for x in v {
            self.u32(*x);
        }
    }
    pub fn u64s(&mut self, v: &[u64]) {
        self.u64(v.len() as u64);
        self.0.reserve(v.len() * 8);
        for x in v {
            self.u64(*x);
        }
    }
}

/// Decoding of a [`Writer`]'s bytes; every read is bounds-checked (`None` past the end).
#[derive(Debug)]
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Reader<'a> {
        Reader(b)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn len(&mut self, unit: usize) -> Option<usize> {
        let n = usize::try_from(self.u64()?).ok()?;
        (n.checked_mul(unit)? <= self.0.len()).then_some(n)
    }
    pub fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.len(1)?;
        self.take(n)
    }
    pub fn u32s(&mut self) -> Option<Vec<u32>> {
        let n = self.len(4)?;
        let b = self.take(n * 4)?;
        Some(
            b.chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        )
    }
    pub fn u64s(&mut self) -> Option<Vec<u64>> {
        let n = self.len(8)?;
        let b = self.take(n * 8)?;
        Some(
            b.chunks_exact(8)
                .map(|c| u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.1: the derived-data cache's encoding round-trips, and a truncated
    // entry decodes to nothing.
    #[test]
    fn s8_1_derived_encoding() {
        let mut w = Writer::default();
        w.u32(7);
        w.blob(b"abc");
        w.u32s(&[1, 2, 3]);
        w.u64s(&[u64::MAX, 0]);
        let b = w.0;
        let mut r = Reader::new(&b);
        assert_eq!(r.u32(), Some(7));
        assert_eq!(r.blob(), Some(&b"abc"[..]));
        assert_eq!(r.u32s(), Some(vec![1, 2, 3]));
        assert_eq!(r.u64s(), Some(vec![u64::MAX, 0]));
        assert!(r.is_empty());
        let mut r = Reader::new(&b[..b.len() - 1]);
        r.u32();
        r.blob();
        r.u32s();
        assert_eq!(r.u64s(), None);
        // a length larger than the input
        let mut r = Reader::new(&[0xff; 8]);
        assert_eq!(r.blob(), None);
    }

    // SPEC §8.1: an entry is used only while its source file keeps its identity.
    #[test]
    fn s8_1_derived_entry_identity() {
        let tmp = std::env::temp_dir().join(format!("folio-derived-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let src = tmp.join("src.txt");
        std::fs::write(&src, b"one").expect("test file");
        assert_eq!(identity(&src), None, "a small file is not cached");
        std::fs::write(&src, vec![b'x'; MIN_SIZE as usize]).expect("test file");
        let id = identity(&src).expect("test file");
        let head = header("k1", &src, &id);
        assert!(head.starts_with(MAGIC));
        std::fs::write(&src, vec![b'y'; MIN_SIZE as usize + 1]).expect("test file");
        let id2 = identity(&src).expect("test file");
        assert_ne!(id, id2, "a size change changes the identity");
        assert_ne!(header("k1", &src, &id2), head);
        assert_ne!(entry_path(&tmp, "k1", &src), entry_path(&tmp, "k2", &src));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
