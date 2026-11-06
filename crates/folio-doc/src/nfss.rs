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
    /// `fixed*[size]name`: the TFM at a fixed size (sp; `None` = design size).
    Fixed(String, Option<i32>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SizeEntry {
    /// Inclusive lower bound (sp); `None` = from 0.
    lo: Option<i32>,
    /// Exclusive upper bound; `None` = unbounded. For a single size `lo == hi`.
    hi: Option<i32>,
    single: bool,
    target: Target,
    /// The optional `[scale]` of the size function (`s*[0.95]phvr8t`): the font is
    /// loaded at `scale × size`.
    scale: Option<String>,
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
    let i: i32 = if i.is_empty() { 0 } else { i.parse().ok()? };
    if !f.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Scaled::from_decimal(i, f).0)
}

/// Formats sp as TeX prints a size (`10.95`, `12`).
fn size_str(sp: i32) -> String {
    let s = format!("{}", Scaled(sp));
    let s = s.trim_end_matches("pt");
    s.strip_suffix(".0").unwrap_or(s).to_string()
}

/// `scale × size` as TeX computes `\dimen = 0.95\dimen` (§455), then rounded through
/// the printed `\f@size` as NFSS does.
fn scaled_size(size: i32, scale: &str) -> i32 {
    let (i, f) = scale.trim().split_once('.').unwrap_or((scale.trim(), ""));
    let Ok(i) = (if i.is_empty() {
        Ok(0)
    } else {
        i.parse::<i32>()
    }) else {
        return size;
    };
    if !f.bytes().all(|b| b.is_ascii_digit()) {
        return size;
    }
    let frac = Scaled::from_decimal(0, f).0;
    let v = Scaled(size);
    let r = v.mul_int(i).0 + v.xn_over_d(frac, 65536).0;
    size_sp(&size_str(r)).unwrap_or(r)
}

/// Parses a size function body. Spaces are ignored, as LaTeX ignores them in size
/// functions; control sequences are replaced by `macros` (unknown ones vanish, like
/// `\Hv@@scale` when `helvet` has no `scaled` option).
fn parse_size_function(body: &str, macros: &BTreeMap<String, String>) -> Vec<SizeEntry> {
    // expand control sequences, drop whitespace
    let mut flat = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let mut name = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_alphabetic() || d == '@' {
                    name.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                chars.next();
            }
            if let Some(v) = macros.get(&name) {
                flat.extend(v.chars().filter(|c| !c.is_whitespace()));
            }
        } else if !c.is_whitespace() && c != '%' {
            flat.push(c);
        }
    }
    let mut out = Vec::new();
    let mut pending: Vec<(Option<i32>, Option<i32>, bool)> = Vec::new();
    let mut rest = flat.as_str();
    while !rest.is_empty() {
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
        // a target: up to the next '<'
        let end = rest.find('<').unwrap_or(rest.len());
        let tok = &rest[..end];
        rest = &rest[end..];
        let (func, arg) = match tok.split_once('*') {
            Some((f, a)) => (f, a),
            None => ("", tok),
        };
        let (scale, arg) = match arg.strip_prefix('[').and_then(|a| a.split_once(']')) {
            Some((sc, a)) => (Some(sc.to_string()), a),
            None => (None, arg),
        };
        // the silent variants (`s*`, `ssub*`, `sgen*`, ...) are the same functions
        let func = match func {
            "s" => "",
            "sgen" => "gen",
            "sgenb" => "genb",
            "ssub" => "sub",
            "ssubf" => "subf",
            "sfixed" => "fixed",
            f => f,
        };
        let (target, scale) = match func {
            "gen" => (Target::Gen(arg.to_string()), scale),
            "genb" => (Target::GenB(arg.to_string()), scale),
            "sub" | "subf" => {
                let parts: Vec<&str> = arg.split('/').collect();
                if parts.len() == 3 {
                    (
                        Target::Sub(parts[0].into(), parts[1].into(), parts[2].into()),
                        None,
                    )
                } else {
                    (Target::Name(arg.to_string()), None)
                }
            }
            // `fixed*[size]`: the bracket is a size, not a scale
            "fixed" => (
                Target::Fixed(arg.to_string(), scale.as_deref().and_then(size_sp)),
                None,
            ),
            _ => (Target::Name(arg.to_string()), scale),
        };
        for (lo, hi, single) in pending.drain(..) {
            out.push(SizeEntry {
                lo,
                hi,
                single,
                target: target.clone(),
                scale: scale.clone(),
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
    parse_fd_with(src, &BTreeMap::new())
}

/// Parses a `.fd` file; `macros` gives the expansion of control sequences that may
/// appear in size functions (`Hv@@scale` → `s*[0.95]`).
pub fn parse_fd_with(src: &str, size_macros: &BTreeMap<String, String>) -> FamilyDefs {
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
    // the file's own defaults for the macros of its size functions (t1zi4.fd:
    // `\ifdefined\zifour@opt\else\def\zifour@opt{0}..\fi`): plain `\def\name{text}`
    // definitions, used where the caller gives no value
    let mut local = size_macros.clone();
    let mut search = 0;
    while let Some(p) = src[search..].find("\\def\\") {
        let at = search + p + "\\def\\".len();
        search = at;
        let name: String = src[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphabetic() || *c == '@')
            .collect();
        let after = &src[at + name.len()..];
        if let Some(body) = after.strip_prefix('{') {
            if let Some(end) = body.find('}') {
                let v = &body[..end];
                if !name.is_empty() && !v.contains(['\\', '{']) {
                    local.entry(name).or_insert_with(|| v.to_string());
                }
            }
        }
    }
    let size_macros = &local;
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
                    parse_size_function(&g[4], size_macros),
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
                    parse_size_function(&f, size_macros),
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
    size_macros: BTreeMap<String, String>,
}

impl Nfss {
    /// An empty cache.
    pub fn new() -> Nfss {
        Nfss::default()
    }

    /// A cache whose size functions expand the control sequences in `size_macros`
    /// (e.g. `Hv@@scale` → `s*[0.95]` for `helvet` with `scaled=0.95`).
    pub fn with_size_macros(size_macros: BTreeMap<String, String>) -> Nfss {
        Nfss {
            families: BTreeMap::new(),
            size_macros,
        }
    }

    fn family(&mut self, resolver: &dyn FileResolver, enc: &str, fam: &str) -> Option<&FamilyDefs> {
        let key = (enc.to_string(), fam.to_string());
        if !self.families.contains_key(&key) {
            // LaTeX tries `<enc><family>.fd` as given, then lowercased
            // (`T1LinuxLibertineT-TLF.fd`, `t1ptm.fd`)
            let exact = format!("{enc}{fam}.fd");
            let file = format!("{}{}.fd", enc.to_lowercase(), fam);
            let has_upper = fam.chars().any(|c| c.is_ascii_uppercase());
            let defs = has_upper
                .then(|| resolver.find(&exact, FileKind::Tex))
                .flatten()
                .or_else(|| resolver.find(&file, FileKind::Tex))
                .and_then(|p| resolver.read(&p).ok())
                .map(|b| parse_fd_with(&String::from_utf8_lossy(&b), &self.size_macros))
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
            let at = |e: &SizeEntry| {
                let s = entry_size(e, size);
                e.scale.as_deref().map_or(s, |f| scaled_size(s, f))
            };
            match &entry.target {
                Target::Sub(f, se, sh) => {
                    fam.clone_from(f);
                    series.clone_from(se);
                    shape.clone_from(sh);
                }
                Target::Name(n) => {
                    return Some(Resolved {
                        tfm: n.clone(),
                        size: at(&entry),
                        hyphen_char,
                    })
                }
                Target::Fixed(n, fixed) => {
                    return Some(Resolved {
                        tfm: n.clone(),
                        size: fixed.unwrap_or(size),
                        hyphen_char,
                    })
                }
                Target::Gen(n) => {
                    let s = entry_size(&entry, size);
                    return Some(Resolved {
                        tfm: format!("{n}{}", size_str(s)),
                        size: at(&entry),
                        hyphen_char,
                    });
                }
                Target::GenB(n) => {
                    let s = entry_size(&entry, size);
                    let hundredths = (i64::from(s) * 100 + 32768) / 65536;
                    return Some(Resolved {
                        tfm: format!("{n}{hundredths:04}"),
                        size: at(&entry),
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

    // SPEC §5.3: a size function's macros take the file's own `\def` defaults (t1zi4.fd).
    #[test]
    fn s5_3_fd_macro_defaults() {
        let d = parse_fd(
            r"\ifdefined\zifour@opt\else\def\zifour@opt{0}\def\zifour@altopt{2}\fi
\ifdefined\zifour@narrow\else\def\zifour@narrow{}\fi
\DeclareFontShape{T1}{zi4}{m}{n}{<-> \zifour@scaled t1-zi4\zifour@narrow r-\zifour@opt}{}
\DeclareFontShape{T1}{zi4}{m}{scit}{<-> t1-zi4r-\zifour@altopt}{}",
        );
        assert_eq!(
            d.shapes[&("m".into(), "n".into())][0].target,
            Target::Name("t1-zi4r-0".into())
        );
        assert_eq!(
            d.shapes[&("m".into(), "scit".into())][0].target,
            Target::Name("t1-zi4r-2".into())
        );
    }

    // SPEC §5.3: PSNFSS size functions: spaces ignored, `ssub *`, `gen *`, scale macros.
    #[test]
    fn s5_3_psnfss_size_functions() {
        let src = r"\DeclareFontFamily{T1}{phv}{}
\DeclareFontShape{T1}{phv}{m}{n}{
   <-> \Hv@@scale phvr8t
}{}
\DeclareFontShape{T1}{phv}{bx}{n}{<->ssub * phv/b/n}{}
\DeclareFontShape{U}{bbm}{m}{sl}
   {  <5> <6> <7> <8> <9> <10> <12> gen * bbm
      <10.95> bbm10%
      <14.4>  bbm12}{}";
        let plain = parse_fd(src);
        let e = &plain.shapes[&("m".into(), "n".into())];
        assert_eq!(e[0].target, Target::Name("phvr8t".into()));
        assert_eq!(e[0].scale, None);
        let e = &plain.shapes[&("bx".into(), "n".into())];
        assert_eq!(
            e[0].target,
            Target::Sub("phv".into(), "b".into(), "n".into())
        );
        let bbm = pick(&plain.shapes[&("m".into(), "sl".into())], Scaled::pt(10).0);
        assert_eq!(bbm.map(|e| e.target), Some(Target::Gen("bbm".into())));
        let mut m = BTreeMap::new();
        m.insert("Hv@@scale".to_string(), "s*[0.92]".to_string());
        let scaled = parse_fd_with(src, &m);
        let e = &scaled.shapes[&("m".into(), "n".into())];
        assert_eq!(e[0].scale.as_deref(), Some("0.92"));
        // 0.92 × 10pt as TeX computes it: xn_over_d(10pt, 60293, 65536) = 9.19998pt
        assert_eq!(scaled_size(Scaled::pt(10).0, "0.92"), 602_930);
    }
}
