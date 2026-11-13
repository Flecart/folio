//! `ls-R` filename databases (SPEC §8.1): the documented format is a list of
//! directory headers (`./sub/dir:` or an absolute path, followed by `:`) each followed
//! by the names it contains, separated by blank lines. The first line is a comment.
//!
//! The file is read once, in one pass through a fixed-size read buffer (TeX Live's is
//! 5 MB; it is never held in memory whole). Directory names are interned once, and each
//! entry is one `u64`, the top 40 bits of the hash of its name and the index of its
//! directory, sorted by hash bucket into one byte image (about 11 bytes per entry in
//! all), which is also the form kept in the derived-data cache (`derived.rs`): a
//! cached index is used as read, without decoding. A lookup returns the directories in
//! `ls-R` order. Names are not stored: two names whose
//! hashes agree in 40 bits give each other's directories as candidates, which the
//! caller's check that the file exists (`Tree::db`) filters out. Directories under `doc/`, `source/`,
//! `tex4ht/` and `fonts/source/` are skipped, as kpathsea does: no format searches them.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The low bits of an entry hold its directory index; the high bits the name hash.
const DIR_BITS: u32 = 24;
const DIR_MASK: u64 = (1 << DIR_BITS) - 1;
const HASH_MASK: u64 = !DIR_MASK;

/// The read buffer (grown only for a longer line).
const CHUNK: usize = 64 * 1024;

/// A fast hash of a file name: 8 bytes at a time (multiply-rotate).
pub(crate) fn hash(s: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h: u64 = s.len() as u64;
    let mut chunks = s.chunks_exact(8);
    for c in &mut chunks {
        let mut w = [0u8; 8];
        w.copy_from_slice(c);
        h = (h.rotate_left(5) ^ u64::from_le_bytes(w)).wrapping_mul(K);
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        h = (h.rotate_left(5) ^ tail(rest)).wrapping_mul(K);
    }
    // the high bits are kept: fold the low ones into them
    (h ^ (h >> 29)).wrapping_mul(K)
}

/// The 1 to 7 bytes of `rest` as a word, without a byte-wise copy (whose store a
/// wide load would stall on): two overlapping 4-byte loads, or the first, middle and
/// last byte. With the length, which [`hash`] mixes in first, the word determines the
/// bytes.
fn tail(rest: &[u8]) -> u64 {
    let n = rest.len();
    if n >= 4 {
        let lo = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let hi = u32::from_le_bytes([rest[n - 4], rest[n - 3], rest[n - 2], rest[n - 1]]);
        u64::from(lo) | u64::from(hi) << 32
    } else {
        u64::from(rest[0]) | u64::from(rest[n / 2]) << 8 | u64::from(rest[n - 1]) << 16
    }
}

/// The index of the next `\n` at or after `from` (or `buf.len()`), 8 bytes at a time.
fn next_newline(buf: &[u8], from: usize) -> usize {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const NL: u64 = LO * b'\n' as u64;
    let mut i = from;
    while i + 8 <= buf.len() {
        let mut w = [0u8; 8];
        w.copy_from_slice(&buf[i..i + 8]);
        let x = u64::from_le_bytes(w) ^ NL;
        let z = x.wrapping_sub(LO) & !x & HI;
        if z != 0 {
            return i + (z.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    buf[i..]
        .iter()
        .position(|&c| c == b'\n')
        .map_or(buf.len(), |e| i + e)
}

/// One database.
pub(crate) struct Db {
    /// The directory holding `ls-R`.
    pub root: PathBuf,
    seg: Segment,
}

/// The index of the directories of an `ls-R` file: one byte image, little-endian,
///
/// ```text
/// u32 buckets (a power of two), u32 entries, u32 dirs, u32 dir bytes
/// u32 × (buckets + 1)  bucket b's entries are entries[start[b]..start[b + 1]]
/// u64 × entries        (name hash & HASH_MASK) | directory index; file order per bucket
/// u32 × dirs           directory i ends at dir_ends[i] in the directory bytes
/// the directory paths relative to the root (no leading `./`, no trailing `/`)
/// ```
///
/// Every read is bounds-checked, so a damaged image gives wrong candidates (which the
/// caller's existence check drops), never a panic.
struct Segment {
    img: crate::derived::Payload,
    buckets: usize,
    entries: usize,
    dirs: usize,
}

/// The size of the image's header.
const HEAD: usize = 16;

/// The directories and entries collected by the one pass over an `ls-R` file.
#[derive(Default)]
struct Parts {
    dir_bytes: Vec<u8>,
    dir_ends: Vec<u32>,
    /// `(name hash & HASH_MASK) | directory index`, in file order.
    entries: Vec<u64>,
}

fn rd32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn rd64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The bucket of an entry or key.
fn slot(e: u64, buckets: usize) -> usize {
    (e >> DIR_BITS) as usize & (buckets - 1)
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("root", &self.root)
            .field("dirs", &self.seg.dirs)
            .field("entries", &self.seg.entries)
            .finish_non_exhaustive()
    }
}

/// The state of the one pass over a segment.
struct Builder<'a> {
    root: &'a [u8],
    seg: Parts,
    /// The directory the current names belong to (`None`: skipped).
    cur: Option<u64>,
    /// The next line is the file's first (a comment).
    first: bool,
}

impl Builder<'_> {
    #[inline]
    fn line(&mut self, mut line: &[u8]) {
        if self.first {
            self.first = false;
            if line.starts_with(b"%") {
                return;
            }
        }
        if line.last() == Some(&b'\r') {
            line = &line[..line.len() - 1];
        }
        if line.is_empty() {
            return;
        }
        if line.last() == Some(&b':') && (line.starts_with(b"./") || line.starts_with(b"/")) {
            self.header(&line[..line.len() - 1]);
            return;
        }
        let Some(d) = self.cur else { return };
        if line == b"." || line == b".." || self.seg.entries.len() >= u32::MAX as usize {
            return;
        }
        self.seg.entries.push((hash(line) & HASH_MASK) | d);
    }

    /// A directory header: relative to the root (`./a/b`, `.`) or an absolute path
    /// below the root.
    fn header(&mut self, d: &[u8]) {
        let rel = if let Some(r) = d.strip_prefix(b"./") {
            r
        } else if d == b"." {
            &[]
        } else if let Some(r) = d.strip_prefix(self.root) {
            if !(r.is_empty() || r.starts_with(b"/")) {
                self.cur = None;
                return;
            }
            r.strip_prefix(b"/").unwrap_or(r)
        } else {
            self.cur = None;
            return;
        };
        let mut rel = rel;
        while let Some(r) = rel.strip_suffix(b"/") {
            rel = r;
        }
        let skip = [&b"doc"[..], b"source", b"tex4ht", b"fonts/source"]
            .iter()
            .any(|p| rel.starts_with(p) && matches!(rel.get(p.len()), None | Some(b'/')));
        let index = self.seg.dir_ends.len() as u64;
        if skip || index > DIR_MASK || self.seg.dir_bytes.len() + rel.len() > u32::MAX as usize {
            self.cur = None;
            return;
        }
        self.seg.dir_bytes.extend_from_slice(rel);
        self.seg.dir_ends.push(self.seg.dir_bytes.len() as u32);
        self.cur = Some(index);
    }
}

/// Calls `f` with every line of `r` (without its newline) in one pass through a
/// fixed-size buffer. A read error ends the input.
fn for_each_line(mut r: impl Read, mut f: impl FnMut(&[u8])) {
    let mut buf = vec![0u8; CHUNK];
    // `buf[..have]` holds the start of a line not yet complete
    let mut have = 0;
    loop {
        let n = match r.read(&mut buf[have..]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => 0,
        };
        if n == 0 {
            if have > 0 {
                f(&buf[..have]);
            }
            return;
        }
        have += n;
        let mut start = 0;
        loop {
            let end = next_newline(&buf[..have], start);
            if end == have {
                break;
            }
            f(&buf[start..end]);
            start = end + 1;
        }
        buf.copy_within(start..have, 0);
        have -= start;
        if have == buf.len() {
            // a line longer than the buffer
            buf.resize(buf.len() * 2, 0);
        }
    }
}

impl Segment {
    /// Indexes the lines of `r`, an `ls-R` file of about `size` bytes.
    fn read(root: &Path, r: impl Read, size: usize) -> Segment {
        let mut b = Builder {
            root: root.as_os_str().as_encoded_bytes(),
            seg: Parts {
                // more than enough: pages of the capacity that are never written cost
                // no memory
                entries: Vec::with_capacity(size / 16),
                ..Parts::default()
            },
            cur: None,
            first: true,
        };
        for_each_line(r, |l| b.line(l));
        Segment::from_parts(&b.seg)
    }

    /// The image of `p`: its entries sorted by bucket (stably, so each bucket keeps
    /// file order).
    fn from_parts(p: &Parts) -> Segment {
        let buckets = (p.entries.len() / 2).max(64).next_power_of_two();
        let mut start = vec![0u32; buckets + 1];
        for &e in &p.entries {
            start[slot(e, buckets) + 1] += 1;
        }
        for b in 0..buckets {
            start[b + 1] += start[b];
        }
        let mut sorted = vec![0u64; p.entries.len()];
        let mut fill = start.clone();
        for &e in &p.entries {
            let s = slot(e, buckets);
            sorted[fill[s] as usize] = e;
            fill[s] += 1;
        }
        let mut img = Vec::with_capacity(
            HEAD + start.len() * 4 + sorted.len() * 8 + p.dir_ends.len() * 4 + p.dir_bytes.len(),
        );
        for n in [buckets, sorted.len(), p.dir_ends.len(), p.dir_bytes.len()] {
            img.extend_from_slice(&(n as u32).to_le_bytes());
        }
        start
            .iter()
            .for_each(|x| img.extend_from_slice(&x.to_le_bytes()));
        sorted
            .iter()
            .for_each(|x| img.extend_from_slice(&x.to_le_bytes()));
        p.dir_ends
            .iter()
            .for_each(|x| img.extend_from_slice(&x.to_le_bytes()));
        img.extend_from_slice(&p.dir_bytes);
        Segment::decode(crate::derived::Payload::from(img)).unwrap_or_else(|| Segment {
            img: crate::derived::Payload::from(Vec::new()),
            buckets: 1,
            entries: 0,
            dirs: 0,
        })
    }

    /// The segment as derived-data cache bytes ([`crate::derived`]): its image.
    fn encode(&self) -> Vec<u8> {
        self.img.to_vec()
    }

    /// The segment of an image; `None` if its header does not fit its size.
    fn decode(img: crate::derived::Payload) -> Option<Segment> {
        let n = |i: usize| rd32(&img, 4 * i).map(|v| v as usize);
        let (buckets, entries, dirs, dir_bytes) = (n(0)?, n(1)?, n(2)?, n(3)?);
        let size = HEAD + (buckets + 1) * 4 + entries * 8 + dirs * 4 + dir_bytes;
        (buckets.is_power_of_two() && img.len() == size).then_some(Segment {
            img,
            buckets,
            entries,
            dirs,
        })
    }

    fn entries_at(&self) -> usize {
        HEAD + (self.buckets + 1) * 4
    }

    fn dirs_at(&self) -> usize {
        self.entries_at() + self.entries * 8
    }

    fn dir(&self, i: usize) -> Option<&[u8]> {
        let ends = self.dirs_at();
        let names = ends + self.dirs * 4;
        let start = if i == 0 {
            0
        } else {
            rd32(&self.img, ends + (i - 1) * 4)? as usize
        };
        let end = rd32(&self.img, ends + i * 4)? as usize;
        self.img.get(names + start..names + end)
    }

    /// Appends the directories listing a name of hash `key` to `out`, in file order.
    fn lookup<'a>(&'a self, key: u64, out: &mut Vec<&'a [u8]>) {
        let s = slot(key, self.buckets);
        let (Some(from), Some(to)) = (
            rd32(&self.img, HEAD + s * 4),
            rd32(&self.img, HEAD + s * 4 + 4),
        ) else {
            return;
        };
        let at = self.entries_at();
        for k in from as usize..(to as usize).min(self.entries) {
            let Some(e) = rd64(&self.img, at + k * 8) else {
                return;
            };
            let d = (e & DIR_MASK) as usize;
            if e & HASH_MASK == key && d < self.dirs {
                out.extend(self.dir(d));
            }
        }
    }
}

impl Db {
    /// Reads `<root>/ls-R` (or `ls-r`); `None` if there is none.
    ///
    /// One thread reads it: spawning threads would make every later allocation of the
    /// process slower (the C allocator leaves its single-threaded fast path for good),
    /// which costs a long document more than a parallel index saves.
    pub fn open(root: &Path) -> Option<Db> {
        let (path, f) = [root.join("ls-R"), root.join("ls-r")]
            .into_iter()
            .find_map(|p| std::fs::File::open(&p).ok().map(|f| (p, f)))?;
        let seg =
            crate::derived::get_or_build("lsr2", &path, Segment::decode, Segment::encode, || {
                let size = f.metadata().map_or(0, |m| m.len());
                Some(Segment::read(root, f, usize::try_from(size).unwrap_or(0)))
            })?;
        Some(Db {
            root: root.to_path_buf(),
            seg,
        })
    }

    /// Indexes the text of an `ls-R` file.
    #[cfg(test)]
    pub fn parse(root: &Path, text: &[u8]) -> Db {
        Db {
            root: root.to_path_buf(),
            seg: Segment::read(root, text, text.len()),
        }
    }

    /// The directories (relative to the root, as bytes) that may contain `name`, in
    /// `ls-R` order: every directory that lists it, and rarely one that lists a name
    /// with the same 40-bit hash.
    pub fn lookup(&self, name: &[u8]) -> Vec<&[u8]> {
        let key = hash(name) & HASH_MASK;
        let mut out = Vec::new();
        self.seg.lookup(key, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    // SPEC §8.1: ls-R databases.
    #[test]
    fn s8_1_ls_r_lookup_in_file_order() {
        let text = b"% ls-R -- filename database for kpathsea; do not change this line.\n\
            ./:\nfonts\n\n./fonts/tfm/b:\nx.tfm\ny.tfm\n\n./doc/latex:\nx.tfm\n\n\
            ./fonts/tfm/a:\nx.tfm\n\n/root/fonts/abs:\nx.tfm\n\n/rootless/z:\nx.tfm\n\n\
            ./source/s:\nx.tfm\n\n./fonts/sourcex:\nlast.tfm";
        let db = Db::parse(Path::new("/root"), text);
        let got: Vec<String> = db
            .lookup(b"x.tfm")
            .into_iter()
            .map(|d| String::from_utf8_lossy(d).into_owned())
            .collect();
        assert_eq!(got, ["fonts/tfm/b", "fonts/tfm/a", "fonts/abs"]);
        assert_eq!(db.lookup(b"y.tfm").len(), 1);
        assert!(db.lookup(b"z.tfm").is_empty());
        assert_eq!(db.lookup(b"fonts").first(), Some(&&b""[..]));
        // the last line has no newline; the directory is not `fonts/source`
        assert_eq!(db.lookup(b"last.tfm"), [&b"fonts/sourcex"[..]]);
        let text = b"ab\ncdefghijklmnopq\nr".to_vec();
        assert_eq!(next_newline(&text, 0), 2);
        assert_eq!(next_newline(&text, 3), 18);
        assert_eq!(next_newline(&text, 19), 20);
    }

    // SPEC §8.1: lines split across reads, and a line longer than the read buffer.
    #[test]
    fn s8_1_ls_r_read_in_chunks() {
        let long = "n".repeat(CHUNK + 10);
        let mut text = String::from("% ls-R\n");
        for d in 0..2000 {
            let _ = write!(text, "./fonts/d{d}:\nf{d}.tfm\ncommon.tfm\r\n\n");
        }
        let _ = write!(text, "./long:\n{long}\n");
        let db = Db::parse(Path::new("/r"), text.as_bytes());
        assert_eq!(db.lookup(b"f1234.tfm"), [&b"fonts/d1234"[..]]);
        let common = db.lookup(b"common.tfm");
        assert_eq!(common.len(), 2000);
        assert_eq!(common[0], b"fonts/d0");
        assert_eq!(common[1999], b"fonts/d1999");
        assert_eq!(db.lookup(long.as_bytes()), [&b"long"[..]]);
    }
}
