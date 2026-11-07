//! Math font setups of the math font packages (SPEC §6.5): newtxmath (with
//! newtxtext, alone, with libertine and as acmart loads it), mathptmx,
//! mathpazo, newpxmath (with newpxtext and alone), txfonts, pxfonts,
//! libertinust1math and kpfonts.
//!
//! A setup is the state pdflatex has after the package's `.sty` ran: its
//! symbol fonts (`\DeclareSymbolFont`/`\SetSymbolFont` for the normal and
//! bold math versions), math alphabets (`\DeclareMathAlphabet`,
//! `\SetMathAlphabet`, `\DeclareSymbolFontAlphabet`), the font of every
//! family at every math size (`\DeclareMathSizes` and the `.fd` size
//! functions), the `\skewchar` and `\fontdimen` parameters of the fonts of
//! families 2 and 3 (Appendix G reads them), the `\mathcode`/`\delcode`
//! tables and the meaning of every math symbol command (`\DeclareMathSymbol`
//! remaps). The data files in `data/mathfonts/` are generated from pdflatex
//! by `tools/gen_mathfonts.py`; this module parses them once and maps TeX's
//! family numbers to folio's logical families ([`Fam`]).
//!
//! Logical families: the symbol fonts `operators`, `letters`, `symbols`,
//! `largesymbols`, `AMSa`, `AMSb` keep the numbers 0–5 they have with
//! Computer Modern; `\mathbf`, `\mathit`, `\mathsf`, `\mathtt`, `\mathfrak`
//! and `\mathbbm` alphabets 6–10 and 13; the bold versions of `letters` and
//! `symbols` 11 and 12; every other symbol font, alphabet or bold variant
//! takes the next number from 14.
//!
//! Not here: the Computer Modern setup (the kernel's `fontmath.ltx` with
//! amsfonts), which is [`crate::fonts::font_for`] and `symbols_gen.rs`.

use crate::mlist::Limits;
use crate::symbols::{Def, DelimCode, Fam, MathChar};
use folio_layout::Scaled;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The data files, by setup name.
const DATA: &[(&str, &str)] = &[
    ("acmart", include_str!("../data/mathfonts/acmart.txt")),
    ("kpfonts", include_str!("../data/mathfonts/kpfonts.txt")),
    (
        "libertinust1math",
        include_str!("../data/mathfonts/libertinust1math.txt"),
    ),
    ("mathpazo", include_str!("../data/mathfonts/mathpazo.txt")),
    ("mathptmx", include_str!("../data/mathfonts/mathptmx.txt")),
    ("newpx", include_str!("../data/mathfonts/newpx.txt")),
    ("newpxmath", include_str!("../data/mathfonts/newpxmath.txt")),
    ("newtx", include_str!("../data/mathfonts/newtx.txt")),
    (
        "newtx-libertine",
        include_str!("../data/mathfonts/newtx-libertine.txt"),
    ),
    ("newtxmath", include_str!("../data/mathfonts/newtxmath.txt")),
    ("pxfonts", include_str!("../data/mathfonts/pxfonts.txt")),
    ("txfonts", include_str!("../data/mathfonts/txfonts.txt")),
];

/// The names of all setups.
pub fn names() -> impl Iterator<Item = &'static str> {
    DATA.iter().map(|d| d.0)
}

/// The setup called `name` (parsed on first use), or `None`.
pub fn by_name(name: &str) -> Option<&'static Setup> {
    static PARSED: OnceLock<Vec<OnceLock<Setup>>> = OnceLock::new();
    let cells = PARSED.get_or_init(|| DATA.iter().map(|_| OnceLock::new()).collect());
    let i = DATA.iter().position(|d| d.0 == name)?;
    Some(cells[i].get_or_init(|| Setup::parse(DATA[i].0, DATA[i].1)))
}

/// Where a logical family's fonts come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A symbol font: TeX's family number and the math version.
    Sym {
        /// TeX's family number in the probe.
        phys: u8,
        /// The bold math version (`\boldmath`).
        bold: bool,
    },
    /// A math alphabet's font shape (`ENC/family/series/shape`).
    Shape(String),
    /// A Computer Modern family (the CM tables of [`crate::fonts::font_for`]),
    /// for alphabets the package leaves to amsfonts (`\mathfrak`) or bbm.
    Cm(Fam),
}

/// One font of a family at one math size: the TFM name, the `at` size
/// (`None`: the design size) and the `\skewchar`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontSpec {
    /// TFM name.
    pub tfm: String,
    /// `at` size; `None` loads the design size.
    pub at: Option<Scaled>,
    /// `\skewchar` (−1: none).
    pub skew: i32,
}

/// A symbol command's definition in a setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The definition, with logical families.
    pub def: Def,
    /// The command itself is the `\mathchar`/`\delimiter`/accent/radical
    /// (`\DeclareMathSymbol`); `false` if it reaches one through wrapper
    /// macros (`\sum` = `\DOTSI\sumop\slimits@`).
    pub direct: bool,
    /// The limits convention of an operator reached through `\slimits@`
    /// (`Normal`) or `\ilimits@` (`NoLimits`).
    pub limits: Option<Limits>,
    /// Reached through `\mathinner{..}` (libertinust1math's `\cdots`).
    pub inner: bool,
}

/// A parsed setup. See the module documentation.
pub struct Setup {
    /// Its name (`newtx`, `acmart`, ...).
    pub name: &'static str,
    /// The pdflatex preamble the data comes from (for the oracle).
    pub probe: String,
    /// The logical families: `fams[f]` is the source of `Fam(f)`.
    pub fams: Vec<Option<Source>>,
    /// The bold-version family of each logical family (`\boldsymbol`).
    pub bold: Vec<Fam>,
    /// Math alphabets (`mathbf`, `mathcal`, ...) and their families.
    pub alphabets: Vec<(String, Fam)>,
    /// `(text size, [text, script, scriptscript])`.
    pub sizes: Vec<(Scaled, [Scaled; 3])>,
    /// Symbol font fonts: `(phys, bold, size)`.
    fonts: HashMap<(u8, bool, Scaled), FontSpec>,
    /// Alphabet fonts: `(shape, size)`.
    afonts: HashMap<(String, Scaled), FontSpec>,
    /// `\fontdimen` values of the family 2 and 3 fonts: `(tfm, at)` → params 1..
    dimens: HashMap<(String, Option<Scaled>), Vec<Scaled>>,
    /// Shapes of the symbol fonts: `(phys, bold)` → shape (for the oracle).
    shapes: HashMap<(u8, bool), String>,
    /// NFSS font identifiers of the alphabet fonts (`OT1/ptm/b/n/10` for a
    /// substituted `bx`) → their font (for the oracle).
    idents: HashMap<String, FontSpec>,
    /// Math parameters as pdflatex has them in math (`thinmuskip` →
    /// `2.0mu`; mathptmx sets the muskips).
    pub params: Vec<(String, String)>,
    /// `\joinrel`'s kern in mu (`\mathrel{\mkern-3mu}`; newtxmath −2.5mu).
    pub joinrel: Option<Scaled>,
    /// amsmath's `\r@@t`: the kern before the index (mu), the raise factor
    /// (×65536) and the kern after it (amsmath: 5mu, .6, −10mu).
    pub root: Option<(Scaled, i32, Scaled)>,
    /// A kern `\sqrt` puts before the radical (txfonts' `\@x@sqrt`: 3mu).
    pub sqrt_kern: Option<Scaled>,
    /// PSNFSS's `\hbar` (mathptmx, mathpazo): `\char22` of family 0 in a
    /// `\rlap`, kerned .06em and lowered .03em, before `h`.
    pub psnfss_hbar: bool,
    /// `\hbar` as `{\mkern a mu\mathchar'26\mkern b mu h}` (mathpazo:
    /// 0.8, −6.8; plain: 0, −9).
    pub hbar_kerns: Option<(Scaled, Scaled)>,
    mathcode: Vec<u32>,
    delcode: Vec<i32>,
    syms: Vec<(String, Entry)>,
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Setup {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Setup {}

/// A TeX size as printed by `\fontname`/`\the` (`7.3`, `10.95`, `10.0pt`).
fn size_of(s: &str) -> Option<Scaled> {
    let s = s.trim().trim_end_matches("pt");
    let (neg, s) = s.strip_prefix('-').map_or((false, s), |r| (true, r));
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    let i = if i.is_empty() { "0" } else { i };
    let v = Scaled::from_decimal(i.parse().ok()?, f);
    Some(if neg { -v } else { v })
}

fn at_of(s: &str) -> Option<Scaled> {
    if s == "-" {
        None
    } else {
        size_of(s)
    }
}

/// An alphabet's definition in a data file: a symbol font's name, or its
/// normal and bold shapes.
type AlphaDef = Result<String, (String, String)>;

/// Logical numbers of the named symbol fonts and alphabets.
fn fixed_symfont(name: &str) -> Option<u8> {
    Some(match name {
        "operators" => 0,
        "letters" => 1,
        "symbols" => 2,
        "largesymbols" => 3,
        "AMSa" => 4,
        "AMSb" => 5,
        _ => return None,
    })
}

fn fixed_alphabet(name: &str) -> Option<u8> {
    Some(match name {
        "mathbf" => 6,
        "mathit" => 7,
        "mathsf" => 8,
        "mathtt" => 9,
        "mathfrak" => 10,
        "mathbbm" => 13,
        _ => return None,
    })
}

/// The first logical number for families without a fixed one.
const FIRST_FREE: usize = 14;

struct Fams {
    fams: Vec<Option<Source>>,
}

impl Fams {
    fn put(&mut self, at: Option<u8>, src: Source) -> Fam {
        if let Some(i) = self.fams.iter().position(|s| s.as_ref() == Some(&src)) {
            return Fam(u8::try_from(i).unwrap_or(u8::MAX));
        }
        let i = match at {
            Some(n) if self.fams.get(usize::from(n)).is_none_or(Option::is_none) => usize::from(n),
            _ => self.fams.len().max(FIRST_FREE),
        };
        if self.fams.len() <= i {
            self.fams.resize(i + 1, None);
        }
        self.fams[i] = Some(src);
        Fam(u8::try_from(i).unwrap_or(u8::MAX))
    }
}

impl Setup {
    /// Parses a data file (see `tools/gen_mathfonts.py` for the format).
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one arm per record kind
    fn parse(name: &'static str, text: &str) -> Setup {
        let mut probe = String::new();
        // (phys, name, normal shape, bold shape)
        let mut symfonts: Vec<(u8, String, String, String)> = Vec::new();
        let mut alpha: Vec<(String, AlphaDef)> = Vec::new();
        let mut sizes = Vec::new();
        let mut fonts = HashMap::new();
        let mut afonts = HashMap::new();
        let mut dimens = HashMap::new();
        let mut idents = HashMap::new();
        let mut params = Vec::new();
        let mut joinrel = None;
        let mut root = None;
        let mut sqrt_kern = None;
        let mut psnfss_hbar = false;
        let mut hbar_kerns = None;
        let mut mathcode: Vec<u32> = (0..256u32)
            .map(|c| {
                let ch = char::from_u32(c).unwrap_or('\0');
                if ch.is_ascii_alphabetic() {
                    0x7100 + c
                } else if ch.is_ascii_digit() {
                    0x7000 + c
                } else {
                    c
                }
            })
            .collect();
        let mut delcode: Vec<i32> = (0..256).map(|c| if c == 46 { 0 } else { -1 }).collect();
        let mut raw_syms: Vec<(String, bool, char, u32, Option<Limits>, bool)> = Vec::new();
        for line in text.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            let f: Vec<&str> = rest.split_whitespace().collect();
            let hex = |s: &str| u32::from_str_radix(s, 16).unwrap_or(0);
            match (kind, f.as_slice()) {
                ("probe", _) => rest.clone_into(&mut probe),
                ("symfont", [n, nm, sn, sb]) => {
                    symfonts.push((
                        n.parse().unwrap_or(0),
                        (*nm).to_owned(),
                        (*sn).to_owned(),
                        (*sb).to_owned(),
                    ));
                }
                ("alphabet", [a, "sym", s]) => alpha.push(((*a).to_owned(), Ok((*s).to_owned()))),
                ("alphabet", [a, "shape", n, b]) => {
                    alpha.push(((*a).to_owned(), Err(((*n).to_owned(), (*b).to_owned()))));
                }
                ("size", [t, a, b, c]) => {
                    if let (Some(t), Some(a), Some(b), Some(c)) =
                        (size_of(t), size_of(a), size_of(b), size_of(c))
                    {
                        sizes.push((t, [a, b, c]));
                    }
                }
                ("font", [v, n, s, tfm, at, skew]) => {
                    if let Some(s) = size_of(s) {
                        fonts.insert(
                            (n.parse().unwrap_or(0), *v == "b", s),
                            FontSpec {
                                tfm: (*tfm).to_owned(),
                                at: at_of(at),
                                skew: skew.parse().unwrap_or(-1),
                            },
                        );
                    }
                }
                ("afont", [shape, s, tfm, at, skew, ident @ ..]) => {
                    if let Some(s) = size_of(s) {
                        let spec = FontSpec {
                            tfm: (*tfm).to_owned(),
                            at: at_of(at),
                            skew: skew.parse().unwrap_or(-1),
                        };
                        if let Some(id) = ident.first() {
                            idents.insert((*id).to_owned(), spec.clone());
                        }
                        afonts.insert(((*shape).to_owned(), s), spec);
                    }
                }
                ("param", [k, ..]) => {
                    let v = rest.split_once(' ').map_or("", |x| x.1);
                    params.push(((*k).to_owned(), v.to_owned()));
                }
                ("joinrel", [v]) => joinrel = size_of(v),
                ("root", [a, r, b]) => {
                    if let (Some(a), Some(r), Some(b)) = (size_of(a), size_of(r), size_of(b)) {
                        root = Some((a, r.0, b));
                    }
                }
                ("sqrtkern", [v]) => sqrt_kern = size_of(v),
                ("hbar", _) => psnfss_hbar = true,
                ("hbarkerns", [a, b]) => {
                    if let (Some(a), Some(b)) = (size_of(a), size_of(b)) {
                        hbar_kerns = Some((a, b));
                    }
                }
                ("dimen", [tfm, at, vals @ ..]) => {
                    let mut p = vec![Scaled::ZERO];
                    p.extend(vals.iter().map(|v| size_of(v).unwrap_or_default()));
                    dimens.insert(((*tfm).to_owned(), at_of(at)), p);
                }
                ("mathcode", [c, m]) => {
                    if let Ok(c) = c.parse::<usize>() {
                        if c < 256 {
                            mathcode[c] = hex(m);
                        }
                    }
                }
                ("delcode", [c, d]) => {
                    if let Ok(c) = c.parse::<usize>() {
                        if c < 256 {
                            delcode[c] = if *d == "-1" {
                                -1
                            } else {
                                i32::try_from(hex(d)).unwrap_or(-1)
                            };
                        }
                    }
                }
                ("sym", [n, tier, k, h, rest @ ..]) => {
                    let limits = match rest.first().copied() {
                        Some("normal") => Some(Limits::Normal),
                        Some("nolimits") => Some(Limits::NoLimits),
                        Some("limits") => Some(Limits::Limits),
                        _ => None,
                    };
                    raw_syms.push((
                        (*n).to_owned(),
                        *tier == "d",
                        k.chars().next().unwrap_or('c'),
                        hex(h),
                        limits,
                        rest.first() == Some(&"inner"),
                    ));
                }
                _ => {}
            }
        }

        // logical families
        let mut lf = Fams { fams: Vec::new() };
        let mut phys = [None::<Fam>; 16];
        for (n, nm, ..) in &symfonts {
            let f = lf.put(
                fixed_symfont(nm),
                Source::Sym {
                    phys: *n,
                    bold: false,
                },
            );
            if let Some(p) = phys.get_mut(usize::from(*n)) {
                *p = Some(f);
            }
        }
        let mut alphabets = Vec::new();
        for (a, def) in &alpha {
            let fam = match def {
                Ok(sym) => symfonts
                    .iter()
                    .find(|s| &s.1 == sym)
                    .and_then(|s| phys.get(usize::from(s.0)).copied().flatten()),
                Err((n, _)) => Some(lf.put(fixed_alphabet(a), Source::Shape(n.clone()))),
            };
            if let Some(fam) = fam {
                alphabets.push((a.clone(), fam));
            }
        }
        // amsfonts' \mathfrak (eufm) and bbm's \mathbbm when the package has none
        if !alphabets.iter().any(|a| a.0 == "mathfrak") {
            let f = lf.put(Some(10), Source::Cm(Fam::FRAK));
            alphabets.push(("mathfrak".into(), f));
        }
        let f = lf.put(Some(13), Source::Cm(Fam::BBM));
        alphabets.push(("mathbbm".into(), f));
        // bold versions
        let mut bold: Vec<Fam> = Vec::new();
        let n_normal = lf.fams.len();
        let mut pairs = Vec::new();
        for i in 0..n_normal {
            let fam = Fam(u8::try_from(i).unwrap_or(u8::MAX));
            let b = match lf.fams[i].clone() {
                Some(Source::Sym {
                    phys: p,
                    bold: false,
                }) => {
                    let s = symfonts.iter().find(|s| s.0 == p);
                    match s {
                        Some(s) if s.2 != s.3 => {
                            let at = match s.1.as_str() {
                                "letters" => Some(11),
                                "symbols" => Some(12),
                                _ => None,
                            };
                            lf.put(
                                at,
                                Source::Sym {
                                    phys: p,
                                    bold: true,
                                },
                            )
                        }
                        _ => fam,
                    }
                }
                Some(Source::Shape(sh)) => {
                    let b = alpha.iter().find_map(|(_, d)| match d {
                        Err((n, b)) if *n == sh && *b != sh => Some(b.clone()),
                        _ => None,
                    });
                    match b {
                        Some(b) => lf.put(None, Source::Shape(b)),
                        None => fam,
                    }
                }
                _ => fam,
            };
            pairs.push((fam, b));
        }
        bold.resize(lf.fams.len(), Fam(0));
        for (i, b) in bold.iter_mut().enumerate() {
            *b = Fam(u8::try_from(i).unwrap_or(u8::MAX));
        }
        for (f, b) in pairs {
            bold[usize::from(f.0)] = b;
        }
        let shapes = symfonts
            .iter()
            .flat_map(|(n, _, sn, sb)| [((*n, false), sn.clone()), ((*n, true), sb.clone())])
            .collect();

        let lfam = |p: u32| -> Fam {
            phys.get(p as usize)
                .copied()
                .flatten()
                .unwrap_or(Fam(u8::try_from(p).unwrap_or(0)))
        };
        let syms = {
            let mut v: Vec<(String, Entry)> = raw_syms
                .into_iter()
                .map(|(n, direct, k, h, limits, inner)| {
                    let def = match k {
                        'l' => Def::Delim(delim_of((h >> 24) & 7, h & 0xFF_FFFF, &lfam)),
                        'r' => Def::Radical(delim_of(0, h & 0xFF_FFFF, &lfam)),
                        'a' => Def::Accent(char_of(h, &lfam)),
                        _ => Def::Sym(char_of(h, &lfam)),
                    };
                    (
                        n,
                        Entry {
                            def,
                            direct,
                            limits,
                            inner,
                        },
                    )
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        let mathcode = mathcode
            .into_iter()
            .map(|m| {
                if m >= 0x8000 {
                    m
                } else {
                    let c = char_of(m, &lfam);
                    (u32::from(c.class) << 12) | (u32::from(c.fam.0) << 8) | u32::from(c.ch)
                }
            })
            .collect();
        let delcode = delcode
            .into_iter()
            .map(|d| {
                if d < 0 {
                    d
                } else {
                    let x = delim_of(0, u32::try_from(d).unwrap_or(0), &lfam);
                    i32::try_from(
                        (u32::from(x.small_fam.0) << 20)
                            | (u32::from(x.small_ch) << 12)
                            | (u32::from(x.large_fam.0) << 8)
                            | u32::from(x.large_ch),
                    )
                    .unwrap_or(-1)
                }
            })
            .collect();
        Setup {
            name,
            probe,
            fams: lf.fams,
            bold,
            alphabets,
            sizes,
            fonts,
            afonts,
            dimens,
            shapes,
            idents,
            params,
            joinrel,
            root,
            sqrt_kern,
            psnfss_hbar,
            hbar_kerns,
            mathcode,
            delcode,
            syms,
        }
    }

    /// The math sizes for text size `text`: the probe's row, or the kernel's
    /// `\DeclareMathSizes` when the probe has none.
    pub fn math_sizes(&self, text: Scaled) -> [Scaled; 3] {
        self.sizes
            .iter()
            .find(|r| r.0 == text)
            .map_or_else(|| crate::fonts::math_sizes(text), |r| r.1)
    }

    /// The font of logical family `fam` at math size `size`: the probe's, or
    /// (a size the probe did not record) its font at the nearest size, loaded
    /// at `size`.
    pub fn font(&self, fam: Fam, size: Scaled) -> Option<FontSpec> {
        let src = self.fams.get(usize::from(fam.0))?.as_ref()?;
        let pick = |exact: Option<&FontSpec>, all: Vec<(Scaled, &FontSpec)>| {
            exact.cloned().or_else(|| {
                all.into_iter()
                    .min_by_key(|(s, _)| (s.0 - size.0).abs())
                    .map(|(_, f)| FontSpec {
                        at: Some(size),
                        ..f.clone()
                    })
            })
        };
        match src {
            Source::Sym { phys, bold } => pick(
                self.fonts.get(&(*phys, *bold, size)),
                self.fonts
                    .iter()
                    .filter(|(k, _)| k.0 == *phys && k.1 == *bold)
                    .map(|(k, f)| (k.2, f))
                    .collect(),
            ),
            Source::Shape(sh) => pick(
                self.afonts.get(&(sh.clone(), size)),
                self.afonts
                    .iter()
                    .filter(|(k, _)| k.0 == *sh)
                    .map(|(k, f)| (k.1, f))
                    .collect(),
            ),
            Source::Cm(f) => {
                let (tfm, at) = crate::fonts::font_for(*f, size, true);
                Some(FontSpec {
                    tfm: tfm.to_owned(),
                    at: Some(at),
                    skew: -1,
                })
            }
        }
    }

    /// The `\fontdimen` parameters pdflatex has for `tfm` at `at` (family 2
    /// and 3 fonts only), 1-based.
    pub fn dimens(&self, tfm: &str, at: Option<Scaled>) -> Option<&[Scaled]> {
        self.dimens.get(&(tfm.to_owned(), at)).map(Vec::as_slice)
    }

    /// The family of math alphabet `name` (`mathbf`, `mathcal`, ...).
    pub fn alphabet(&self, name: &str) -> Option<Fam> {
        self.alphabets.iter().find(|a| a.0 == name).map(|a| a.1)
    }

    /// The definition of symbol command `name`.
    pub fn command(&self, name: &str) -> Option<Entry> {
        self.syms
            .binary_search_by(|(n, _)| n.as_str().cmp(name))
            .ok()
            .map(|i| self.syms[i].1)
    }

    /// The mathcode of `c` (`None`: math-active, `"8000`).
    pub fn mathcode(&self, c: char) -> Option<MathChar> {
        let m = *self.mathcode.get(c as usize)?;
        (m < 0x8000).then(|| MathChar {
            class: u8::try_from(m >> 12).unwrap_or(0),
            fam: Fam(u8::try_from((m >> 8) & 0xF).unwrap_or(0)),
            ch: u8::try_from(m & 0xFF).unwrap_or(0),
        })
    }

    /// The delcode of `c` (`None`: not a delimiter).
    pub fn delcode(&self, c: char) -> Option<DelimCode> {
        let d = *self.delcode.get(c as usize)?;
        let d = u32::try_from(d).ok()?;
        let class = self.mathcode(c).map_or(0, |m| m.class);
        Some(DelimCode {
            class,
            small_fam: Fam(u8::try_from((d >> 20) & 0xF).unwrap_or(0)),
            small_ch: u8::try_from((d >> 12) & 0xFF).unwrap_or(0),
            large_fam: Fam(u8::try_from((d >> 8) & 0xF).unwrap_or(0)),
            large_ch: u8::try_from(d & 0xFF).unwrap_or(0),
        })
    }

    /// All symbol command names.
    pub fn command_names(&self) -> impl Iterator<Item = &str> {
        self.syms.iter().map(|(n, _)| n.as_str())
    }

    /// The font NFSS gave the identifier `ident` (`OT1/ptm/b/n/10`), if an
    /// alphabet font has it (for the oracle).
    pub fn font_of_ident(&self, ident: &str) -> Option<&FontSpec> {
        self.idents.get(ident)
    }

    /// The setup's value of math parameter `name` (`thinmuskip`, ...), as
    /// TeX prints it.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|p| p.0 == name)
            .map(|p| p.1.as_str())
    }

    /// The NFSS shape (`OML/ntxmi/m/it`) of logical family `fam`'s fonts, for
    /// matching pdflatex's `\showbox` font names (the oracle).
    pub fn shape(&self, fam: Fam) -> Option<&str> {
        match self.fams.get(usize::from(fam.0))?.as_ref()? {
            Source::Sym { phys, bold } => self.shapes.get(&(*phys, *bold)).map(String::as_str),
            Source::Shape(s) => Some(s),
            Source::Cm(_) => None,
        }
    }
}

/// `"cfxx` with TeX's family number → a [`MathChar`] with the logical one.
fn char_of(h: u32, lfam: &dyn Fn(u32) -> Fam) -> MathChar {
    MathChar {
        class: u8::try_from((h >> 12) & 0x7).unwrap_or(0),
        fam: lfam((h >> 8) & 0xF),
        ch: u8::try_from(h & 0xFF).unwrap_or(0),
    }
}

/// A 24-bit delimiter code `"fccFCC` → a [`DelimCode`] (logical families).
fn delim_of(class: u32, d: u32, lfam: &dyn Fn(u32) -> Fam) -> DelimCode {
    let small_ch = u8::try_from((d >> 12) & 0xFF).unwrap_or(0);
    let large_ch = u8::try_from(d & 0xFF).unwrap_or(0);
    let sf = (d >> 20) & 0xF;
    let lf = (d >> 8) & 0xF;
    DelimCode {
        class: u8::try_from(class).unwrap_or(0),
        // (0, 0) stays "none", whatever logical number family 0 has
        small_fam: if sf == 0 && small_ch == 0 {
            Fam(0)
        } else {
            lfam(sf)
        },
        small_ch,
        large_fam: if lf == 0 && large_ch == 0 {
            Fam(0)
        } else {
            lfam(lf)
        },
        large_ch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_5_setups_parse() {
        for n in names() {
            let s = by_name(n).expect("setup");
            assert!(!s.sizes.is_empty(), "{n}: sizes");
            assert!(s.command("alpha").is_some(), "{n}: \\alpha");
            for f in 0..4u8 {
                assert!(
                    s.font(Fam(f), Scaled::pt(10)).is_some(),
                    "{n}: family {f} at 10pt"
                );
            }
            assert!(s.alphabet("mathbf").is_some(), "{n}: \\mathbf");
        }
    }

    #[test]
    fn s6_5_newtx_setup_follows_newtxmath() {
        let s = by_name("newtx").expect("newtx");
        // \DeclareMathSizes{10}{10}{7.3}{5.5}
        assert_eq!(
            s.math_sizes(Scaled::pt(10)),
            [
                Scaled::pt(10),
                Scaled::from_decimal(7, "3"),
                Scaled::from_decimal(5, "5")
            ]
        );
        let mi = s.font(Fam::MI, Scaled::pt(10)).expect("letters");
        assert_eq!(mi.tfm, "ntxmi");
        assert_eq!(mi.skew, 127);
        // \neq is one glyph of lettersA
        let neq = s.command("neq").expect("neq");
        assert!(neq.direct);
        let Def::Sym(m) = neq.def else {
            panic!("{neq:?}")
        };
        assert_eq!((m.class, m.ch), (3, 0x3C));
        assert_eq!(s.alphabet("mathfrak"), Some(m.fam));
        // \sum = \DOTSI\sumop\slimits@
        let sum = s.command("sum").expect("sum");
        assert!(!sum.direct);
        assert_eq!(sum.limits, Some(Limits::Normal));
        assert_eq!(s.bold[1], Fam::BMI);
    }
}
