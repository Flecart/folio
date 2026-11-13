//! Font map files (`pdftex.map`; SPEC §8.2), following the line syntax documented in
//! the pdfTeX manual ("Map files"):
//!
//! ```text
//! tfmname [psname] [flags] ["PostScript instructions"] [<encfile] [<fontfile|<<fontfile|<[encfile]]
//! ```
//!
//! Fields are separated by blanks. A field that starts with `"` runs to the next `"`
//! and holds PostScript instructions (`.167 SlantFont`, `1.2 ExtendFont`,
//! `Enc ReEncodeFont`). A field starting with `<` names a file: `<[x` and `<x.enc` are
//! encodings, `<<x` is a font file embedded whole, `<x` a font file that is subset.
//! The first plain field after the TFM name is the PostScript name, a plain numeric
//! field the font flags. Lines starting with `%`, `#`, `*` or `;` are comments.
//!
//! A map file can be large (TeX Live's is 5 MB), so [`MapFile`] indexes the lines by
//! their first field and parses a line only when its font is looked up.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// One parsed map line.
#[derive(Clone, Debug, PartialEq)]
pub struct MapEntry {
    /// The TFM name.
    pub tfm: String,
    /// The PostScript font name (`/BaseFont`); the TFM name when the line has none.
    pub ps_name: String,
    /// Font flags (`/Flags`), when given.
    pub flags: Option<u32>,
    /// `SlantFont` amount.
    pub slant: f64,
    /// `ExtendFont` amount (1 = unchanged).
    pub extend: f64,
    /// The encoding file.
    pub encoding: Option<String>,
    /// The font file.
    pub font_file: Option<String>,
    /// `<<`: embed the font file whole instead of subsetting it.
    pub include_whole: bool,
}

impl MapEntry {
    /// Is the font file a Type 1 font (`.pfb`/`.pfa`, or no extension)?
    pub fn is_type1(&self) -> bool {
        self.font_file.as_deref().is_some_and(|f| {
            std::path::Path::new(f)
                .extension()
                .is_none_or(|e| e.eq_ignore_ascii_case("pfb") || e.eq_ignore_ascii_case("pfa"))
        })
    }
}

/// Parses one map line; `None` for comments, blank and malformed lines.
pub fn parse_line(line: &str) -> Option<MapEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with(['%', '#', '*', ';']) {
        return None;
    }
    let mut fields: Vec<String> = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        if b[i] == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += 1;
            }
            fields.push(line[start..i.min(b.len())].to_string() + "\"");
            i += 1;
        } else if b[i] == b'<' {
            // `<`, `<<` or `<[` and the file name, possibly after blanks
            i += 1;
            if i < b.len() && (b[i] == b'<' || b[i] == b'[') {
                i += 1;
            }
            let marker_end = i;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let name_start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() {
                i += 1;
            }
            fields.push(format!(
                "{}{}",
                &line[start..marker_end],
                &line[name_start..i]
            ));
        } else {
            while i < b.len() && !b[i].is_ascii_whitespace() {
                i += 1;
            }
            fields.push(line[start..i].to_string());
        }
    }
    let mut it = fields.into_iter();
    let tfm = it.next()?;
    let mut e = MapEntry {
        ps_name: String::new(),
        tfm,
        flags: None,
        slant: 0.0,
        extend: 1.0,
        encoding: None,
        font_file: None,
        include_whole: false,
    };
    for f in it {
        if let Some(q) = f.strip_prefix('"') {
            let words: Vec<&str> = q.trim_end_matches('"').split_whitespace().collect();
            for (k, w) in words.iter().enumerate() {
                let num = || k.checked_sub(1).and_then(|j| words[j].parse::<f64>().ok());
                match *w {
                    "SlantFont" => e.slant = num().unwrap_or(0.0),
                    "ExtendFont" => e.extend = num().unwrap_or(1.0),
                    _ => {}
                }
            }
        } else if let Some(n) = f.strip_prefix("<[") {
            e.encoding = Some(n.to_string());
        } else if let Some(n) = f.strip_prefix("<<") {
            e.font_file = Some(n.to_string());
            e.include_whole = true;
        } else if let Some(n) = f.strip_prefix('<') {
            if n.to_ascii_lowercase().ends_with(".enc") {
                e.encoding = Some(n.to_string());
            } else {
                e.font_file = Some(n.to_string());
            }
        } else if e.ps_name.is_empty() && !f.bytes().all(|c| c.is_ascii_digit()) {
            e.ps_name = f;
        } else if let Ok(n) = f.parse::<u32>() {
            e.flags = Some(n);
        }
    }
    if e.ps_name.is_empty() {
        e.ps_name.clone_from(&e.tfm);
    }
    Some(e)
}

/// A map file indexed by TFM name. The first line for a name wins.
///
/// Indexing scans the file once for line starts and hashes each line's first field;
/// nothing else is parsed or kept. A map read with [`MapFile::open`] is not held in
/// memory: its index is about 16 bytes per line (TeX Live's 5 MB map is 0.8 MB of index), and
/// a queried line is read back from the file. [`MapFile::add`] appends another map
/// whose lines come after this one's.
#[derive(Debug, Default)]
pub struct MapFile {
    parts: Vec<Part>,
}

/// One map file of a [`MapFile`].
#[derive(Debug)]
struct Part {
    src: Source,
    index: Index,
}

#[derive(Debug)]
enum Source {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// The read buffer of [`MapFile::open`] (grown only for a longer line).
const CHUNK: usize = 64 * 1024;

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

const HASH_SEED: u32 = 0x811c_9dc5;

fn hash_byte(h: u32, b: u8) -> u32 {
    (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
}

/// FNV-1a.
fn hash(s: &[u8]) -> u32 {
    s.iter().fold(HASH_SEED, |h, &b| hash_byte(h, b))
}

/// The TFM name of a map line (its first field); `None` for comment and blank lines.
fn name_of(line: &[u8]) -> Option<&[u8]> {
    let s = line.iter().position(|c| !c.is_ascii_whitespace())?;
    if matches!(line[s], b'%' | b'#' | b'*' | b';') {
        return None;
    }
    let e = line[s..]
        .iter()
        .position(u8::is_ascii_whitespace)
        .map_or(line.len(), |e| s + e);
    Some(&line[s..e])
}

/// Is `c` ASCII whitespace (`u8::is_ascii_whitespace`: tab, newline, form feed,
/// carriage return, space)?
fn is_blank(c: u8) -> bool {
    c <= b' ' && (1u64 << c) & 0x1_0000_3600 != 0
}

/// The hash of the TFM name of the line starting at `pos` (as [`name_of`]: `None` for
/// comment and blank lines) and the index where the scan stopped: the end of the
/// name, or the line's newline.
fn scan_name(text: &[u8], pos: usize) -> (Option<u32>, usize) {
    let mut i = pos;
    while i < text.len() && text[i] != b'\n' && is_blank(text[i]) {
        i += 1;
    }
    match text.get(i) {
        None | Some(b'\n' | b'%' | b'#' | b'*' | b';') => return (None, i),
        Some(_) => {}
    }
    let mut h = HASH_SEED;
    while i < text.len() && !is_blank(text[i]) {
        h = hash_byte(h, text[i]);
        i += 1;
    }
    (Some(h), i)
}

/// The line starts of a map file by the hash of their TFM name: a hash table in one
/// byte image (little-endian), which is also the form kept in a cache of it (SPEC §8.1
/// "Derived-data cache"):
///
/// ```text
/// u32 buckets (a power of two), u32 entries
/// u32 × (buckets + 1)  bucket b's entries are entries[start[b]..start[b + 1]]
/// u64 × entries        hash(name) << 32 | line start; file order per bucket
/// ```
#[derive(Debug)]
struct Index {
    /// While indexing: `hash(name) << 32 | line start`, in file order.
    lines: Vec<u64>,
    img: Vec<u8>,
    /// Where the image starts in `img`.
    base: usize,
    buckets: usize,
    entries: usize,
}

fn rd32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl Index {
    /// An index for a file of about `size` bytes.
    fn new(size: usize) -> Index {
        // about 120 bytes per line in TeX Live's map
        Index {
            lines: Vec::with_capacity(size / 100 + 16),
            img: Vec::new(),
            base: 0,
            buckets: 0,
            entries: 0,
        }
    }

    /// Indexes the lines of `text`, which start at file offset `base`. The name is
    /// hashed as it is scanned, and the rest of the line is only searched for its end.
    fn lines(&mut self, text: &[u8], base: u64) {
        let mut pos = 0;
        while pos < text.len() {
            let (h, stop) = scan_name(text, pos);
            let end = if text.get(stop) == Some(&b'\n') {
                stop
            } else {
                next_newline(text, stop)
            };
            if let Some(h) = h {
                let start = base + pos as u64;
                if u32::try_from(start).is_ok() && self.lines.len() < u32::MAX as usize {
                    self.lines.push(u64::from(h) << 32 | start);
                }
            }
            pos = end + 1;
        }
    }

    /// The image of the lines indexed: sorted by bucket, stably.
    fn finish(self) -> Index {
        let lines = self.lines;
        let buckets = lines.len().max(16).next_power_of_two();
        let slot = |e: u64| (e >> 32) as usize & (buckets - 1);
        let mut start = vec![0u32; buckets + 1];
        for &e in &lines {
            start[slot(e) + 1] += 1;
        }
        for b in 0..buckets {
            start[b + 1] += start[b];
        }
        let mut sorted = vec![0u64; lines.len()];
        let mut fill = start.clone();
        for &e in &lines {
            let s = slot(e);
            sorted[fill[s] as usize] = e;
            fill[s] += 1;
        }
        let mut img = Vec::with_capacity(8 + start.len() * 4 + sorted.len() * 8);
        img.extend_from_slice(&(buckets as u32).to_le_bytes());
        img.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
        start
            .iter()
            .for_each(|x| img.extend_from_slice(&x.to_le_bytes()));
        sorted
            .iter()
            .for_each(|x| img.extend_from_slice(&x.to_le_bytes()));
        Index::from_image(img, 0).unwrap_or_else(|| Index::new(0))
    }

    /// The index of an image that starts at `base` in `img`; `None` if its header does
    /// not fit its size.
    fn from_image(img: Vec<u8>, base: usize) -> Option<Index> {
        let buckets = rd32(&img, base)? as usize;
        let entries = rd32(&img, base + 4)? as usize;
        let size = 8 + (buckets + 1) * 4 + entries * 8;
        (buckets.is_power_of_two() && img.len() == base + size).then_some(Index {
            lines: Vec::new(),
            img,
            base,
            buckets,
            entries,
        })
    }

    /// The starts of the lines whose name hashes to `hash(name)`, in file order.
    fn candidates(&self, name: &[u8]) -> Vec<usize> {
        let h = hash(name);
        let mut out = Vec::new();
        if self.buckets == 0 {
            return out;
        }
        let at = self.base + 8 + (h as usize & (self.buckets - 1)) * 4;
        let (Some(from), Some(to)) = (rd32(&self.img, at), rd32(&self.img, at + 4)) else {
            return out;
        };
        let entries = self.base + 8 + (self.buckets + 1) * 4;
        for k in from as usize..(to as usize).min(self.entries) {
            let Some(e) = self
                .img
                .get(entries + k * 8..entries + k * 8 + 8)
                .and_then(|b| b.try_into().ok())
                .map(u64::from_le_bytes)
            else {
                break;
            };
            if (e >> 32) as u32 == h {
                out.push((e & 0xffff_ffff) as usize);
            }
        }
        out
    }
}

impl Part {
    /// The line starting at `start`, without its newline.
    fn line(&self, start: usize) -> Option<std::borrow::Cow<'_, [u8]>> {
        match &self.src {
            Source::Bytes(b) => {
                let rest = b.get(start..)?;
                Some(rest[..next_newline(rest, 0)].into())
            }
            Source::File(p) => {
                let mut f = std::fs::File::open(p).ok()?;
                f.seek(SeekFrom::Start(start as u64)).ok()?;
                let mut out = Vec::new();
                let mut buf = [0u8; 512];
                loop {
                    let n = f.read(&mut buf).ok()?;
                    let chunk = &buf[..n];
                    let end = next_newline(chunk, 0);
                    out.extend_from_slice(&chunk[..end]);
                    if n == 0 || end < n {
                        return Some(out.into());
                    }
                }
            }
        }
    }

    /// The first line whose TFM name is `name`.
    fn find(&self, name: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.index
            .candidates(name)
            .into_iter()
            .filter_map(|start| self.line(start))
            .find(|l| name_of(l) == Some(name))
    }

    /// Every TFM name of the part.
    fn names(&self) -> Vec<Vec<u8>> {
        let text = match &self.src {
            Source::Bytes(b) => std::borrow::Cow::Borrowed(b),
            Source::File(p) => std::borrow::Cow::Owned(std::fs::read(p).unwrap_or_default()),
        };
        text.split(|&c| c == b'\n')
            .filter_map(name_of)
            .map(<[u8]>::to_vec)
            .collect()
    }
}

/// Indexes the lines of `r` (about `size` bytes, starting at file offset `base`) in one
/// pass through a fixed-size buffer.
fn index_reader(mut r: impl Read, mut base: u64, size: usize) -> std::io::Result<Index> {
    let mut index = Index::new(size);
    let mut buf = vec![0u8; CHUNK];
    let mut have = 0;
    loop {
        let n = match r.read(&mut buf[have..]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            index.lines(&buf[..have], base);
            return Ok(index);
        }
        have += n;
        // the complete lines; `base` is the file offset of `buf[0]`
        let done = buf[..have]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |i| i + 1);
        index.lines(&buf[..done], base);
        buf.copy_within(done..have, 0);
        have -= done;
        base += done as u64;
        if have == buf.len() {
            buf.resize(buf.len() * 2, 0);
        }
    }
}

impl MapFile {
    /// Indexes the bytes of a map file.
    pub fn new(text: impl Into<Vec<u8>>) -> MapFile {
        let text = text.into();
        let mut index = Index::new(text.len());
        index.lines(&text, 0);
        MapFile {
            parts: vec![Part {
                index: index.finish(),
                src: Source::Bytes(text),
            }],
        }
    }

    /// Indexes the map file at `path` in one pass through a fixed-size buffer; its
    /// lines are read back from the file when they are looked up.
    pub fn open(path: &Path) -> std::io::Result<MapFile> {
        let f = std::fs::File::open(path)?;
        let size = f.metadata().map_or(0, |m| m.len());
        let index = index_reader(f, 0, usize::try_from(size).unwrap_or(0))?;
        Ok(MapFile {
            parts: vec![Part {
                index: index.finish(),
                src: Source::File(path.to_path_buf()),
            }],
        })
    }

    /// The index of a map read with [`MapFile::open`], as bytes for a cache of it
    /// (SPEC §8.1 "Derived-data cache"); `None` for any other map.
    pub fn index_bytes(&self) -> Option<Vec<u8>> {
        let [Part {
            src: Source::File(_),
            index,
        }] = self.parts.as_slice()
        else {
            return None;
        };
        index.img.get(index.base..).map(<[u8]>::to_vec)
    }

    /// The map file at `path` with the index [`MapFile::index_bytes`] gave for it,
    /// which starts at `base` in `img`; `None` if it is not an index.
    pub fn from_index_bytes(path: &Path, img: Vec<u8>, base: usize) -> Option<MapFile> {
        Some(MapFile {
            parts: vec![Part {
                index: Index::from_image(img, base)?,
                src: Source::File(path.to_path_buf()),
            }],
        })
    }

    /// The entry of `tfm`, if the file has one.
    pub fn get(&self, tfm: &str) -> Option<MapEntry> {
        let line = self.parts.iter().find_map(|p| p.find(tfm.as_bytes()))?;
        parse_line(&String::from_utf8_lossy(&line))
    }

    /// Adds the entries of `other` whose TFM names this file does not have
    /// (`\pdfmapfile{+...}`): its lines go after ours, so ours win.
    pub fn add(&mut self, other: MapFile) {
        self.parts.extend(other.parts);
    }

    /// The number of TFM names.
    pub fn len(&self) -> usize {
        let mut names: Vec<Vec<u8>> = self.parts.iter().flat_map(Part::names).collect();
        names.sort_unstable();
        names.dedup();
        names.len()
    }

    /// Has the file no entries?
    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(|p| p.index.entries == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    // SPEC §8.2: the map line syntax.
    #[test]
    fn s8_2_map_lines() {
        let e = parse_line(
            r#"ptmr8r NimbusRomNo9L-Regu " TeXBase1Encoding ReEncodeFont " <8r.enc <utmr8a.pfb"#,
        )
        .expect("entry");
        assert_eq!(e.tfm, "ptmr8r");
        assert_eq!(e.ps_name, "NimbusRomNo9L-Regu");
        assert_eq!(e.encoding.as_deref(), Some("8r.enc"));
        assert_eq!(e.font_file.as_deref(), Some("utmr8a.pfb"));
        assert!(!e.include_whole && e.is_type1());
        let e = parse_line(r#"pbkdo8r URWBookmanL-DemiBold " .167 SlantFont TeXBase1Encoding ReEncodeFont " <8r.enc <ubkd8a.pfb"#)
            .expect("entry");
        assert!((e.slant - 0.167).abs() < 1e-9);
        let e = parse_line(r#"x X 4 " 1.2 ExtendFont " <[ a.map.enc << y.pfb"#).expect("entry");
        assert_eq!(e.flags, Some(4));
        assert!((e.extend - 1.2).abs() < 1e-9);
        assert_eq!(e.encoding.as_deref(), Some("a.map.enc"));
        assert_eq!(e.font_file.as_deref(), Some("y.pfb"));
        assert!(e.include_whole);
        let e = parse_line("cmr10 CMR10 <cmr10.pfb").expect("entry");
        assert_eq!(
            (e.encoding, e.font_file.as_deref()),
            (None, Some("cmr10.pfb"))
        );
        assert_eq!(parse_line("% comment"), None);
        let e = parse_line("bare").expect("entry");
        assert_eq!((e.ps_name.as_str(), e.font_file), ("bare", None));
    }

    // SPEC §8.2: first entry wins; `+` adds missing entries.
    #[test]
    fn s8_2_map_file_index() {
        let mut m = MapFile::new("a A <a.pfb\n% c\na B <b.pfb\nc C <c.pfb\n");
        assert_eq!(m.get("a").map(|e| e.ps_name), Some("A".into()));
        let other = MapFile::new("c X <x.pfb\nd D <d.pfb");
        m.add(other);
        assert_eq!(m.get("c").map(|e| e.ps_name), Some("C".into()));
        assert_eq!(m.get("d").map(|e| e.ps_name), Some("D".into()));
        assert_eq!(m.len(), 3);
    }

    // SPEC §8.2: the indexing scan finds the same names as the parser.
    #[test]
    fn s8_2_map_name_scan() {
        for c in 0..=255u8 {
            assert_eq!(is_blank(c), c.is_ascii_whitespace(), "{c}");
        }
        for line in [
            "a b",
            "  \tname\r",
            "% c",
            "",
            " ",
            "x",
            "\u{c}y z",
            ";s",
            "q\"r",
        ] {
            let text = format!("{line}\nnext");
            let (h, stop) = scan_name(text.as_bytes(), 0);
            assert_eq!(h, name_of(line.as_bytes()).map(hash), "{line:?}");
            assert!(stop <= line.len());
        }
    }

    // SPEC §8.2: a map read from a file is indexed in one pass through a small buffer
    // (lines split across reads, CRLF, no final newline) and read back on demand.
    #[test]
    fn s8_2_map_file_from_disk() {
        let mut text = String::from("% header\r\n");
        for i in 0..5000 {
            let _ = write!(text, "f{i} F{i} <f{i}.pfb\r\n");
        }
        text.push_str("f7 Second <s.pfb\n  last Last <last.pfb");
        let p = std::env::temp_dir().join(format!("folio-map-{}.map", std::process::id()));
        std::fs::write(&p, &text).expect("temp file");
        let m = MapFile::open(&p).expect("readable");
        assert_eq!(m.get("f7").map(|e| e.ps_name), Some("F7".into()));
        assert_eq!(
            m.get("f4999").map(|e| e.font_file),
            Some(Some("f4999.pfb".into()))
        );
        assert_eq!(m.get("last").map(|e| e.ps_name), Some("Last".into()));
        assert_eq!(m.get("f"), None);
        assert_eq!(m.len(), 5001);
        let mut first = MapFile::new("f7 Mine <m.pfb\n");
        first.add(m);
        assert_eq!(first.get("f7").map(|e| e.ps_name), Some("Mine".into()));
        assert_eq!(first.get("f8").map(|e| e.ps_name), Some("F8".into()));
        let _ = std::fs::remove_file(&p);
    }
}
