//! Type 1 fonts (SPEC §8.2), from Adobe's *Type 1 Font Format* specification: the PFB
//! segment layout, `eexec` and charstring encryption (keys 55665 and 4330), the
//! `Subrs` array and `CharStrings` dictionary of the private part, and `seac`
//! accented characters.
//!
//! [`Type1Font::subset`] keeps only the glyphs a document uses (plus `.notdef` and the
//! base and accent glyphs of their `seac` composites), replaces the `Subrs` that no kept
//! glyph calls by a bare `return`, rewrites a built-in `/Encoding` to the used codes, and
//! encrypts the private part again. The result is a `FontFile` with its `Length1`
//! (clear text) and `Length2` (encrypted part); no trailer is written (`Length3 0`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Why a font file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type1Error {
    /// Not a PFB or PFA file.
    NotType1,
    /// No `eexec` section.
    NoEexec,
    /// No `CharStrings` dictionary in the private part.
    NoCharStrings,
    /// A `Subrs` or `CharStrings` entry runs past the end of the data.
    Truncated,
}

impl fmt::Display for Type1Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Type1Error::NotType1 => "not a Type 1 font (PFB or PFA)",
            Type1Error::NoEexec => "no eexec-encrypted section",
            Type1Error::NoCharStrings => "no CharStrings dictionary",
            Type1Error::Truncated => "truncated Subrs or CharStrings entry",
        })
    }
}

impl std::error::Error for Type1Error {}

/// The built-in encoding of a font program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuiltinEncoding {
    /// `StandardEncoding`.
    Standard,
    /// An explicit `dup <code> /<name> put` array.
    Custom(Vec<Option<String>>),
}

impl BuiltinEncoding {
    /// The glyph name of `code`.
    pub fn glyph(&self, code: u8) -> Option<&str> {
        match self {
            BuiltinEncoding::Standard => standard_glyph(code),
            BuiltinEncoding::Custom(v) => v
                .get(usize::from(code))
                .and_then(Option::as_deref)
                .filter(|g| *g != ".notdef"),
        }
    }
}

/// An entry of the `Subrs` array or the `CharStrings` dictionary.
#[derive(Clone, Debug)]
struct Item {
    /// The subr number, or the glyph name.
    key: Key,
    /// The whole entry (`dup 5 23 RD <bytes> NP`) in the private text.
    span: (usize, usize),
    /// The encrypted charstring bytes.
    data: (usize, usize),
    /// The token that introduces the data (`RD` or `-|`).
    rd: (usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Subr(usize),
    Glyph(String),
}

#[derive(Clone, Debug)]
struct Section {
    /// The count after `/Subrs` or `/CharStrings`.
    count: (usize, usize),
    /// The first entry's start (or where entries would start).
    first: usize,
    /// Where the entries end.
    end: usize,
    items: Vec<Item>,
}

/// A parsed Type 1 font program.
#[derive(Clone)]
pub struct Type1Font {
    clear: Vec<u8>,
    /// The decrypted private part, without the four leading random bytes and without
    /// the material after `closefile`.
    private: Vec<u8>,
    /// The `/FontName`.
    pub font_name: String,
    /// The `/FontBBox`.
    pub bbox: [f64; 4],
    /// `/ItalicAngle` (0 when absent).
    pub italic_angle: f64,
    /// The first `/StdVW` value.
    pub std_vw: Option<f64>,
    /// The built-in encoding.
    pub encoding: BuiltinEncoding,
    enc_span: Option<(usize, usize)>,
    len_iv: Option<usize>,
    subrs: Option<Section>,
    charstrings: Section,
}

impl fmt::Debug for Type1Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Type1Font")
            .field("font_name", &self.font_name)
            .field("glyphs", &self.charstrings.items.len())
            .finish_non_exhaustive()
    }
}

/// A font program ready for a `FontFile` stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontProgram {
    /// Clear text followed by the binary encrypted part.
    pub data: Vec<u8>,
    /// `/Length1`: the clear-text length.
    pub length1: usize,
    /// `/Length2`: the encrypted part's length.
    pub length2: usize,
}

const EEXEC_KEY: u16 = 55665;
const CHARSTRING_KEY: u16 = 4330;

fn decrypt(data: &[u8], key: u16) -> Vec<u8> {
    let mut r = key;
    data.iter()
        .map(|&c| {
            let p = c ^ (r >> 8) as u8;
            r = (u16::from(c).wrapping_add(r))
                .wrapping_mul(52845)
                .wrapping_add(22719);
            p
        })
        .collect()
}

fn encrypt(data: &[u8], key: u16) -> Vec<u8> {
    let mut r = key;
    data.iter()
        .map(|&p| {
            let c = p ^ (r >> 8) as u8;
            r = (u16::from(c).wrapping_add(r))
                .wrapping_mul(52845)
                .wrapping_add(22719);
            c
        })
        .collect()
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | 0)
}

fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// The next token at or after `i`: a name (`/x`), a delimiter, or a regular token.
fn token(b: &[u8], mut i: usize) -> Option<(usize, usize)> {
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if i >= b.len() {
        return None;
    }
    let s = i;
    if b[i] == b'/' {
        i += 1;
        while i < b.len() && !is_ws(b[i]) && !is_delim(b[i]) {
            i += 1;
        }
    } else if is_delim(b[i]) {
        i += 1;
    } else {
        while i < b.len() && !is_ws(b[i]) && !is_delim(b[i]) {
            i += 1;
        }
    }
    Some((s, i))
}

fn tok(b: &[u8], t: (usize, usize)) -> &[u8] {
    &b[t.0..t.1]
}

fn int(b: &[u8], t: (usize, usize)) -> Option<usize> {
    std::str::from_utf8(tok(b, t)).ok()?.parse().ok()
}

/// The position just after the token `key` (a whole token) at or after `from`.
fn find_token(b: &[u8], key: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + key.len() <= b.len() {
        // the first byte by a plain scan, then the rest (a font program is large)
        let rel = b[i..].iter().position(|&c| c == key[0])?;
        let s = i + rel;
        if !b[s..].starts_with(key) {
            i = s + 1;
            continue;
        }
        let e = s + key.len();
        let before_ok = s == 0 || is_ws(b[s - 1]) || is_delim(b[s - 1]) || key[0] == b'/';
        let after_ok = e >= b.len() || is_ws(b[e]) || is_delim(b[e]);
        if before_ok && after_ok {
            return Some(e);
        }
        i = s + 1;
    }
    None
}

fn number_after(b: &[u8], key: &[u8]) -> Option<f64> {
    let e = find_token(b, key, 0)?;
    let mut t = token(b, e)?;
    if matches!(tok(b, t), b"[" | b"{") {
        t = token(b, t.1)?;
    }
    std::str::from_utf8(tok(b, t)).ok()?.parse().ok()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn hex_decode(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() / 2);
    let mut hi = None;
    for &c in b {
        if let Some(v) = hex_val(c) {
            match hi.take() {
                Some(h) => out.push((h << 4) | v),
                None => hi = Some(v),
            }
        } else if !is_ws(c) {
            break;
        }
    }
    out
}

/// Splits a PFB or PFA file into its clear text and its (still encrypted) eexec part.
fn split(file: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Type1Error> {
    if file.first() == Some(&0x80) {
        let mut clear = Vec::new();
        let mut enc = Vec::new();
        let mut i = 0;
        let mut seen_binary = false;
        while i + 6 <= file.len() && file[i] == 0x80 {
            let kind = file[i + 1];
            if kind == 3 {
                break;
            }
            let len =
                u32::from_le_bytes([file[i + 2], file[i + 3], file[i + 4], file[i + 5]]) as usize;
            let seg = file.get(i + 6..i + 6 + len).ok_or(Type1Error::Truncated)?;
            match kind {
                1 if !seen_binary => clear.extend_from_slice(seg),
                2 => {
                    seen_binary = true;
                    enc.extend_from_slice(seg);
                }
                _ => {}
            }
            i += 6 + len;
        }
        if enc.is_empty() {
            return Err(Type1Error::NoEexec);
        }
        // an eexec part written as hex inside a binary segment
        if enc.len() >= 4 && enc[..4].iter().all(|&c| hex_val(c).is_some()) {
            enc = hex_decode(&enc);
        }
        return Ok((clear, enc));
    }
    if !file.starts_with(b"%!") {
        return Err(Type1Error::NotType1);
    }
    let e = find_token(file, b"eexec", 0).ok_or(Type1Error::NoEexec)?;
    let mut s = e;
    while s < file.len() && is_ws(file[s]) {
        s += 1;
    }
    let clear = file[..s].to_vec();
    let rest = &file[s..];
    let enc = if rest.len() >= 4 && rest[..4].iter().all(|&c| hex_val(c).is_some()) {
        hex_decode(rest)
    } else {
        rest.to_vec()
    };
    Ok((clear, enc))
}

/// Parses the entries of a `Subrs` array (`dup i n RD <n bytes> NP`) or a
/// `CharStrings` dictionary (`/name n RD <n bytes> ND`) starting at `from`.
fn entries(p: &[u8], from: usize, subrs: bool) -> Result<(Vec<Item>, usize, usize), Type1Error> {
    let mut items = Vec::new();
    let mut i = from;
    let mut first = None;
    loop {
        let Some(t) = token(p, i) else { break };
        let key = if subrs {
            if tok(p, t) != b"dup" {
                break;
            }
            let ti = token(p, t.1).ok_or(Type1Error::Truncated)?;
            let idx = int(p, ti).ok_or(Type1Error::Truncated)?;
            i = ti.1;
            Key::Subr(idx)
        } else {
            let name = tok(p, t);
            if !name.starts_with(b"/") {
                break;
            }
            i = t.1;
            Key::Glyph(String::from_utf8_lossy(&name[1..]).into_owned())
        };
        first.get_or_insert(t.0);
        let tl = token(p, i).ok_or(Type1Error::Truncated)?;
        let len = int(p, tl).ok_or(Type1Error::Truncated)?;
        let rd = token(p, tl.1).ok_or(Type1Error::Truncated)?;
        let ds = rd.1 + 1;
        let de = ds + len;
        if de > p.len() {
            return Err(Type1Error::Truncated);
        }
        // the closing token(s): NP, |, ND, |-, or `noaccess put/def`, `put`, `def`
        let mut end = de;
        if let Some(t2) = token(p, de) {
            let w = tok(p, t2);
            if w == b"noaccess" {
                end = token(p, t2.1).map_or(t2.1, |t3| t3.1);
            } else if matches!(w, b"NP" | b"|" | b"ND" | b"|-" | b"put" | b"def") {
                end = t2.1;
            }
        }
        items.push(Item {
            key,
            span: (t.0, end),
            data: (ds, de),
            rd,
        });
        i = end;
    }
    let end = items.last().map_or(from, |it| it.span.1);
    Ok((items, first.unwrap_or(from), end))
}

/// The section after `/Subrs` or `/CharStrings`.
#[allow(clippy::many_single_char_names)] // token spans
fn section(p: &[u8], key: &[u8], subrs: bool) -> Result<Option<Section>, Type1Error> {
    let Some(e) = find_token(p, key, 0) else {
        return Ok(None);
    };
    let Some(count) = token(p, e) else {
        return Ok(None);
    };
    if int(p, count).is_none() {
        return Ok(None);
    }
    // skip `array` / `dict dup begin`
    let mut i = count.1;
    loop {
        let Some(t) = token(p, i) else { break };
        let w = tok(p, t);
        if matches!(w, b"array" | b"dict" | b"dup" | b"begin") {
            i = t.1;
            if w == b"array" || w == b"begin" {
                break;
            }
        } else {
            break;
        }
    }
    let (items, first, end) = entries(p, i, subrs)?;
    Ok(Some(Section {
        count,
        first,
        end,
        items,
    }))
}

/// Parses the built-in `/Encoding` of the clear text: its value and its span.
#[allow(clippy::many_single_char_names)] // token spans
fn builtin_encoding(clear: &[u8]) -> (BuiltinEncoding, Option<(usize, usize)>) {
    let Some(e) = find_token(clear, b"/Encoding", 0) else {
        return (BuiltinEncoding::Standard, None);
    };
    let start = e - b"/Encoding".len();
    let Some(t) = token(clear, e) else {
        return (BuiltinEncoding::Standard, None);
    };
    if tok(clear, t) == b"StandardEncoding" {
        let end = token(clear, t.1)
            .filter(|d| tok(clear, *d) == b"def")
            .map_or(t.1, |d| d.1);
        return (BuiltinEncoding::Standard, Some((start, end)));
    }
    let mut glyphs: Vec<Option<String>> = vec![None; 256];
    let mut i = t.1;
    let mut end = i;
    while let Some(t) = token(clear, i) {
        let w = tok(clear, t);
        if w == b"dup" {
            let Some(c) = token(clear, t.1) else { break };
            let Some(name) = token(clear, c.1) else { break };
            if let (Some(code), true) = (int(clear, c), tok(clear, name).starts_with(b"/")) {
                if code < 256 {
                    glyphs[code] =
                        Some(String::from_utf8_lossy(&tok(clear, name)[1..]).into_owned());
                }
            }
            i = name.1;
        } else if w == b"def" {
            end = t.1;
            break;
        } else {
            i = t.1;
        }
    }
    (BuiltinEncoding::Custom(glyphs), Some((start, end)))
}

impl Type1Font {
    /// Parses a PFB or PFA file.
    pub fn parse(file: &[u8]) -> Result<Type1Font, Type1Error> {
        let (clear, enc) = split(file)?;
        let mut private = decrypt(&enc, EEXEC_KEY);
        private.drain(..private.len().min(4));
        if let Some(e) = find_token(&private, b"closefile", 0) {
            let mut e = e;
            while e < private.len() && matches!(private[e], b'\r' | b'\n') {
                e += 1;
            }
            private.truncate(e);
        }
        let font_name = find_token(&clear, b"/FontName", 0)
            .and_then(|e| token(&clear, e))
            .map(|t| {
                String::from_utf8_lossy(tok(&clear, t).strip_prefix(b"/").unwrap_or(b""))
                    .into_owned()
            })
            .unwrap_or_default();
        let mut bbox = [0.0; 4];
        if let Some(e) = find_token(&clear, b"/FontBBox", 0) {
            let mut i = e;
            let mut k = 0;
            while let Some(t) = token(&clear, i) {
                i = t.1;
                let w = tok(&clear, t);
                if matches!(w, b"{" | b"[") {
                    continue;
                }
                match std::str::from_utf8(w)
                    .ok()
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    Some(v) if k < 4 => {
                        bbox[k] = v;
                        k += 1;
                    }
                    _ => break,
                }
            }
        }
        let italic_angle = number_after(&clear, b"/ItalicAngle").unwrap_or(0.0);
        let (encoding, enc_span) = builtin_encoding(&clear);
        let std_vw = number_after(&private, b"/StdVW");
        let len_iv = match number_after(&private, b"/lenIV") {
            Some(v) if v < 0.0 => None,
            Some(v) => Some(v as usize),
            None => Some(4),
        };
        let subrs = section(&private, b"/Subrs", true)?;
        let charstrings =
            section(&private, b"/CharStrings", false)?.ok_or(Type1Error::NoCharStrings)?;
        Ok(Type1Font {
            clear,
            private,
            font_name,
            bbox,
            italic_angle,
            std_vw,
            encoding,
            enc_span,
            len_iv,
            subrs,
            charstrings,
        })
    }

    /// The names of the glyphs the font has.
    pub fn glyph_names(&self) -> impl Iterator<Item = &str> {
        self.charstrings.items.iter().filter_map(|i| match &i.key {
            Key::Glyph(g) => Some(g.as_str()),
            Key::Subr(_) => None,
        })
    }

    fn charstring(&self, it: &Item) -> Vec<u8> {
        let plain = decrypt(&self.private[it.data.0..it.data.1], CHARSTRING_KEY);
        match self.len_iv {
            Some(n) => plain.get(n..).unwrap_or_default().to_vec(),
            None => self.private[it.data.0..it.data.1].to_vec(),
        }
    }

    /// The font program with only `glyphs` (and what they need), and the built-in
    /// encoding reduced to `codes` (code → glyph name) when the font's own encoding is
    /// used (`builtin`).
    #[allow(clippy::too_many_lines)] // one pass over the private part
    pub fn subset(
        &self,
        glyphs: &BTreeSet<String>,
        codes: &BTreeMap<u8, String>,
        builtin: bool,
    ) -> FontProgram {
        let by_name: BTreeMap<&str, &Item> = self
            .charstrings
            .items
            .iter()
            .filter_map(|it| match &it.key {
                Key::Glyph(g) => Some((g.as_str(), it)),
                Key::Subr(_) => None,
            })
            .collect();
        let subr_items: BTreeMap<usize, &Item> = self
            .subrs
            .iter()
            .flat_map(|s| &s.items)
            .filter_map(|it| match it.key {
                Key::Subr(n) => Some((n, it)),
                Key::Glyph(_) => None,
            })
            .collect();
        let subr_plain: BTreeMap<usize, Vec<u8>> = subr_items
            .iter()
            .map(|(&n, it)| (n, self.charstring(it)))
            .collect();
        // the glyph closure under seac, and the subrs it calls
        let mut keep: BTreeSet<String> = glyphs.clone();
        keep.insert(".notdef".to_string());
        let mut used_subrs: BTreeSet<usize> = (0..4).collect();
        let mut todo: Vec<String> = keep.iter().cloned().collect();
        let mut done: BTreeSet<String> = BTreeSet::new();
        while let Some(g) = todo.pop() {
            if !done.insert(g.clone()) {
                continue;
            }
            let Some(it) = by_name.get(g.as_str()) else {
                continue;
            };
            let cs = self.charstring(it);
            let mut seac = Vec::new();
            let (mut stack, mut ps) = (Vec::new(), Vec::new());
            analyze(
                &cs,
                &subr_plain,
                &mut used_subrs,
                &mut seac,
                &mut stack,
                &mut ps,
                0,
            );
            for code in seac {
                if let Some(n) = standard_glyph(code) {
                    if keep.insert(n.to_string()) {
                        todo.push(n.to_string());
                    }
                }
            }
        }
        // the private part, rebuilt
        let p = &self.private;
        let mut out: Vec<u8> = Vec::with_capacity(p.len() / 2);
        let cs = &self.charstrings;
        let mut pos = 0;
        if let Some(sub) = &self.subrs {
            if sub.end <= cs.count.0 {
                // the array ends with the last subr a kept glyph calls
                let last = sub
                    .items
                    .iter()
                    .filter_map(|it| match it.key {
                        Key::Subr(n) if used_subrs.contains(&n) => Some(n),
                        _ => None,
                    })
                    .max();
                let count = last.map_or(0, |l| l + 1);
                out.extend_from_slice(&p[pos..sub.count.0]);
                out.extend_from_slice(count.to_string().as_bytes());
                out.extend_from_slice(&p[sub.count.1..sub.first]);
                for it in &sub.items {
                    let Key::Subr(n) = it.key else { continue };
                    if n >= count {
                        continue;
                    }
                    if used_subrs.contains(&n) {
                        out.extend_from_slice(&p[it.span.0..it.span.1]);
                    } else {
                        // a bare `return`, encrypted with the font's lenIV
                        let mut body = vec![0u8; self.len_iv.unwrap_or(0)];
                        body.push(11);
                        let data = if self.len_iv.is_some() {
                            encrypt(&body, CHARSTRING_KEY)
                        } else {
                            body
                        };
                        out.extend_from_slice(format!("dup {n} {} ", data.len()).as_bytes());
                        out.extend_from_slice(&p[it.rd.0..it.rd.1]);
                        out.push(b' ');
                        out.extend_from_slice(&data);
                        out.extend_from_slice(&p[it.data.1..it.span.1]);
                    }
                    out.push(b'\n');
                }
                pos = sub.end;
            }
        }
        let kept: Vec<&Item> = cs
            .items
            .iter()
            .filter(|it| matches!(&it.key, Key::Glyph(g) if keep.contains(g)))
            .collect();
        out.extend_from_slice(&p[pos..cs.count.0]);
        out.extend_from_slice(kept.len().to_string().as_bytes());
        out.extend_from_slice(&p[cs.count.1..cs.first]);
        for it in &kept {
            out.extend_from_slice(&p[it.span.0..it.span.1]);
            out.push(b'\n');
        }
        out.extend_from_slice(&p[cs.end..]);
        // four leading bytes (not hex digits once encrypted), then eexec encryption
        let mut plain = vec![0u8; 4];
        plain.extend_from_slice(&out);
        let enc = encrypt(&plain, EEXEC_KEY);
        // the clear text with the encoding reduced
        let mut clear = Vec::with_capacity(self.clear.len());
        match self.enc_span {
            Some((a, b)) => {
                clear.extend_from_slice(&self.clear[..a]);
                if builtin && matches!(self.encoding, BuiltinEncoding::Custom(_)) {
                    clear.extend_from_slice(
                        b"/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\n",
                    );
                    for (c, g) in codes {
                        clear.extend_from_slice(format!("dup {c} /{g} put\n").as_bytes());
                    }
                    clear.extend_from_slice(b"readonly def");
                } else {
                    clear.extend_from_slice(b"/Encoding StandardEncoding def");
                }
                clear.extend_from_slice(&self.clear[b..]);
            }
            None => clear.extend_from_slice(&self.clear),
        }
        let length1 = clear.len();
        let length2 = enc.len();
        clear.extend_from_slice(&enc);
        FontProgram {
            data: clear,
            length1,
            length2,
        }
    }

    /// The whole font program (`<<` map entries).
    pub fn whole(&self) -> FontProgram {
        let mut plain = vec![0u8; 4];
        plain.extend_from_slice(&self.private);
        let enc = encrypt(&plain, EEXEC_KEY);
        let mut data = self.clear.clone();
        let length1 = data.len();
        let length2 = enc.len();
        data.extend_from_slice(&enc);
        FontProgram {
            data,
            length1,
            length2,
        }
    }
}

/// Interprets a decrypted charstring far enough to find the subrs it calls (directly,
/// through `callsubr`, or through the hint-replacement `callothersubr`/`pop` idiom, also
/// when a subr receives the number on the operand stack it shares with its caller) and
/// the `seac` components (as standard-encoding codes).
fn analyze(
    cs: &[u8],
    subrs: &BTreeMap<usize, Vec<u8>>,
    used: &mut BTreeSet<usize>,
    seac: &mut Vec<u8>,
    stack: &mut Vec<i64>,
    ps: &mut Vec<i64>,
    depth: u32,
) {
    if depth > 10 {
        return;
    }
    let mut i = 0;
    while i < cs.len() {
        let v = cs[i];
        i += 1;
        match v {
            32..=246 => stack.push(i64::from(v) - 139),
            247..=250 => {
                let w = i64::from(*cs.get(i).unwrap_or(&0));
                i += 1;
                stack.push((i64::from(v) - 247) * 256 + w + 108);
            }
            251..=254 => {
                let w = i64::from(*cs.get(i).unwrap_or(&0));
                i += 1;
                stack.push(-(i64::from(v) - 251) * 256 - w - 108);
            }
            255 => {
                let mut b = [0u8; 4];
                for (k, x) in b.iter_mut().enumerate() {
                    *x = *cs.get(i + k).unwrap_or(&0);
                }
                i += 4;
                stack.push(i64::from(i32::from_be_bytes(b)));
            }
            10 => {
                // callsubr
                if let Some(n) = stack.pop() {
                    if let Ok(n) = usize::try_from(n) {
                        used.insert(n);
                        if let Some(s) = subrs.get(&n) {
                            analyze(s, subrs, used, seac, stack, ps, depth + 1);
                        }
                    }
                }
            }
            11 => return,
            12 => {
                let op = *cs.get(i).unwrap_or(&0);
                i += 1;
                match op {
                    6 => {
                        // seac: asb adx ady bchar achar
                        let n = stack.len();
                        if n >= 2 {
                            for x in [stack[n - 2], stack[n - 1]] {
                                if let Ok(c) = u8::try_from(x) {
                                    seac.push(c);
                                }
                            }
                        }
                        stack.clear();
                    }
                    12 => {
                        // div
                        let b = stack.pop().unwrap_or(1);
                        let a = stack.pop().unwrap_or(0);
                        stack.push(if b == 0 { 0 } else { a / b });
                    }
                    16 => {
                        // callothersubr: args n othersubr#
                        let _othersubr = stack.pop();
                        let n = usize::try_from(stack.pop().unwrap_or(0)).unwrap_or(0);
                        let k = stack.len().saturating_sub(n);
                        let args: Vec<i64> = stack.drain(k..).collect();
                        ps.extend(args);
                    }
                    17 => {
                        // pop
                        if let Some(x) = ps.pop() {
                            stack.push(x);
                        }
                    }
                    _ => stack.clear(),
                }
            }
            _ => stack.clear(),
        }
    }
}

/// Adobe's `StandardEncoding` (Type 1 specification; PDF Reference, Annex D).
#[allow(clippy::too_many_lines)] // the table
pub fn standard_glyph(code: u8) -> Option<&'static str> {
    const ASCII: [&str; 95] = [
        "space",
        "exclam",
        "quotedbl",
        "numbersign",
        "dollar",
        "percent",
        "ampersand",
        "quoteright",
        "parenleft",
        "parenright",
        "asterisk",
        "plus",
        "comma",
        "hyphen",
        "period",
        "slash",
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "colon",
        "semicolon",
        "less",
        "equal",
        "greater",
        "question",
        "at",
        "A",
        "B",
        "C",
        "D",
        "E",
        "F",
        "G",
        "H",
        "I",
        "J",
        "K",
        "L",
        "M",
        "N",
        "O",
        "P",
        "Q",
        "R",
        "S",
        "T",
        "U",
        "V",
        "W",
        "X",
        "Y",
        "Z",
        "bracketleft",
        "backslash",
        "bracketright",
        "asciicircum",
        "underscore",
        "quoteleft",
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        "g",
        "h",
        "i",
        "j",
        "k",
        "l",
        "m",
        "n",
        "o",
        "p",
        "q",
        "r",
        "s",
        "t",
        "u",
        "v",
        "w",
        "x",
        "y",
        "z",
        "braceleft",
        "bar",
        "braceright",
        "asciitilde",
    ];
    match code {
        32..=126 => Some(ASCII[usize::from(code - 32)]),
        161 => Some("exclamdown"),
        162 => Some("cent"),
        163 => Some("sterling"),
        164 => Some("fraction"),
        165 => Some("yen"),
        166 => Some("florin"),
        167 => Some("section"),
        168 => Some("currency"),
        169 => Some("quotesingle"),
        170 => Some("quotedblleft"),
        171 => Some("guillemotleft"),
        172 => Some("guilsinglleft"),
        173 => Some("guilsinglright"),
        174 => Some("fi"),
        175 => Some("fl"),
        177 => Some("endash"),
        178 => Some("dagger"),
        179 => Some("daggerdbl"),
        180 => Some("periodcentered"),
        182 => Some("paragraph"),
        183 => Some("bullet"),
        184 => Some("quotesinglbase"),
        185 => Some("quotedblbase"),
        186 => Some("quotedblright"),
        187 => Some("guillemotright"),
        188 => Some("ellipsis"),
        189 => Some("perthousand"),
        191 => Some("questiondown"),
        193 => Some("grave"),
        194 => Some("acute"),
        195 => Some("circumflex"),
        196 => Some("tilde"),
        197 => Some("macron"),
        198 => Some("breve"),
        199 => Some("dotaccent"),
        200 => Some("dieresis"),
        202 => Some("ring"),
        203 => Some("cedilla"),
        205 => Some("hungarumlaut"),
        206 => Some("ogonek"),
        207 => Some("caron"),
        208 => Some("emdash"),
        225 => Some("AE"),
        227 => Some("ordfeminine"),
        232 => Some("Lslash"),
        233 => Some("Oslash"),
        234 => Some("OE"),
        235 => Some("ordmasculine"),
        241 => Some("ae"),
        245 => Some("dotlessi"),
        248 => Some("lslash"),
        249 => Some("oslash"),
        250 => Some("oe"),
        251 => Some("germandbls"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny PFA font: two glyphs, one a seac of the other two.
    fn font() -> Vec<u8> {
        let cs = |body: &[u8]| {
            let mut v = vec![0u8; 4];
            v.extend_from_slice(body);
            encrypt(&v, CHARSTRING_KEY)
        };
        // `A`: 0 500 hsbw endchar; `Aacute`: seac with base A (65), accent acute (194)
        let a = cs(&[139, 248, 136, 13, 14]);
        let seac = cs(&[139, 139, 139, 204, 247, 86, 12, 6]);
        let notdef = cs(&[139, 139, 13, 14]);
        let acute = cs(&[139, 139, 13, 14]);
        let sub0 = cs(&[11]);
        let sub5 = cs(&[11]);
        // subr 4: hint replacement, `1 3 callothersubr pop callsubr return`
        let sub4 = cs(&[140, 142, 12, 16, 12, 17, 10, 11]);
        let sub7 = cs(&[11]);
        // `B`: `7 4 callsubr` passes subr 7 through subr 4
        let b = cs(&[139, 139, 13, 146, 143, 10, 14]);
        let mut p = Vec::new();
        p.extend_from_slice(
            b"dup /Private 8 dict dup begin /lenIV 4 def /StdVW [69] def\n/Subrs 8 array\n",
        );
        for (n, s) in [(0, &sub0), (4, &sub4), (5, &sub5), (7, &sub7)] {
            p.extend_from_slice(format!("dup {n} {} RD ", s.len()).as_bytes());
            p.extend_from_slice(s);
            p.extend_from_slice(b" NP\n");
        }
        p.extend_from_slice(b"ND\n2 index /CharStrings 4 dict dup begin\n");
        for (n, s) in [
            (".notdef", &notdef),
            ("A", &a),
            ("Aacute", &seac),
            ("acute", &acute),
            ("B", &b),
        ] {
            p.extend_from_slice(format!("/{n} {} RD ", s.len()).as_bytes());
            p.extend_from_slice(s);
            p.extend_from_slice(b" ND\n");
        }
        p.extend_from_slice(b"end\nend\nreadonly put\nnoaccess put\ndup /FontName get exch definefont pop\nmark currentfile closefile\n");
        let mut plain = vec![1, 2, 3, 4];
        plain.extend_from_slice(&p);
        let enc = encrypt(&plain, EEXEC_KEY);
        let mut f = b"%!PS-AdobeFont-1.0: Test\n/FontName /Test def\n/FontBBox {-10 -20 900 800} readonly def\n/ItalicAngle -14.04 def\n/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\ndup 65 /A put\ndup 66 /Aacute put\nreadonly def\ncurrentfile eexec\n".to_vec();
        for b in enc {
            f.extend_from_slice(format!("{b:02x}").as_bytes());
        }
        f.extend_from_slice(b"\n0000000000000000\ncleartomark\n");
        f
    }

    // SPEC §8.2: Type 1 parsing.
    #[test]
    #[allow(clippy::float_cmp)] // exact values from the font
    fn s8_2_type1_parse() {
        let t = Type1Font::parse(&font()).expect("parses");
        assert_eq!(t.font_name, "Test");
        assert_eq!(t.bbox, [-10.0, -20.0, 900.0, 800.0]);
        assert!((t.italic_angle + 14.04).abs() < 1e-9);
        assert_eq!(t.std_vw, Some(69.0));
        assert_eq!(t.encoding.glyph(66), Some("Aacute"));
        assert_eq!(t.glyph_names().count(), 5);
    }

    // SPEC §8.2: subsets keep seac components and stay parseable.
    #[test]
    fn s8_2_type1_subset_keeps_seac_parts() {
        let t = Type1Font::parse(&font()).expect("parses");
        let glyphs: BTreeSet<String> = ["Aacute".to_string()].into();
        let codes: BTreeMap<u8, String> = [(66, "Aacute".to_string())].into();
        let prog = t.subset(&glyphs, &codes, true);
        assert_eq!(prog.length1 + prog.length2, prog.data.len());
        // re-read the subset as a PFB-like split
        let mut pfb = vec![0x80, 1];
        pfb.extend_from_slice(&(prog.length1 as u32).to_le_bytes());
        pfb.extend_from_slice(&prog.data[..prog.length1]);
        pfb.extend_from_slice(&[0x80, 2]);
        pfb.extend_from_slice(&(prog.length2 as u32).to_le_bytes());
        pfb.extend_from_slice(&prog.data[prog.length1..]);
        pfb.extend_from_slice(&[0x80, 3]);
        let s = Type1Font::parse(&pfb).expect("subset parses");
        let names: BTreeSet<&str> = s.glyph_names().collect();
        assert_eq!(names, [".notdef", "A", "Aacute", "acute"].into());
        assert_eq!(s.encoding.glyph(66), Some("Aacute"));
        assert_eq!(s.encoding.glyph(65), None);
        // subr 5 is unused: the array ends after subr 0, the last one kept
        let subrs = s.subrs.as_ref().expect("subrs");
        assert_eq!(subrs.items.len(), 1);
        assert_eq!(&s.private[subrs.count.0..subrs.count.1], b"1");
        // a subr number passed through the hint-replacement subr 4 is kept
        let glyphs: BTreeSet<String> = ["B".to_string()].into();
        let prog = t.subset(&glyphs, &BTreeMap::new(), false);
        let mut pfb = vec![0x80, 1];
        pfb.extend_from_slice(&(prog.length1 as u32).to_le_bytes());
        pfb.extend_from_slice(&prog.data[..prog.length1]);
        pfb.extend_from_slice(&[0x80, 2]);
        pfb.extend_from_slice(&(prog.length2 as u32).to_le_bytes());
        pfb.extend_from_slice(&prog.data[prog.length1..]);
        let s = Type1Font::parse(&pfb).expect("subset parses");
        let subrs = s.subrs.as_ref().expect("subrs");
        assert_eq!(&s.private[subrs.count.0..subrs.count.1], b"8");
        let kept: Vec<Key> = subrs.items.iter().map(|i| i.key.clone()).collect();
        assert_eq!(
            kept,
            [Key::Subr(0), Key::Subr(4), Key::Subr(5), Key::Subr(7)]
        );
        // subr 5 became a bare `return`
        let five = &subrs.items[2];
        assert_eq!(s.charstring(five), vec![11]);
    }
}
