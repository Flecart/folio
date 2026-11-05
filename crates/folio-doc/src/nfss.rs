//! NFSS font selection (SPEC §5.3): (encoding, family, series, shape, size) → a TFM
//! font at a size.
//!
//! The font definition files (`ot1cmr.fd`, `t1lmr.fd`, ...) are read through kpathsea
//! and their `\DeclareFontShape` size functions are interpreted natively: simple
//! names, `gen*`, `genb*` (the EC fonts' `\EC@family`), `sub*`/`ssub*` substitutions
//! and size ranges. If a file is missing, a built-in table for Computer Modern is used.

use folio_layout::{FileKind, FileResolver, Scaled};
use std::collections::BTreeMap;

/// One entry of a size function: a size range and what it selects.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// A TFM name (`cmr10`), loaded at the requested size.
    Name(String),
    /// `gen*name`: name + the size as an integer (`cmr` + `7`).
    Gen(String),
    /// `genb*name`: name + the size as 4 digits (`ecrm` + `1095`).
    GenB(String),
    /// `sub*fam/ser/shape` / `ssub*`.
    Sub(String, String, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SizeEntry {
    /// Inclusive lower bound (sp); `None` = from 0.
    lo: Option<i32>,
    /// Exclusive upper bound; `None` = unbounded. For a single size `lo == hi`.
    hi: Option<i32>,
    single: bool,
    target: Target,
}

/// The parsed font shapes of one (encoding, family).
#[derive(Clone, Debug, Default)]
pub struct FamilyDefs {
    shapes: BTreeMap<(String, String), Vec<SizeEntry>>,
    /// `\hyphenchar` set by `\DeclareFontFamily` (`None`: the default 45).
    pub hyphen_char: Option<i32>,
}

/// Parses a decimal size in pt (`10.95`) to sp with TeX's rounding.
fn size_sp(s: &str) -> Option<i32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    let i: i32 = i.parse().ok()?;
    Some(Scaled::from_decimal(i, f).0)
}

/// Formats sp as TeX prints a size (`10.95`, `12`).
fn size_str(sp: i32) -> String {
    let s = format!("{}", Scaled(sp));
    let s = s.trim_end_matches("pt");
    s.strip_suffix(".0").unwrap_or(s).to_string()
}

fn parse_size_function(body: &str) -> Vec<SizeEntry> {
    let mut out = Vec::new();
    let mut pending: Vec<(Option<i32>, Option<i32>, bool)> = Vec::new();
    let mut rest = body;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '%');
        if rest.is_empty() {
            break;
        }
        if let Some(r) = rest.strip_prefix('<') {
            let Some(end) = r.find('>') else { break };
            let spec = &r[..end];
            rest = &r[end + 1..];
            let entry = if let Some((a, b)) = spec.split_once('-') {
                (size_sp(a), size_sp(b), false)
            } else {
                let v = size_sp(spec);
                (v, v, true)
            };
            pending.push(entry);
            continue;
        }
        // a target: up to whitespace or '<'
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '<' || c == '%')
            .unwrap_or(rest.len());
        let tok = &rest[..end];
        rest = &rest[end..];
        if tok.is_empty() {
            break;
        }
        let target = if let Some(n) = tok.strip_prefix("gen*") {
            Target::Gen(n.to_string())
        } else if let Some(n) = tok.strip_prefix("genb*") {
            Target::GenB(n.to_string())
        } else if let Some(n) = tok
            .strip_prefix("ssub*")
            .or_else(|| tok.strip_prefix("sub*"))
        {
            let parts: Vec<&str> = n.split('/').collect();
            if parts.len() == 3 {
                Target::Sub(parts[0].into(), parts[1].into(), parts[2].into())
            } else {
                Target::Name(n.to_string())
            }
        } else if let Some(n) = tok.strip_prefix("s*") {
            Target::Name(
                n.trim_start_matches(|c| c != ']')
                    .trim_start_matches(']')
                    .to_string(),
            )
        } else {
            Target::Name(tok.to_string())
        };
        for (lo, hi, single) in pending.drain(..) {
            out.push(SizeEntry {
                lo,
                hi,
                single,
                target: target.clone(),
            });
        }
    }
    out
}

/// Extracts the brace groups following a control word in `src` starting at `i`.
fn groups(src: &str, mut i: usize, n: usize) -> Option<(Vec<String>, usize)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    while out.len() < n {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'%') {
            if b[i] == b'%' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        if i >= b.len() || b[i] != b'{' {
            return None;
        }
        let start = i + 1;
        let mut depth = 0;
        while i < b.len() {
            match b[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        out.push(src[start..i.min(src.len())].to_string());
        i += 1;
    }
    Some((out, i))
}

/// Parses the text of a `.fd` file for `(enc, family)`.
pub fn parse_fd(src: &str) -> FamilyDefs {
    // strip comments
    let mut clean = String::with_capacity(src.len());
    for line in src.lines() {
        let l = match line.find('%') {
            Some(p) if !line[..p].ends_with('\\') => &line[..p],
            _ => line,
        };
        clean.push_str(l);
        clean.push('\n');
    }
    let src = clean;
    let mut defs = FamilyDefs::default();
    // shape macros such as \EC@family / \EC@ttfamily (t1cmr.fd, t1cmtt.fd, ...):
    // `\providecommand{\NAME}[5]{\DeclareFontShape{#1}{#2}{#3}{#4}{SIZES}{}}`
    let mut macros: Vec<(String, String)> = Vec::new();
    let mut search = 0;
    while let Some(p) = src[search..].find("\\providecommand{\\") {
        let at = search + p + "\\providecommand{".len();
        search = at;
        let Some(close) = src[at..].find('}') else {
            break;
        };
        let name = src[at..at + close].to_string();
        let after = at + close + 1;
        let after = if src[after..].starts_with("[5]") {
            after + 3
        } else {
            after
        };
        if let Some((g, _)) = groups(&src, after, 1) {
            let body = &g[0];
            if let Some(start) = body.rfind("{<") {
                let end = body[start..].find('}').map_or(body.len(), |e| start + e);
                macros.push((name, body[start + 1..end].to_string()));
            }
        }
    }
    let mut i = 0;
    while let Some(p) = src[i..].find('\\') {
        let at = i + p;
        let rest = &src[at..];
        if rest.starts_with("\\DeclareFontShape") {
            if let Some((g, end)) = groups(&src, at + "\\DeclareFontShape".len(), 6) {
                defs.shapes.insert(
                    (g[2].trim().into(), g[3].trim().into()),
                    parse_size_function(&g[4]),
                );
                i = end;
                continue;
            }
        } else if rest.starts_with("\\DeclareFontFamily") {
            if let Some((g, end)) = groups(&src, at + "\\DeclareFontFamily".len(), 3) {
                let code = g[2].replace(' ', "");
                if code.contains("\\hyphenchar\\font\\m@ne")
                    || code.contains("\\hyphenchar\\font=-1")
                {
                    defs.hyphen_char = Some(-1);
                }
                i = end;
                continue;
            }
        } else if let Some((name, body)) = macros.iter().find(|(n, _)| {
            rest.starts_with(n.as_str())
                && !rest[n.len()..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '@')
        }) {
            if let Some((g, end)) = groups(&src, at + name.len(), 5) {
                let f = body.replace("#5", &g[4]);
                defs.shapes.insert(
                    (g[2].trim().into(), g[3].trim().into()),
                    parse_size_function(&f),
                );
                i = end;
                continue;
            }
        }
        i = at + 1;
    }
    defs
}

/// A resolved font: TFM name and size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// TFM name without extension.
    pub tfm: String,
    /// Size in sp.
    pub size: i32,
    /// `\hyphenchar` (-1 for typewriter fonts).
    pub hyphen_char: i32,
}

/// NFSS: loads `.fd` files on demand and resolves shapes.
#[derive(Debug, Default)]
pub struct Nfss {
    families: BTreeMap<(String, String), Option<FamilyDefs>>,
}

impl Nfss {
    /// An empty cache.
    pub fn new() -> Nfss {
        Nfss::default()
    }

    fn family(&mut self, resolver: &dyn FileResolver, enc: &str, fam: &str) -> Option<&FamilyDefs> {
        let key = (enc.to_string(), fam.to_string());
        if !self.families.contains_key(&key) {
            let file = format!("{}{}.fd", enc.to_lowercase(), fam);
            let defs = resolver
                .find(&file, FileKind::Tex)
                .and_then(|p| resolver.read(&p).ok())
                .map(|b| parse_fd(&String::from_utf8_lossy(&b)))
                .or_else(|| builtin(enc, fam));
            self.families.insert(key.clone(), defs);
        }
        self.families.get(&key).and_then(Option::as_ref)
    }

    /// Resolves `(enc, fam, series, shape)` at `size` sp, following substitutions and
    /// LaTeX's fallbacks (`bx`→`b`→`m`, `sc`/`sl`/`it`→`n`).
    pub fn resolve(
        &mut self,
        resolver: &dyn FileResolver,
        enc: &str,
        fam: &str,
        series: &str,
        shape: &str,
        size: i32,
    ) -> Option<Resolved> {
        let mut fam = fam.to_string();
        let mut series = series.to_string();
        let mut shape = shape.to_string();
        for _ in 0..8 {
            let defs = self.family(resolver, enc, &fam)?.clone();
            let entries = defs
                .shapes
                .get(&(series.clone(), shape.clone()))
                .or_else(|| {
                    if series == "bx" {
                        defs.shapes.get(&("b".to_string(), shape.clone()))
                    } else {
                        None
                    }
                });
            let Some(entries) = entries else {
                // fallback: drop the shape, then the series
                if shape != "n" {
                    shape = "n".into();
                    continue;
                }
                if series != "m" {
                    series = "m".into();
                    continue;
                }
                return None;
            };
            let entry = pick(entries, size)?;
            let hyphen_char = defs.hyphen_char.unwrap_or(45);
            match &entry.target {
                Target::Sub(f, se, sh) => {
                    fam.clone_from(f);
                    series.clone_from(se);
                    shape.clone_from(sh);
                }
                Target::Name(n) => {
                    return Some(Resolved {
                        tfm: n.clone(),
                        size: entry_size(&entry, size),
                        hyphen_char,
                    })
                }
                Target::Gen(n) => {
                    let s = entry_size(&entry, size);
                    return Some(Resolved {
                        tfm: format!("{n}{}", size_str(s)),
                        size: s,
                        hyphen_char,
                    });
                }
                Target::GenB(n) => {
                    let s = entry_size(&entry, size);
                    let hundredths = (i64::from(s) * 100 + 32768) / 65536;
                    return Some(Resolved {
                        tfm: format!("{n}{hundredths:04}"),
                        size: s,
                        hyphen_char,
                    });
                }
            }
        }
        None
    }
}

fn entry_size(e: &SizeEntry, size: i32) -> i32 {
    if e.single {
        e.lo.unwrap_or(size)
    } else {
        size
    }
}

/// Selects the size entry for `size` (exact single sizes or ranges; else the nearest
/// single size, as NFSS does with a warning).
fn pick(entries: &[SizeEntry], size: i32) -> Option<SizeEntry> {
    for e in entries {
        if e.single {
            if e.lo == Some(size) {
                return Some(e.clone());
            }
        } else {
            let lo_ok = e.lo.is_none_or(|l| size >= l);
            let hi_ok = e.hi.is_none_or(|h| size < h);
            if lo_ok && hi_ok {
                return Some(e.clone());
            }
        }
    }
    entries
        .iter()
        .filter(|e| e.single)
        .min_by_key(|e| (i64::from(e.lo.unwrap_or(0)) - i64::from(size)).abs())
        .cloned()
}

/// Built-in definitions used when the `.fd` file is not found (Computer Modern only).
fn builtin(enc: &str, fam: &str) -> Option<FamilyDefs> {
    let src = match (enc, fam) {
        ("OT1", "cmr") => {
            r"\DeclareFontShape{OT1}{cmr}{m}{n}{<5><6><7><8><9><10><12>gen*cmr<10.95>cmr10<14.4>cmr12<17.28><20.74><24.88>cmr17}{}
\DeclareFontShape{OT1}{cmr}{m}{it}{<5><6><7>cmti7<8>cmti8<9>cmti9<10><10.95>cmti10<12><14.4><17.28><20.74><24.88>cmti12}{}
\DeclareFontShape{OT1}{cmr}{m}{sl}{<5><6><7>cmsl8<8><9>gen*cmsl<10><10.95>cmsl10<12><14.4><17.28><20.74><24.88>cmsl12}{}
\DeclareFontShape{OT1}{cmr}{m}{sc}{<-> cmcsc10}{}
\DeclareFontShape{OT1}{cmr}{bx}{n}{<5><6><7><8><9>gen*cmbx<10><10.95>cmbx10<12><14.4><17.28><20.74><24.88>cmbx12}{}
\DeclareFontShape{OT1}{cmr}{bx}{it}{<-> cmbxti10}{}
\DeclareFontShape{OT1}{cmr}{bx}{sl}{<-> cmbxsl10}{}"
        }
        _ => return None,
    };
    Some(parse_fd(src))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_3_size_functions() {
        let d = parse_fd(
            r"\DeclareFontFamily{OT1}{cmtt}{\hyphenchar \font\m@ne}
\DeclareFontShape{OT1}{cmr}{m}{n}%
     {<5><6><7><8><9><10><12>gen*cmr%
      <10.95>cmr10%
      <14.4>cmr12%
      <17.28><20.74><24.88>cmr17}{}
\DeclareFontShape{T1}{lmr}{m}{n}{<-5.5> ec-lmr5 <5.5-6.5> ec-lmr6 <9.5-11> ec-lmr10 <11-15> ec-lmr12 <15-> ec-lmr17}{}",
        );
        assert_eq!(d.hyphen_char, Some(-1));
        let e = &d.shapes[&("m".into(), "n".into())];
        let p = pick(e, Scaled::from_decimal(10, "95").0).expect("entry");
        assert_eq!(p.target, Target::Name("ec-lmr10".into()));
        let ec = parse_fd(
            r"\providecommand{\EC@family}[5]{%
  \DeclareFontShape{#1}{#2}{#3}{#4}%
  {<5><6><7><8><9><10><10.95><12><14.4>%
   <17.28><20.74><24.88><29.86><35.83>genb*#5}{}}
\EC@family{T1}{cmr}{m}{n}{ecrm}",
        );
        let e = &ec.shapes[&("m".into(), "n".into())];
        let p = pick(e, Scaled::from_decimal(10, "95").0).expect("entry");
        assert_eq!(p.target, Target::GenB("ecrm".into()));
    }
}
