//! `ls-R` filename databases (SPEC §8.1): the documented format is a list of
//! directory headers (`./sub/dir:` or an absolute path, followed by `:`) each followed
//! by the names it contains, separated by blank lines. The first line is a comment.
//!
//! The file is read once and indexed by name (a hash of the name → a chain of entries
//! in file order), so a lookup returns the directories that contain the name in `ls-R`
//! order. Directories under `doc/`, `source/`, `tex4ht/` and `fonts/source/` are skipped:
//! no format searches them.

use std::path::{Path, PathBuf};

const NONE: u32 = u32::MAX;

/// A fast hash of a file name: 8 bytes at a time (multiply-rotate).
fn hash(s: &[u8]) -> u64 {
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
        let mut w = [0u8; 8];
        w[..rest.len()].copy_from_slice(rest);
        h = (h.rotate_left(5) ^ u64::from_le_bytes(w)).wrapping_mul(K);
    }
    h ^ (h >> 29)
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
    buf: Vec<u8>,
    /// Directory paths relative to `root` (no leading `./`, no trailing `/`).
    dirs: Vec<(u32, u32)>,
    /// (name start, name length, directory index, previous entry in the same bucket)
    entries: Vec<(u32, u16, u32, u32)>,
    /// Open hash table: bucket → last entry inserted (chains run backwards).
    table: Vec<u32>,
    mask: u64,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("root", &self.root)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Db {
    /// Reads `<root>/ls-R` (or `ls-r`); `None` if there is none.
    pub fn open(root: &Path) -> Option<Db> {
        let buf = std::fs::read(root.join("ls-R"))
            .or_else(|_| std::fs::read(root.join("ls-r")))
            .ok()?;
        Some(Db::parse(root, buf))
    }

    /// Indexes the text of an `ls-R` file.
    pub fn parse(root: &Path, buf: Vec<u8>) -> Db {
        let root_s = root.as_os_str().as_encoded_bytes();
        let mut dirs: Vec<(u32, u32)> = Vec::new();
        let mut entries: Vec<(u32, u16, u32, u32)> = Vec::with_capacity(buf.len() / 20);
        let buckets = (buf.len() / 16).max(64).next_power_of_two();
        let mask = buckets as u64 - 1;
        let mut table = vec![NONE; buckets];
        let mut cur: Option<u32> = None;
        let mut pos = 0usize;
        let n = buf.len();
        let mut first = true;
        while pos < n {
            let end = next_newline(&buf, pos);
            let mut line = &buf[pos..end];
            let start = pos;
            pos = end + 1;
            if first {
                first = false;
                if line.starts_with(b"%") {
                    continue;
                }
            }
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            if line.is_empty() {
                continue;
            }
            if line.last() == Some(&b':') && (line.starts_with(b"./") || line.starts_with(b"/")) {
                let d = &line[..line.len() - 1];
                // relative to the root: `./a/b`, `.`, or an absolute path below the root
                let (rel_start, rel_end) = if let Some(r) = d.strip_prefix(b"./") {
                    (start + (d.len() - r.len()), start + d.len())
                } else if d == b"." {
                    (start + 1, start + 1)
                } else if d.starts_with(root_s) {
                    let r = &d[root_s.len()..];
                    let r_trim = r.strip_prefix(b"/").unwrap_or(r);
                    (start + (d.len() - r_trim.len()), start + d.len())
                } else {
                    cur = None;
                    continue;
                };
                let mut rel_end = rel_end;
                while rel_end > rel_start && buf[rel_end - 1] == b'/' {
                    rel_end -= 1;
                }
                let rel = &buf[rel_start..rel_end];
                let skip = [&b"doc"[..], b"source", b"tex4ht", b"fonts/source"]
                    .iter()
                    .any(|p| rel.starts_with(p) && matches!(rel.get(p.len()), None | Some(b'/')));
                if skip {
                    cur = None;
                } else {
                    cur = Some(dirs.len() as u32);
                    dirs.push((rel_start as u32, rel_end as u32));
                }
                continue;
            }
            let Some(d) = cur else { continue };
            if line == b"." || line == b".." || line.len() > usize::from(u16::MAX) {
                continue;
            }
            let slot = (hash(line) & mask) as usize;
            let idx = entries.len() as u32;
            entries.push((start as u32, line.len() as u16, d, table[slot]));
            table[slot] = idx;
        }
        Db {
            root: root.to_path_buf(),
            buf,
            dirs,
            entries,
            table,
            mask,
        }
    }

    /// The directories (relative to the root, as bytes) that contain `name`, in
    /// `ls-R` order.
    #[allow(clippy::many_single_char_names)] // entry fields
    pub fn lookup(&self, name: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        let mut cur = self.table[(hash(name) & self.mask) as usize];
        while cur != NONE {
            let (s, l, d, prev) = self.entries[cur as usize];
            cur = prev;
            if &self.buf[s as usize..s as usize + usize::from(l)] == name {
                let (a, b) = self.dirs[d as usize];
                out.push(&self.buf[a as usize..b as usize]);
            }
        }
        out.reverse();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.1: ls-R databases.
    #[test]
    fn s8_1_ls_r_lookup_in_file_order() {
        let text = b"% ls-R -- filename database for kpathsea; do not change this line.\n\
            ./:\nfonts\n\n./fonts/tfm/b:\nx.tfm\ny.tfm\n\n./doc/latex:\nx.tfm\n\n\
            ./fonts/tfm/a:\nx.tfm\n\n/root/fonts/abs:\nx.tfm\n"
            .to_vec();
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
        let text = b"ab\ncdefghijklmnopq\nr".to_vec();
        assert_eq!(next_newline(&text, 0), 2);
        assert_eq!(next_newline(&text, 3), 18);
        assert_eq!(next_newline(&text, 19), 20);
    }
}
