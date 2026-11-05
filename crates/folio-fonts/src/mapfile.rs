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
/// The index is an open hash table over the raw bytes (no per-line allocation): a map of
/// 45 000 lines is indexed in a few milliseconds.
#[derive(Debug, Default)]
pub struct MapFile {
    text: Vec<u8>,
    /// (name start, name end = where the rest of the line starts, line end, previous
    /// entry in the bucket); a name may occur more than once (the first line wins)
    entries: Vec<(u32, u32, u32, u32)>,
    table: Vec<u32>,
    mask: u64,
}

const NONE: u32 = u32::MAX;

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

fn hash(s: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl MapFile {
    /// Indexes the bytes of a map file.
    pub fn new(text: impl Into<Vec<u8>>) -> MapFile {
        let text = text.into();
        // about 120 bytes per line in TeX Live's map
        let lines = text.len() / 64 + 16;
        let buckets = (lines * 2).next_power_of_two();
        let mut m = MapFile {
            text,
            entries: Vec::with_capacity(lines),
            table: vec![NONE; buckets],
            mask: buckets as u64 - 1,
        };
        let mut pos = 0;
        let n = m.text.len();
        while pos < n {
            let end = next_newline(&m.text, pos);
            m.index_line(pos, end);
            pos = end + 1;
        }
        m
    }

    fn name_of(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let line = &self.text[start..end];
        let s = line.iter().position(|c| !c.is_ascii_whitespace())?;
        if matches!(line[s], b'%' | b'#' | b'*' | b';') {
            return None;
        }
        let e = line[s..]
            .iter()
            .position(u8::is_ascii_whitespace)
            .map_or(line.len(), |e| s + e);
        Some((start + s, start + e))
    }

    /// The first line for `name` (chains run from the last line inserted back to the
    /// first, so the last match is the earliest line).
    fn find(&self, name: &[u8]) -> Option<usize> {
        let mut cur = self.table[(hash(name) & self.mask) as usize];
        let mut found = None;
        while cur != NONE {
            let (ns, ne, _, prev) = self.entries[cur as usize];
            if &self.text[ns as usize..ne as usize] == name {
                found = Some(cur as usize);
            }
            cur = prev;
        }
        found
    }

    fn index_line(&mut self, start: usize, end: usize) {
        let Some((a, b)) = self.name_of(start, end) else {
            return;
        };
        let slot = (hash(&self.text[a..b]) & self.mask) as usize;
        let idx = self.entries.len() as u32;
        self.entries
            .push((a as u32, b as u32, end as u32, self.table[slot]));
        self.table[slot] = idx;
    }

    /// The entry of `tfm`, if the file has one.
    pub fn get(&self, tfm: &str) -> Option<MapEntry> {
        let i = self.find(tfm.as_bytes())?;
        let (s, _, e, _) = self.entries[i];
        parse_line(&String::from_utf8_lossy(&self.text[s as usize..e as usize]))
    }

    /// Adds the entries of `other` whose TFM names this file does not have
    /// (`\pdfmapfile{+...}`).
    pub fn add(&mut self, other: &MapFile) {
        // other's lines go after ours, so ours win (the first line for a name wins)
        let mut text = std::mem::take(&mut self.text);
        text.push(b'\n');
        text.extend_from_slice(&other.text);
        *self = MapFile::new(text);
    }

    /// The number of TFM names.
    pub fn len(&self) -> usize {
        let mut names: Vec<&[u8]> = self
            .entries
            .iter()
            .map(|&(a, b, _, _)| &self.text[a as usize..b as usize])
            .collect();
        names.sort_unstable();
        names.dedup();
        names.len()
    }

    /// Has the file no entries?
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        m.add(&other);
        assert_eq!(m.get("c").map(|e| e.ps_name), Some("C".into()));
        assert_eq!(m.get("d").map(|e| e.ps_name), Some("D".into()));
        assert_eq!(m.len(), 3);
    }
}
