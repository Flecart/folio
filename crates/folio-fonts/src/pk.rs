//! Packed bitmap fonts (`.pk`; SPEC §8.2), as documented in `pktype.web` (the PK
//! format): a preamble, then one packet per character whose flag byte selects the short,
//! extended short or long preamble form and the raster encoding: run counts packed into
//! nybbles with repeat counts (`dyn_f` < 14), or a raw bitmap (`dyn_f` = 14).

use std::fmt;

/// Why a PK file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PkError {
    /// No PK preamble (247, 89).
    BadPreamble,
    /// The file ends inside a packet.
    Truncated,
    /// An unknown command byte.
    BadCommand(u8),
}

impl fmt::Display for PkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PkError::BadPreamble => f.write_str("not a PK file"),
            PkError::Truncated => f.write_str("truncated PK file"),
            PkError::BadCommand(c) => write!(f, "unknown PK command {c}"),
        }
    }
}

impl std::error::Error for PkError {}

/// One character's bitmap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkChar {
    /// The character code.
    pub code: u32,
    /// The TFM width (a `fix_word`, in design-size units of 2^-20).
    pub tfm_width: i32,
    /// The horizontal escapement in pixels, times 2^16.
    pub dx: i32,
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
    /// Horizontal offset of the reference point from the left of the bitmap.
    pub hoff: i32,
    /// Vertical offset of the reference point from the top row of the bitmap.
    pub voff: i32,
    /// Rows from the top, each `(width + 7) / 8` bytes, most significant bit first,
    /// 1 = black.
    pub rows: Vec<u8>,
}

/// A PK font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkFont {
    /// The design size (a `fix_word`, points × 2^20).
    pub design_size: i32,
    /// Horizontal pixels per point, × 2^16.
    pub hppp: i32,
    /// The characters, in file order.
    pub chars: Vec<PkChar>,
}

impl PkFont {
    /// The resolution in dots per inch (`hppp × 72.27 / 2^16`).
    pub fn dpi(&self) -> f64 {
        f64::from(self.hppp) * 72.27 / 65536.0
    }

    /// The character `code`.
    pub fn char(&self, code: u32) -> Option<&PkChar> {
        self.chars.iter().find(|c| c.code == code)
    }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn u(&mut self, n: usize) -> Result<u32, PkError> {
        let s = self.b.get(self.i..self.i + n).ok_or(PkError::Truncated)?;
        self.i += n;
        Ok(s.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x)))
    }
    fn s(&mut self, n: usize) -> Result<i32, PkError> {
        let v = self.u(n)?;
        let shift = 32 - 8 * n as u32;
        Ok(((v << shift) as i32) >> shift)
    }
}

/// Reads the nybbles of a packed raster.
struct Nybbles<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Nybbles<'_> {
    fn get(&mut self) -> u32 {
        let byte = self.b.get(self.pos / 2).copied().unwrap_or(0);
        let v = if self.pos % 2 == 0 {
            byte >> 4
        } else {
            byte & 15
        };
        self.pos += 1;
        u32::from(v)
    }

    /// `pk_packed_num`: a run count, setting `repeat` for repeat counts.
    fn packed(&mut self, dyn_f: u32, repeat: &mut u32, depth: u32) -> u32 {
        let i = self.get();
        if i == 0 {
            let mut j = 0;
            let mut k;
            loop {
                k = self.get();
                j += 1;
                if k != 0 || j > 8 {
                    break;
                }
            }
            let mut v = k;
            for _ in 0..j {
                v = v * 16 + self.get();
            }
            v.wrapping_sub(15).wrapping_add((13 - dyn_f) * 16 + dyn_f)
        } else if i <= dyn_f {
            i
        } else if i < 14 {
            (i - dyn_f - 1) * 16 + self.get() + dyn_f + 1
        } else {
            if depth > 2 {
                return 0;
            }
            *repeat = if i == 14 {
                self.packed(dyn_f, repeat, depth + 1)
            } else {
                1
            };
            self.packed(dyn_f, repeat, depth + 1)
        }
    }
}

#[allow(clippy::many_single_char_names)] // w, h, x, y as in the PK format
fn unpack(raster: &[u8], w: u32, h: u32, dyn_f: u32, black: bool) -> Vec<u8> {
    let stride = w.div_ceil(8) as usize;
    let mut rows = vec![0u8; stride * h as usize];
    if w == 0 || h == 0 {
        return rows;
    }
    if dyn_f == 14 {
        // a raw bitmap, rows not padded
        for y in 0..h as usize {
            for x in 0..w as usize {
                let bit = y * w as usize + x;
                if raster
                    .get(bit / 8)
                    .is_some_and(|b| b & (0x80 >> (bit % 8)) != 0)
                {
                    rows[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        return rows;
    }
    let mut n = Nybbles { b: raster, pos: 0 };
    let mut color = black;
    let mut row = vec![false; w as usize];
    let (mut x, mut y) = (0usize, 0usize);
    let mut repeat = 0u32;
    let total_nybbles = raster.len() * 2;
    while y < h as usize && n.pos <= total_nybbles {
        let mut count = n.packed(dyn_f, &mut repeat, 0);
        while count > 0 && y < h as usize {
            let take = (count as usize).min(w as usize - x);
            for c in &mut row[x..x + take] {
                *c = color;
            }
            x += take;
            count -= take as u32;
            if x == w as usize {
                // the row is complete: write it and its repeats
                for _ in 0..=repeat {
                    if y >= h as usize {
                        break;
                    }
                    for (k, &on) in row.iter().enumerate() {
                        if on {
                            rows[y * stride + k / 8] |= 0x80 >> (k % 8);
                        }
                    }
                    y += 1;
                }
                repeat = 0;
                x = 0;
            }
        }
        color = !color;
    }
    rows
}

/// Parses a PK file.
#[allow(clippy::many_single_char_names)] // the PK format's field names
pub fn parse(b: &[u8]) -> Result<PkFont, PkError> {
    let mut r = Reader { b, i: 0 };
    if r.u(1)? != 247 || r.u(1)? != 89 {
        return Err(PkError::BadPreamble);
    }
    let k = r.u(1)? as usize;
    r.i += k;
    let design_size = r.s(4)?;
    let _checksum = r.u(4)?;
    let hppp = r.s(4)?;
    let _vppp = r.s(4)?;
    let mut chars = Vec::new();
    loop {
        let flag = r.u(1)?;
        match flag {
            240..=243 => {
                let n = r.u((flag - 239) as usize)? as usize;
                r.i += n;
            }
            244 => r.i += 4,
            245 => break,
            246 => {}
            247..=255 => return Err(PkError::BadCommand(flag as u8)),
            _ => {
                let dyn_f = flag >> 4;
                let black = flag & 8 != 0;
                let (pl, code, tfm, dx, w, h, hoff, voff, head);
                match flag & 7 {
                    0..=3 => {
                        pl = ((flag & 3) << 8) + r.u(1)?;
                        code = r.u(1)?;
                        tfm = r.s(3)?;
                        dx = (r.u(1)? as i32) << 16;
                        w = r.u(1)?;
                        h = r.u(1)?;
                        hoff = r.s(1)?;
                        voff = r.s(1)?;
                        head = 8;
                    }
                    4..=6 => {
                        pl = ((flag & 3) << 16) + r.u(2)?;
                        code = r.u(1)?;
                        tfm = r.s(3)?;
                        dx = (r.u(2)? as i32) << 16;
                        w = r.u(2)?;
                        h = r.u(2)?;
                        hoff = r.s(2)?;
                        voff = r.s(2)?;
                        head = 13;
                    }
                    _ => {
                        pl = r.u(4)?;
                        code = r.u(4)?;
                        tfm = r.s(4)?;
                        dx = r.s(4)?;
                        let _dy = r.s(4)?;
                        w = r.u(4)?;
                        h = r.u(4)?;
                        hoff = r.s(4)?;
                        voff = r.s(4)?;
                        head = 28;
                    }
                }
                let len = (pl as usize).checked_sub(head).ok_or(PkError::Truncated)?;
                let raster = b.get(r.i..r.i + len).ok_or(PkError::Truncated)?;
                r.i += len;
                if w > 0x4000 || h > 0x4000 {
                    return Err(PkError::Truncated);
                }
                chars.push(PkChar {
                    code,
                    tfm_width: tfm,
                    dx,
                    width: w,
                    height: h,
                    hoff,
                    voff,
                    rows: unpack(raster, w, h, dyn_f, black),
                });
            }
        }
    }
    Ok(PkFont {
        design_size,
        hppp,
        chars,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pk(chars: &[u8]) -> Vec<u8> {
        let mut f = vec![247, 89, 0];
        f.extend_from_slice(&(10i32 << 20).to_be_bytes());
        f.extend_from_slice(&0u32.to_be_bytes());
        f.extend_from_slice(&((600.0 / 72.27 * 65536.0) as i32).to_be_bytes());
        f.extend_from_slice(&((600.0 / 72.27 * 65536.0) as i32).to_be_bytes());
        f.extend_from_slice(chars);
        f.push(245);
        f
    }

    // SPEC §8.2: a raw bitmap character (dyn_f 14).
    #[test]
    fn s8_2_pk_raw_bitmap() {
        // 3×2 bitmap 101/011, short form: flag = 14<<4, pl = 8 + 1
        let f = pk(&[0xE0, 9, 65, 0, 0, 0, 4, 3, 2, 0, 1, 0b1010_1100]);
        let p = parse(&f).expect("parses");
        assert!((p.dpi() - 600.0).abs() < 0.01);
        let c = p.char(65).expect("char");
        assert_eq!(
            (c.width, c.height, c.hoff, c.voff, c.dx),
            (3, 2, 0, 1, 4 << 16)
        );
        assert_eq!(c.rows, vec![0b1010_0000, 0b0110_0000]);
    }

    // SPEC §8.2: run counts with a repeated row.
    #[test]
    fn s8_2_pk_packed_runs() {
        // 4×3: rows 1111 (repeated twice) then 0110. dyn_f = 8, black first.
        // runs: black 4, [repeat 1] ... nybbles: 4 (black 4, ends row 0), with a
        // repeat count of 1 (15) before it; then white 1, black 2, white 1.
        // nybble stream: F 4 1 2 1 0 -> bytes F4 12 10
        let flag = (8 << 4) | 8; // dyn_f 8, black first, short form
        let f = pk(&[flag, 8 + 3, 66, 0, 0, 0, 5, 4, 3, 0, 2, 0xF4, 0x12, 0x10]);
        let p = parse(&f).expect("parses");
        let c = p.char(66).expect("char");
        assert_eq!(c.rows, vec![0xF0, 0xF0, 0x60]);
    }
}
