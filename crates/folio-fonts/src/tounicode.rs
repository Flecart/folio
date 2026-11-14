//! `ToUnicode` `CMap`s (SPEC §8.2): glyph names are mapped to Unicode with the
//! `\pdfglyphtounicode{name}{hex ...}` table of `glyphtounicode.tex` and, for names it
//! does not list, the rules of Adobe's *Glyph List Specification* (a suffix after `.`
//! is dropped, `_` separates ligature components, `uniXXXX...` and `uXXXX[XX]` name
//! code points). The `CMap` is written as Adobe Technical Note #5014 describes it, with
//! `bfrange` runs where codes and code points both increase by one.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The glyph-name table (`glyphtounicode.tex`), as one byte image (little-endian),
/// which is also the form kept in a cache of it (SPEC §8.1 "Derived-data cache"):
///
/// ```text
/// u32 names, u32 × (names + 1) record starts (relative to the records)
/// records sorted by name: u16 name length, the name, its UTF-16 units (u16 each)
/// ```
///
/// A lookup is a binary search; every read is bounds-checked.
#[derive(Clone, Debug, Default)]
pub struct GlyphList {
    img: Vec<u8>,
    /// Where the image starts in `img`.
    base: usize,
    names: usize,
}

fn utf16(cp: u32) -> Option<Vec<u16>> {
    let c = char::from_u32(cp)?;
    let mut b = [0u16; 2];
    Some(c.encode_utf16(&mut b).to_vec())
}

fn rd(b: &[u8], at: usize, n: usize) -> Option<usize> {
    let s = b.get(at..at + n)?;
    Some(s.iter().rev().fold(0, |v, &x| v << 8 | usize::from(x)))
}

impl GlyphList {
    /// Reads the `\pdfglyphtounicode{name}{0041 0042}` lines of `text`.
    pub fn parse(text: &str) -> GlyphList {
        let mut map: BTreeMap<&str, Vec<u16>> = BTreeMap::new();
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix("\\pdfglyphtounicode{") else {
                continue;
            };
            let Some((name, rest)) = rest.split_once('}') else {
                continue;
            };
            let Some(val) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) else {
                continue;
            };
            let mut units = Vec::new();
            for h in val.0.split_whitespace() {
                let Some(u) = u32::from_str_radix(h, 16).ok().and_then(utf16) else {
                    units.clear();
                    break;
                };
                units.extend(u);
            }
            if !units.is_empty() && u16::try_from(name.len()).is_ok() {
                map.entry(name).or_insert(units);
            }
        }
        let mut img = Vec::with_capacity(4 + map.len() * 24);
        img.extend_from_slice(&(map.len() as u32).to_le_bytes());
        let mut records = Vec::new();
        let mut starts = Vec::with_capacity(map.len() + 1);
        for (name, units) in &map {
            starts.push(records.len() as u32);
            records.extend_from_slice(&(name.len() as u16).to_le_bytes());
            records.extend_from_slice(name.as_bytes());
            units
                .iter()
                .for_each(|u| records.extend_from_slice(&u.to_le_bytes()));
        }
        starts.push(records.len() as u32);
        starts
            .iter()
            .for_each(|s| img.extend_from_slice(&s.to_le_bytes()));
        img.extend_from_slice(&records);
        GlyphList {
            img,
            base: 0,
            names: map.len(),
        }
    }

    /// The table's image (for a cache of it).
    pub fn to_bytes(&self) -> Vec<u8> {
        self.img.get(self.base..).unwrap_or_default().to_vec()
    }

    /// The table of the image [`GlyphList::to_bytes`] gave, which starts at `base` in
    /// `img`; `None` if its header does not fit.
    pub fn from_image(img: Vec<u8>, base: usize) -> Option<GlyphList> {
        let names = rd(&img, base, 4)?;
        let records = base + 4 + names.checked_add(1)?.checked_mul(4)?;
        let end = rd(&img, records - 4, 4)?;
        (img.len() == records + end).then_some(GlyphList { img, base, names })
    }

    /// The number of names.
    pub fn len(&self) -> usize {
        self.names
    }

    /// Is the table empty?
    pub fn is_empty(&self) -> bool {
        self.names == 0
    }

    /// The record of name `i`: (name, UTF-16 units as bytes).
    fn record(&self, i: usize) -> Option<(&[u8], &[u8])> {
        let starts = self.base + 4;
        let records = starts + (self.names + 1) * 4;
        let s = records + rd(&self.img, starts + i * 4, 4)?;
        let e = records + rd(&self.img, starts + i * 4 + 4, 4)?;
        let n = rd(&self.img, s, 2)?;
        let name = self.img.get(s + 2..s + 2 + n)?;
        Some((name, self.img.get(s + 2 + n..e)?))
    }

    /// The units of `name` in the table.
    fn get(&self, name: &str) -> Option<Vec<u16>> {
        let (mut lo, mut hi) = (0, self.names);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (n, units) = self.record(mid)?;
            match n.cmp(name.as_bytes()) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    return Some(
                        units
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect(),
                    )
                }
            }
        }
        None
    }

    /// Whether the table has font-specific entries (`tfm:<tfm>/<glyph>`) for TFM `tfm`;
    /// without them [`GlyphList::unicode_in`] is [`GlyphList::unicode`].
    pub fn has_font_entries(&self, tfm: &str) -> bool {
        let prefix = format!("tfm:{tfm}/");
        let (mut lo, mut hi) = (0, self.names);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.record(mid) {
                Some((n, _)) if n < prefix.as_bytes() => lo = mid + 1,
                Some(_) => hi = mid,
                None => return true,
            }
        }
        self.record(lo)
            .is_some_and(|(n, _)| n.starts_with(prefix.as_bytes()))
    }

    /// The UTF-16 text of glyph `name` in the font of TFM `tfm`: pdfTeX's
    /// font-specific `tfm:<tfm>/<glyph>` entries first, then [`GlyphList::unicode`].
    pub fn unicode_in(&self, tfm: &str, name: &str) -> Option<Vec<u16>> {
        if let Some(u) = self.get(&format!("tfm:{tfm}/{name}")) {
            return Some(u);
        }
        self.unicode(name)
    }

    /// The UTF-16 text of glyph `name`, if it has one.
    pub fn unicode(&self, name: &str) -> Option<Vec<u16>> {
        if let Some(u) = self.get(name) {
            return Some(u);
        }
        let base = name.split('.').next().unwrap_or("");
        if base.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for comp in base.split('_') {
            out.extend(self.component(comp)?);
        }
        (!out.is_empty()).then_some(out)
    }

    fn component(&self, c: &str) -> Option<Vec<u16>> {
        if let Some(u) = self.get(c) {
            return Some(u);
        }
        let is_hex = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
        };
        if let Some(h) = c.strip_prefix("uni") {
            if !h.is_empty() && h.len() % 4 == 0 && is_hex(h) {
                let mut out = Vec::new();
                for k in (0..h.len()).step_by(4) {
                    let v = u32::from_str_radix(&h[k..k + 4], 16).ok()?;
                    if (0xD800..0xE000).contains(&v) {
                        return None;
                    }
                    out.extend(utf16(v)?);
                }
                return Some(out);
            }
        }
        if let Some(h) = c.strip_prefix('u') {
            if (4..=6).contains(&h.len()) && is_hex(h) {
                let v = u32::from_str_radix(h, 16).ok()?;
                if (0xD800..0xE000).contains(&v) || v > 0x10_FFFF {
                    return None;
                }
                return utf16(v);
            }
        }
        None
    }
}

fn hex_units(u: &[u16]) -> String {
    u.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:04X}");
        s
    })
}

/// Writes a `ToUnicode` `CMap` named `TeX-<name>-0` for `codes` (one-byte codes).
pub fn cmap(name: &str, codes: &BTreeMap<u8, Vec<u16>>) -> String {
    let mut ranges: Vec<(u8, u8, u16)> = Vec::new();
    let mut chars: Vec<(u8, &[u16])> = Vec::new();
    let items: Vec<(u8, &Vec<u16>)> = codes.iter().map(|(&c, u)| (c, u)).collect();
    let mut i = 0;
    while i < items.len() {
        let (c0, u0) = items[i];
        let mut j = i;
        if u0.len() == 1 {
            while j + 1 < items.len() {
                let (c1, u1) = items[j + 1];
                let (cp, up) = (items[j].0, items[j].1[0]);
                if u1.len() == 1
                    && u16::from(c1) == u16::from(cp) + 1
                    && up < u16::MAX
                    && u1[0] == up + 1
                    && (u1[0] & 0xFF) != 0
                {
                    j += 1;
                } else {
                    break;
                }
            }
        }
        if j > i {
            ranges.push((c0, items[j].0, u0[0]));
        } else {
            chars.push((c0, u0));
        }
        i = j + 1;
    }
    let mut s = String::new();
    let _ = write!(
        s,
        "%!PS-Adobe-3.0 Resource-CMap\n%%DocumentNeededResources: ProcSet (CIDInit)\n\
         %%IncludeResource: ProcSet (CIDInit)\n%%BeginResource: CMap (TeX-{name}-0)\n\
         %%Title: (TeX-{name}-0 TeX {name} 0)\n%%Version: 1.000\n%%EndComments\n\
         /CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo\n<< /Registry (TeX)\n/Ordering ({name})\n/Supplement 0\n>> def\n\
         /CMapName /TeX-{name}-0 def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\n\
         endcodespacerange\n"
    );
    for chunk in ranges.chunks(100) {
        let _ = writeln!(s, "{} beginbfrange", chunk.len());
        for (a, b, u) in chunk {
            let _ = writeln!(s, "<{a:02X}> <{b:02X}> <{u:04X}>");
        }
        s.push_str("endbfrange\n");
    }
    for chunk in chars.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (c, u) in chunk {
            let _ = writeln!(s, "<{c:02X}> <{}>", hex_units(u));
        }
        s.push_str("endbfchar\n");
    }
    s.push_str(
        "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n%%EndResource\n%%EOF\n",
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.2: glyph names to Unicode.
    #[test]
    fn s8_2_glyph_names_to_unicode() {
        let g = GlyphList::parse("\\pdfglyphtounicode{A}{0041}\n\\pdfglyphtounicode{ff}{0066 0066}\n\\pdfglyphtounicode{f}{0066}\n");
        assert_eq!(g.unicode("A"), Some(vec![0x41]));
        assert_eq!(g.unicode("ff"), Some(vec![0x66, 0x66]));
        assert_eq!(g.unicode("A.sc"), Some(vec![0x41]));
        assert_eq!(g.unicode("f_A"), Some(vec![0x66, 0x41]));
        assert_eq!(g.unicode("uni00410042"), Some(vec![0x41, 0x42]));
        assert_eq!(g.unicode("u1F600"), Some(vec![0xD83D, 0xDE00]));
        assert_eq!(g.unicode("uniD800"), None);
        assert_eq!(g.unicode("nothing"), None);
        assert_eq!(g.unicode(".notdef"), None);
        let g = GlyphList::parse("\\pdfglyphtounicode{tfm:pzdr/a20}{2714}\n");
        assert_eq!(g.unicode_in("pzdr", "a20"), Some(vec![0x2714]));
        assert_eq!(g.unicode_in("other", "a20"), None);
        // font-specific entries are known per TFM
        let g = GlyphList::parse(
            "\\pdfglyphtounicode{A}{0041}\n\\pdfglyphtounicode{tfm:pzdr/a20}{2714}\n\\pdfglyphtounicode{z}{007A}\n",
        );
        assert!(g.has_font_entries("pzdr"));
        assert!(!g.has_font_entries("pzd") && !g.has_font_entries("cmr10"));
    }

    // SPEC §8.2: CMap ranges and single characters.
    #[test]
    fn s8_2_cmap_ranges() {
        let codes: BTreeMap<u8, Vec<u16>> = [
            (0x41, vec![0x41]),
            (0x42, vec![0x42]),
            (0x43, vec![0x43]),
            (0x0B, vec![0x66, 0x66]),
            (0x50, vec![0x20AC]),
        ]
        .into();
        let c = cmap("cmr10", &codes);
        assert!(c.contains("1 beginbfrange\n<41> <43> <0041>\nendbfrange"));
        assert!(c.contains("2 beginbfchar\n<0B> <00660066>\n<50> <20AC>\nendbfchar"));
        assert!(c.contains("/CMapName /TeX-cmr10-0 def"));
    }
}
