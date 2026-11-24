//! TeX font metric (TFM) files (SPEC §6.4; TeX: The Program §539–§576).
//!
//! [`parse_tfm`] validates a TFM file with the same checks as TeX's
//! `read_font_info` and scales every dimension to the requested size with
//! TeX's exact `store_scaled` arithmetic. It never panics, whatever the input.

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::font::{CharMetrics, Font, LigKern, Tag};
use crate::scaled::{Scaled, UNITY};
use std::fmt;

/// Why a TFM file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TfmError {
    /// The file is shorter than its header says, or the header is
    /// inconsistent.
    BadHeader,
    /// A character index, table index or lig/kern instruction is out of range.
    BadTable(&'static str),
    /// A dimension is not a valid `fix_word` (|x| ≥ 16).
    BadDimension,
    /// The design size is smaller than 1pt.
    BadDesignSize,
    /// The requested size is not positive or is at least 2048pt.
    BadSize,
}

impl fmt::Display for TfmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TfmError::BadHeader => f.write_str("TFM file is bad: inconsistent header"),
            TfmError::BadTable(what) => write!(f, "TFM file is bad: invalid {what}"),
            TfmError::BadDimension => f.write_str("TFM file is bad: dimension out of range"),
            TfmError::BadDesignSize => f.write_str("TFM file is bad: design size below 1pt"),
            TfmError::BadSize => {
                f.write_str("improper font size (must be positive and below 2048pt)")
            }
        }
    }
}

impl std::error::Error for TfmError {}

/// The size at which to load a font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontSize {
    /// The design size from the TFM file.
    Design,
    /// `at` a given size.
    At(Scaled),
    /// `scaled` by `n/1000` of the design size.
    Scaled(i32),
}

/// Big-endian reader over the 32-bit words of a TFM file.
struct Words<'a>(&'a [u8]);

impl Words<'_> {
    fn word(&self, i: usize) -> Option<[u8; 4]> {
        let s = self.0.get(4 * i..4 * i + 4)?;
        Some([s[0], s[1], s[2], s[3]])
    }
    fn halves(&self, i: usize) -> Option<(usize, usize)> {
        let w = self.word(i)?;
        Some((
            usize::from(w[0]) << 8 | usize::from(w[1]),
            usize::from(w[2]) << 8 | usize::from(w[3]),
        ))
    }
}

/// TeX's `store_scaled` (§571–§572): scales a `fix_word` to size `z`.
pub(crate) struct Scaler {
    z: i32,
    alpha: i32,
    beta: i32,
}

impl Scaler {
    pub(crate) fn new(size: i32) -> Scaler {
        let mut z = size;
        let mut alpha = 16;
        while z >= 0o40_000_000 {
            z /= 2;
            alpha += alpha;
        }
        let beta = 256 / alpha;
        Scaler {
            z,
            alpha: alpha * z,
            beta,
        }
    }

    /// Scales a `fix_word` given as a signed 32-bit value (VF packets, §6.4).
    pub(crate) fn scale_signed(&self, v: i32) -> Result<Scaled, TfmError> {
        self.scale(v.to_be_bytes())
    }

    pub(crate) fn scale(&self, w: [u8; 4]) -> Result<Scaled, TfmError> {
        let [a, b, c, d] = w.map(i32::from);
        let z = self.z;
        let sw = (((((d * z) / 0o400) + (c * z)) / 0o400) + (b * z)) / self.beta;
        match a {
            0 => Ok(Scaled(sw)),
            255 => Ok(Scaled(sw - self.alpha)),
            _ => Err(TfmError::BadDimension),
        }
    }
}

/// Parses and scales a TFM file. `name` is the font name to record.
pub fn parse_tfm(name: &str, data: &[u8], size: FontSize) -> Result<Font, TfmError> {
    let w = Words(data);
    let (lf, lh) = w.halves(0).ok_or(TfmError::BadHeader)?;
    let (bc, ec) = w.halves(1).ok_or(TfmError::BadHeader)?;
    let (nw, nh) = w.halves(2).ok_or(TfmError::BadHeader)?;
    let (nd, ni) = w.halves(3).ok_or(TfmError::BadHeader)?;
    let (nl, nk) = w.halves(4).ok_or(TfmError::BadHeader)?;
    let (ne, np) = w.halves(5).ok_or(TfmError::BadHeader)?;
    // keep: §565
    if lf * 4 > data.len() || lh < 2 || bc > ec + 1 || ec > 255 || ne > 256 {
        return Err(TfmError::BadHeader);
    }
    let (bc, ec) = if bc > 255 { (1, 0) } else { (bc, ec) };
    let nchars = ec + 1 - bc;
    if lf != 6 + lh + nchars + nw + nh + nd + ni + nl + nk + ne + np
        || nw == 0
        || nh == 0
        || nd == 0
        || ni == 0
    {
        return Err(TfmError::BadHeader);
    }
    let char_base = 6 + lh;
    let width_base = char_base + nchars;
    let height_base = width_base + nw;
    let depth_base = height_base + nh;
    let italic_base = depth_base + nd;
    let lig_base = italic_base + ni;
    let kern_base = lig_base + nl;
    let exten_base = kern_base + nk;
    let param_base = exten_base + ne;

    // keep: §568: header
    let checksum = u32::from_be_bytes(w.word(6).ok_or(TfmError::BadHeader)?);
    let ds = w.word(7).ok_or(TfmError::BadHeader)?;
    if ds[0] > 127 {
        return Err(TfmError::BadDesignSize);
    }
    let design = (i32::from(ds[0]) << 16 | i32::from(ds[1]) << 8 | i32::from(ds[2])) * 16
        + i32::from(ds[3] >> 4);
    if design < UNITY {
        return Err(TfmError::BadDesignSize);
    }
    let at = match size {
        FontSize::Design => design,
        FontSize::At(s) => s.0,
        FontSize::Scaled(n) => {
            if n <= 0 || n > 32768 {
                return Err(TfmError::BadSize);
            }
            Scaled(design).xn_over_d(n, 1000).0
        }
    };
    if at <= 0 || at >= 0o1_000_000_000 {
        return Err(TfmError::BadSize);
    }
    let sc = Scaler::new(at);
    let table = |base: usize, n: usize, what: &'static str| -> Result<Vec<Scaled>, TfmError> {
        (0..n)
            .map(|i| {
                w.word(base + i)
                    .ok_or(TfmError::BadTable(what))
                    .and_then(|x| sc.scale(x))
            })
            .collect()
    };
    let widths = table(width_base, nw, "width table")?;
    let heights = table(height_base, nh, "height table")?;
    let depths = table(depth_base, nd, "depth table")?;
    let italics = table(italic_base, ni, "italic table")?;
    // keep: §571: the first entry of each table must be zero
    if widths[0] != Scaled::ZERO
        || heights[0] != Scaled::ZERO
        || depths[0] != Scaled::ZERO
        || italics[0] != Scaled::ZERO
    {
        return Err(TfmError::BadTable("dimension table (entry 0 must be zero)"));
    }
    // keep: §566: char_info
    let mut raw_info = vec![[0u8; 4]; 256];
    for (i, c) in (bc..=ec).enumerate() {
        raw_info[c] = w.word(char_base + i).ok_or(TfmError::BadHeader)?;
    }
    let exists = |c: usize| (bc..=ec).contains(&c) && raw_info[c][0] > 0;
    let mut chars: Vec<Option<CharMetrics>> = vec![None; 256];
    for c in bc..=ec {
        let [wi, hd, it, rem] = raw_info[c];
        if wi == 0 {
            continue;
        }
        let (wi, hi, di, ii) = (
            usize::from(wi),
            usize::from(hd >> 4),
            usize::from(hd & 15),
            usize::from(it >> 2),
        );
        if wi >= nw || hi >= nh || di >= nd || ii >= ni {
            return Err(TfmError::BadTable("char_info"));
        }
        let tag = match it & 3 {
            0 => Tag::None,
            1 => {
                if usize::from(rem) >= nl {
                    return Err(TfmError::BadTable("lig/kern start"));
                }
                Tag::LigKern(u16::from(rem))
            }
            2 => {
                if !exists(usize::from(rem)) {
                    return Err(TfmError::BadTable("charlist successor"));
                }
                Tag::List(rem)
            }
            _ => {
                if usize::from(rem) >= ne {
                    return Err(TfmError::BadTable("extensible index"));
                }
                Tag::Ext(rem)
            }
        };
        chars[c] = Some(CharMetrics {
            width: widths[wi],
            height: heights[hi],
            depth: depths[di],
            italic: italics[ii],
            tag,
        });
    }
    // keep: §570: lig/kern program
    let mut lig_kern = Vec::with_capacity(nl);
    let mut bchar: u16 = 256;
    let mut bchar_label: Option<usize> = None;
    for k in 0..nl {
        let [a, b, c, d] = w.word(lig_base + k).ok_or(TfmError::BadHeader)?;
        if a > 128 {
            if 256 * usize::from(c) + usize::from(d) >= nl {
                return Err(TfmError::BadTable("lig/kern restart"));
            }
            if a == 255 && k == 0 {
                bchar = u16::from(b);
            }
        } else {
            if u16::from(b) != bchar && !exists(usize::from(b)) {
                return Err(TfmError::BadTable("lig/kern next char"));
            }
            if c < 128 {
                if !exists(usize::from(d)) {
                    return Err(TfmError::BadTable("ligature character"));
                }
            } else if 256 * usize::from(c - 128) + usize::from(d) >= nk {
                return Err(TfmError::BadTable("kern index"));
            }
            if a < 128 && k + usize::from(a) + 1 >= nl {
                return Err(TfmError::BadTable("lig/kern skip"));
            }
        }
        if k == nl - 1 && a == 255 {
            bchar_label = Some(256 * usize::from(c) + usize::from(d));
        }
        lig_kern.push(LigKern {
            skip: a,
            next: b,
            op: c,
            rem: d,
        });
    }
    // keep: Restart pointers of characters' programs must be valid too.
    for m in chars.iter().flatten() {
        if let Tag::LigKern(start) = m.tag {
            let i = lig_kern[usize::from(start)];
            if i.skip > 128 && 256 * usize::from(i.op) + usize::from(i.rem) >= nl {
                return Err(TfmError::BadTable("lig/kern restart"));
            }
        }
    }
    let kerns = table(kern_base, nk, "kern table")?;
    // keep: §573: extensible recipes
    let mut exten = Vec::with_capacity(ne);
    for k in 0..ne {
        let r = w.word(exten_base + k).ok_or(TfmError::BadHeader)?;
        for (i, &part) in r.iter().enumerate() {
            if (i == 3 || part != 0) && !exists(usize::from(part)) {
                return Err(TfmError::BadTable("extensible recipe"));
            }
        }
        exten.push(r);
    }
    // keep: §575: parameters; the slant is a pure number
    let mut params = vec![Scaled::ZERO; np.max(7) + 1];
    #[allow(clippy::needless_range_loop)] // keep: k is the TFM parameter number
    for k in 1..=np {
        let x = w.word(param_base + k - 1).ok_or(TfmError::BadHeader)?;
        params[k] = if k == 1 {
            let sw = i32::from_be_bytes([x[0], x[1], x[2], x[3]]);
            Scaled(sw >> 4)
        } else {
            sc.scale(x)?
        };
    }
    let bchar_label = bchar_label.filter(|&l| l < nl);
    let false_bchar = if bchar < 256 && exists(usize::from(bchar)) {
        256
    } else {
        bchar
    };
    Ok(Font {
        name: name.to_string(),
        size: Scaled(at),
        design_size: Scaled(design),
        checksum,
        bc: bc as u16,
        ec: ec as u16,
        chars,
        lig_kern,
        kerns,
        exten,
        params,
        bchar,
        false_bchar,
        bchar_label,
        hyphen_char: i32::from(b'-'),
        skew_char: -1,
        vf: None,
        mt: None,
        expand: 0,
        expand_of: None,
    })
}
