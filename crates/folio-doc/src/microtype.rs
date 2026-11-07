//! microtype's protrusion and expansion for pdfTeX (SPEC §6.2): the package options,
//! the `\SetProtrusion` lists of `microtype.cfg` and `mt-<family>.cfg` (read from the
//! TeX installation), and the per-font codes they give (`folio_layout::microtype`).
//!
//! Follows microtype.sty / microtype-pdftex.def v3.1 (TL2023): list lookup
//! (`\MT@get@listname`, `\MT@try@order`), codes relative to the character width
//! (`\MT@scale@to@em`), `\DeclareCharacterInheritance` for T1, the default sets
//! `alltext` (protrusion) and `alltext-nott` (expansion), `stretch = shrink = 20`,
//! `step = 1`, all characters expanded alike (`selected = false`).

use folio_layout::microtype::FontMt;
use folio_layout::{FileKind, FileResolver, Font};
use std::collections::BTreeMap;

/// The microtype options that matter for pdfTeX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MtOptions {
    /// `protrusion` (default `true`).
    pub protrusion: bool,
    /// `expansion` (default `true`).
    pub expansion: bool,
    /// `stretch` limit (default 20).
    pub stretch: i32,
    /// `shrink` limit (default: the stretch).
    pub shrink: i32,
    /// `step` (default 1).
    pub step: i32,
}

impl MtOptions {
    /// The options of `\usepackage[opts]{microtype}`.
    pub fn from_options(opts: &[String]) -> MtOptions {
        let mut o = MtOptions {
            protrusion: true,
            expansion: true,
            stretch: 20,
            shrink: -1,
            step: 1,
        };
        let on = |v: &str| !matches!(v.trim(), "false" | "off" | "0");
        for opt in opts {
            let (k, v) = opt.split_once('=').unwrap_or((opt.as_str(), "true"));
            match k.trim() {
                "draft" if on(v) => {
                    o.protrusion = false;
                    o.expansion = false;
                }
                "protrusion" => o.protrusion = on(v),
                "expansion" => o.expansion = on(v),
                "stretch" => o.stretch = v.trim().parse().unwrap_or(20),
                "shrink" => o.shrink = v.trim().parse().unwrap_or(-1),
                "step" => o.step = v.trim().parse().unwrap_or(1).max(1),
                _ => {}
            }
        }
        if o.shrink < 0 {
            o.shrink = o.stretch;
        }
        o
    }
}

/// One `\SetProtrusion` list.
#[derive(Clone, Debug, Default)]
struct List {
    load: Option<String>,
    factor: i32,
    encoding: Vec<String>,
    family: Vec<String>,
    series: Vec<String>,
    shape: Vec<String>,
    /// (character key, left, right).
    codes: Vec<(String, Option<i32>, Option<i32>)>,
}

/// The protrusion lists read so far, by name, and the files read.
#[derive(Debug, Default)]
pub struct MtConfig {
    lists: BTreeMap<String, List>,
    order: Vec<String>,
    read: Vec<String>,
    /// `\DeclareMicrotypeAlias{family}{alias}`.
    aliases: BTreeMap<String, String>,
    /// `\DeclareMicrotypeVariants`: suffixes stripped to find a family's base name.
    variants: Vec<String>,
    /// Where `microtype.cfg` was found: the per-family `mt-<family>.cfg` files are
    /// microtype's own and are looked up beside it (SPEC §8.1).
    main: Option<std::path::PathBuf>,
}

impl MtConfig {
    /// Reads a configuration file once; `false` if it does not exist.
    fn read_file(&mut self, resolver: &dyn FileResolver, file: &str) -> bool {
        if self.read.iter().any(|f| f == file) {
            return true;
        }
        let found = match &self.main {
            Some(main) if file != "microtype.cfg" => {
                resolver.find_beside(file, FileKind::Tex, main)
            }
            _ => resolver.find(file, FileKind::Tex),
        };
        let Some(p) = found else {
            return false;
        };
        self.read.push(file.to_string());
        if file == "microtype.cfg" {
            self.main = Some(p.clone());
        }
        let Ok(bytes) = resolver.read(&p) else {
            return true;
        };
        let text = String::from_utf8_lossy(&bytes);
        let text: String = text
            .lines()
            .map(strip_comment)
            .collect::<Vec<_>>()
            .join("\n");
        self.read_declarations(&text);
        let mut rest = text.as_str();
        while let Some(i) = rest.find("\\SetProtrusion") {
            rest = &rest[i + "\\SetProtrusion".len()..];
            let mut list = List {
                factor: 1000,
                ..List::default()
            };
            let mut name = String::new();
            let t = rest.trim_start();
            let t = if let Some(b) = t.strip_prefix('[') {
                let end = b.find(']').unwrap_or(b.len());
                for (k, v) in kv(&b[..end]) {
                    match k.as_str() {
                        "name" => name = v,
                        "load" => list.load = Some(v),
                        "factor" => list.factor = v.parse().unwrap_or(1000),
                        _ => {}
                    }
                }
                &b[(end + 1).min(b.len())..]
            } else {
                t
            };
            let Some((ctx, after)) = group(t) else { break };
            let Some((body, after)) = group(after) else {
                break;
            };
            for (k, v) in kv(ctx) {
                let vals: Vec<String> = split_top(&unbrace(&v))
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                match k.as_str() {
                    "encoding" => list.encoding = vals,
                    "family" => list.family = vals,
                    "series" => list.series = vals,
                    "shape" => list.shape = vals,
                    _ => {}
                }
            }
            for item in split_top(body) {
                let Some((key, val)) = item.split_once('=') else {
                    continue;
                };
                let key = unbrace(key.trim());
                let val = unbrace(val.trim());
                let mut lr = val.splitn(2, ',');
                let num = |s: Option<&str>| s.and_then(|x| x.trim().parse::<i32>().ok());
                let l = num(lr.next());
                let r = num(lr.next());
                list.codes.push((key, l, r));
            }
            if name.is_empty() {
                name = format!("@anon{}", self.order.len());
            }
            if !self.lists.contains_key(&name) {
                self.order.push(name.clone());
            }
            self.lists.insert(name, list);
            rest = after;
        }
        true
    }

    /// `\DeclareMicrotypeAlias{family}{alias}` and `\DeclareMicrotypeVariants[*]{..}`.
    fn read_declarations(&mut self, text: &str) {
        let mut rest = text;
        while let Some(i) = rest.find("\\DeclareMicrotype") {
            rest = &rest[i + "\\DeclareMicrotype".len()..];
            if let Some(r) = rest.strip_prefix("Alias") {
                let Some((fam, r)) = group(r) else { continue };
                let Some((alias, r)) = group(r) else { continue };
                self.aliases
                    .insert(fam.trim().to_string(), alias.trim().to_string());
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Variants") {
                let (star, r) = match r.trim_start().strip_prefix('*') {
                    Some(r) => (true, r),
                    None => (false, r),
                };
                let Some((list, r)) = group(r) else { continue };
                if !star {
                    self.variants.clear();
                }
                self.variants.extend(
                    split_top(list)
                        .into_iter()
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty()),
                );
                rest = r;
            }
        }
    }

    /// `\MT@find@file`: `mt-<family>.cfg`, else the file of the family's base name
    /// (`\MT@get@basefamily`: the shortest prefix whose remainder is a variant suffix,
    /// `LinuxLibertineT-TLF` → `LinuxLibertineT`, `ptmx` → `ptm`).
    fn find_file(&mut self, resolver: &dyn FileResolver, fam: &str) {
        if self.read_file(resolver, &format!("mt-{fam}.cfg")) {
            return;
        }
        if fam.chars().count() <= 3 {
            return;
        }
        let base = fam
            .char_indices()
            .skip(1)
            .find(|&(i, _)| self.variants.iter().any(|v| v == &fam[i..]))
            .map_or(fam, |(i, _)| &fam[..i]);
        if base != fam {
            self.read_file(resolver, &format!("mt-{base}.cfg"));
        }
    }

    /// The protrusion list for a font: `\MT@get@listname` (family, series, shape bits
    /// from 111 down to 000; sizes are not distinguished).
    fn find(&self, enc: &str, fam: &str, series: &str, shape: &str) -> Option<&List> {
        let has = |v: &[String], x: &str| v.iter().any(|s| s == x);
        let alias = self.aliases.get(fam).map(String::as_str);
        // with the family bit, the family's own key, then its alias's
        let fams: Vec<&str> = std::iter::once(fam).chain(alias).collect();
        for bits in (0..8u8).rev() {
            let (bf, bs, bh) = (bits & 4 != 0, bits & 2 != 0, bits & 1 != 0);
            for &fam in if bf { &fams[..] } else { &fams[..1] } {
                // a later list with the same context replaces an earlier one
                let hit = self
                    .order
                    .iter()
                    .rev()
                    .filter_map(|n| self.lists.get(n))
                    .find(|l| {
                        has(&l.encoding, enc)
                            && (if bf {
                                has(&l.family, fam)
                            } else {
                                l.family.is_empty()
                            })
                            && (if bs {
                                has(&l.series, series)
                            } else {
                                l.series.is_empty()
                            })
                            && (if bh {
                                has(&l.shape, shape)
                            } else {
                                l.shape.is_empty()
                            })
                    });
                if hit.is_some() {
                    return hit;
                }
            }
        }
        None
    }

    /// The codes of a list with its `load`ed lists (loaded first, overridden).
    fn codes(&self, l: &List, depth: u8) -> Vec<(String, Option<i32>, Option<i32>)> {
        let mut out = Vec::new();
        if depth < 8 {
            if let Some(base) = l.load.as_ref().and_then(|n| self.lists.get(n)) {
                out = self.codes(base, depth + 1);
            }
        }
        out.extend(l.codes.iter().cloned());
        out
    }

    /// Sets `font.mt` for a text font (NFSS `enc/fam/series/shape`); `expand`: the
    /// font is in `alltext-nott` (roman or sans family).
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        resolver: &dyn FileResolver,
        o: MtOptions,
        font: &mut Font,
        enc: &str,
        fam: &str,
        series: &str,
        shape: &str,
        expand: bool,
    ) {
        if font.mt.is_some() || !matches!(enc, "T1" | "OT1") {
            return;
        }
        let mut mt = FontMt {
            stretch: 0,
            shrink: 0,
            step: 1,
            lp: vec![0; 256],
            rp: vec![0; 256],
        };
        if o.expansion && expand {
            mt.stretch = o.stretch;
            mt.shrink = o.shrink;
            mt.step = o.step;
        }
        if o.protrusion {
            self.read_file(resolver, "microtype.cfg");
            self.find_file(resolver, fam);
            if let Some(alias) = self.aliases.get(fam).cloned() {
                self.find_file(resolver, &alias);
            }
            // the series of a list context is microtype's (`b` for `bx` too)
            let series = if series.starts_with('b') { "b" } else { "m" };
            // `sl` has its own lists (`cmr-sl-T1` loads `cmr-it-T1`)
            if let Some(list) = self.find(enc, fam, series, shape).cloned() {
                let factor = list.factor;
                let quad = font.quad().0;
                for (key, l, r) in self.codes(&list, 0) {
                    let Some(slot) = slot(&key, enc) else {
                        continue;
                    };
                    // the code is relative to this character's width; the characters
                    // that inherit from it get the same `\lpcode`/`\rpcode`
                    let Some(wd) = font.char(u16::from(slot)).map(|c| c.width.0) else {
                        continue;
                    };
                    if wd == 0 || quad == 0 {
                        continue;
                    }
                    let code = |v: i32| {
                        // \numexpr charwd * value / quad, then the factor
                        let c = div_round(i64::from(wd) * i64::from(v), i64::from(quad));
                        let c = div_round(c * i64::from(factor), 1000);
                        c.clamp(-1000, 1000) as i16
                    };
                    for s in std::iter::once(slot).chain(heirs(slot, enc).iter().copied()) {
                        if font.char(u16::from(s)).is_none() {
                            continue;
                        }
                        if let Some(v) = l {
                            mt.lp[usize::from(s)] = code(v);
                        }
                        if let Some(v) = r {
                            mt.rp[usize::from(s)] = code(v);
                        }
                    }
                }
            }
        }
        if mt.stretch > 0 || mt.shrink > 0 || mt.lp.iter().chain(&mt.rp).any(|&c| c != 0) {
            font.mt = Some(Box::new(mt));
        }
    }
}

/// `\numexpr` division: rounded, halves away from zero.
fn div_round(a: i64, b: i64) -> i64 {
    let q = (2 * a.abs() + b) / (2 * b);
    if a < 0 {
        -q
    } else {
        q
    }
}

fn strip_comment(l: &str) -> &str {
    let b = l.as_bytes();
    for i in 0..b.len() {
        if b[i] == b'%' && (i == 0 || b[i - 1] != b'\\') {
            return &l[..i];
        }
    }
    l
}

/// A `{..}` group at the start of `s` (after blanks): its contents and the rest.
fn group(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let b = s.as_bytes();
    if b.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..i], &s[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits at commas outside braces.
fn split_top(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '{' => {
                depth += 1;
                cur.push(c);
            }
            '}' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn unbrace(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('{') && t.ends_with('}') && group(t).is_some_and(|(_, r)| r.trim().is_empty())
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn kv(s: &str) -> Vec<(String, String)> {
    split_top(s)
        .into_iter()
        .filter_map(|it| {
            let (k, v) = it.split_once('=')?;
            Some((k.trim().to_string(), unbrace(v)))
        })
        .collect()
}

/// The slot of a list key in encoding `enc` (a character, a decimal slot, or a text
/// command).
fn slot(key: &str, enc: &str) -> Option<u8> {
    let t1 = enc == "T1";
    let k = key.trim();
    if k.chars().count() == 1 {
        let c = k.chars().next()?;
        return u8::try_from(u32::from(c))
            .ok()
            .filter(|&b| b.is_ascii_graphic());
    }
    if k.len() > 1 && k.bytes().all(|b| b.is_ascii_digit()) {
        return k.parse::<u8>().ok();
    }
    // `"1B` (hexadecimal) and `'033` (octal) slots
    if let Some(h) = k.strip_prefix('"') {
        return u8::from_str_radix(h, 16).ok();
    }
    if let Some(o) = k.strip_prefix('\'') {
        return u8::from_str_radix(o, 8).ok();
    }
    Some(match (k, t1) {
        ("\\%", _) => b'%',
        ("\\&", _) => b'&',
        ("\\#", _) => b'#',
        ("\\$", _) => b'$',
        ("\\_" | "_", true) => 95,
        ("\\textquoteleft", _) => 96,
        ("\\textquoteright", _) => 39,
        ("\\textquotedblleft", true) => 16,
        ("\\textquotedblleft", false) => 92,
        ("\\textquotedblright", true) => 17,
        ("\\textquotedblright", false) => 34,
        ("\\textquotedbl", true) => 34,
        ("\\textendash", true) => 21,
        ("\\textendash", false) => 123,
        ("\\textemdash", true) => 22,
        ("\\textemdash", false) => 124,
        ("\\AE", true) => 198,
        ("\\AE", false) => 29,
        ("\\ae", true) => 230,
        ("\\ae", false) => 26,
        ("\\OE", true) => 215,
        ("\\OE", false) => 30,
        ("\\oe", true) => 247,
        ("\\oe", false) => 27,
        ("\\quotesinglbase", true) => 13,
        ("\\quotedblbase", true) => 18,
        ("\\guilsinglleft", true) => 14,
        ("\\guilsinglright", true) => 15,
        ("\\guillemotleft", true) => 19,
        ("\\guillemotright", true) => 20,
        ("\\textexclamdown", true) => 189,
        ("\\textquestiondown", true) => 190,
        ("\\textbraceleft", true) => 123,
        ("\\textbraceright", true) => 125,
        ("\\textless", true) => 60,
        ("\\textgreater", true) => 62,
        ("\\textbackslash", true) => 92,
        _ => return None,
    })
}

/// `\DeclareCharacterInheritance{encoding = T1}`: the accented slots that take the
/// codes of a base letter.
fn heirs(base: u8, enc: &str) -> Vec<u8> {
    if enc != "T1" {
        return match base {
            b'f' => vec![11], // ff
            b'i' => vec![16],
            b'j' => vec![17],
            b'O' => vec![31],
            b'o' => vec![28],
            _ => Vec::new(),
        };
    }
    // (slot, base) pairs of T1 (t1enc.def)
    const T1: &[(u8, u8)] = &[
        (0x80, b'A'),
        (0x81, b'A'),
        (0x82, b'C'),
        (0x83, b'C'),
        (0x84, b'D'),
        (0x85, b'E'),
        (0x86, b'E'),
        (0x87, b'G'),
        (0x88, b'L'),
        (0x89, b'L'),
        (0x8A, b'L'),
        (0x8B, b'N'),
        (0x8C, b'N'),
        (0x8E, b'O'),
        (0x8F, b'R'),
        (0x90, b'R'),
        (0x91, b'S'),
        (0x92, b'S'),
        (0x93, b'S'),
        (0x94, b'T'),
        (0x95, b'T'),
        (0x96, b'U'),
        (0x97, b'U'),
        (0x98, b'Y'),
        (0x99, b'Z'),
        (0x9A, b'Z'),
        (0x9B, b'Z'),
        (0x9D, b'I'),
        (0x9E, b'd'),
        (0xA0, b'a'),
        (0xA1, b'a'),
        (0xA2, b'c'),
        (0xA3, b'c'),
        (0xA4, b'd'),
        (0xA5, b'e'),
        (0xA6, b'e'),
        (0xA7, b'g'),
        (0xA8, b'l'),
        (0xA9, b'l'),
        (0xAA, b'l'),
        (0xAB, b'n'),
        (0xAC, b'n'),
        (0xAE, b'o'),
        (0xAF, b'r'),
        (0xB0, b'r'),
        (0xB1, b's'),
        (0xB2, b's'),
        (0xB3, b's'),
        (0xB4, b't'),
        (0xB5, b't'),
        (0xB6, b'u'),
        (0xB7, b'u'),
        (0xB8, b'y'),
        (0xB9, b'z'),
        (0xBA, b'z'),
        (0xBB, b'z'),
        (0x19, b'i'),
        (0x1A, b'j'),
        (0x1B, b'f'),
        (0xC0, b'A'),
        (0xC1, b'A'),
        (0xC2, b'A'),
        (0xC3, b'A'),
        (0xC4, b'A'),
        (0xC5, b'A'),
        (0xC7, b'C'),
        (0xC8, b'E'),
        (0xC9, b'E'),
        (0xCA, b'E'),
        (0xCB, b'E'),
        (0xCC, b'I'),
        (0xCD, b'I'),
        (0xCE, b'I'),
        (0xCF, b'I'),
        (0xD0, b'D'),
        (0xD1, b'N'),
        (0xD2, b'O'),
        (0xD3, b'O'),
        (0xD4, b'O'),
        (0xD5, b'O'),
        (0xD6, b'O'),
        (0xD8, b'O'),
        (0xD9, b'U'),
        (0xDA, b'U'),
        (0xDB, b'U'),
        (0xDC, b'U'),
        (0xDD, b'Y'),
        (0xDF, b'S'),
        (0xE0, b'a'),
        (0xE1, b'a'),
        (0xE2, b'a'),
        (0xE3, b'a'),
        (0xE4, b'a'),
        (0xE5, b'a'),
        (0xE7, b'c'),
        (0xE8, b'e'),
        (0xE9, b'e'),
        (0xEA, b'e'),
        (0xEB, b'e'),
        (0xEC, b'i'),
        (0xED, b'i'),
        (0xEE, b'i'),
        (0xEF, b'i'),
        (0xF1, b'n'),
        (0xF2, b'o'),
        (0xF3, b'o'),
        (0xF4, b'o'),
        (0xF5, b'o'),
        (0xF6, b'o'),
        (0xF8, b'o'),
        (0xF9, b'u'),
        (0xFA, b'u'),
        (0xFB, b'u'),
        (0xFC, b'u'),
        (0xFD, b'y'),
    ];
    T1.iter()
        .filter(|(_, b)| *b == base)
        .map(|(s, _)| *s)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_2_microtype_options() {
        let o = MtOptions::from_options(&[]);
        assert!(o.protrusion && o.expansion);
        assert_eq!((o.stretch, o.shrink, o.step), (20, 20, 1));
        let o = MtOptions::from_options(&["expansion=false".into(), "stretch=30".into()]);
        assert!(o.protrusion && !o.expansion);
        assert_eq!((o.stretch, o.shrink), (30, 30));
        let o = MtOptions::from_options(&["draft".into()]);
        assert!(!o.protrusion && !o.expansion);
    }

    #[test]
    fn s6_2_microtype_list_parsing_and_lookup() {
        let mut c = MtConfig::default();
        // parse from a string through the same code as a file
        struct R;
        impl FileResolver for R {
            fn find(&self, name: &str, _: FileKind) -> Option<std::path::PathBuf> {
                Some(std::path::PathBuf::from(name))
            }
            fn read(&self, p: &std::path::Path) -> std::io::Result<Vec<u8>> {
                Ok(match p.to_str() {
                    Some("a.cfg") => br"
\SetProtrusion [ name = base ] { encoding = T1 } { A = {50,50}, {,}= { ,500} } % c
\SetProtrusion [ name = fam, load = base ] { encoding = T1, family = ptm }
   { \textendash = {300,300} }
\SetProtrusion [ name = it ] { encoding = T1, family = ptm, shape = {it,sl} } { . = { ,700} }
"
                    .to_vec(),
                    _ => Vec::new(),
                })
            }
        }
        c.read_file(&R, "a.cfg");
        let l = c.find("T1", "ptm", "m", "n").map(|l| l.codes.len());
        assert_eq!(l, Some(1));
        let fam = c.find("T1", "ptm", "m", "n").cloned().unwrap_or_default();
        let all = c.codes(&fam, 0);
        assert_eq!(all.len(), 3);
        assert!(all
            .iter()
            .any(|(k, l, r)| k == "," && l.is_none() && *r == Some(500)));
        assert_eq!(
            c.find("T1", "ptm", "m", "it").map(|l| l.codes.len()),
            Some(1)
        );
        assert_eq!(
            c.find("T1", "phv", "m", "n").map(|l| l.codes.len()),
            Some(2)
        );
        assert_eq!(slot("\\textendash", "T1"), Some(21));
        assert_eq!(slot("156", "T1"), Some(156));
        assert!(heirs(b'u', "T1").contains(&0xFC));
    }
}
