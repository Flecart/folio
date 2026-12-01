//! Virtual fonts (SPEC §6.4): parsing `.vf` files into per-character packets.
//!
//! A VF file gives, for each character of a virtual font, a short DVI program that
//! typesets it with characters of other ("local") fonts and rules. [`parse_vf`] reads
//! the file into a [`RawVf`] with unscaled `fix_word` dimensions; [`RawVf::scale`] turns
//! it into a [`VirtualFont`] for one font size, once the local fonts have been loaded.
//! The packets are decoded into a linear list of [`VfOp`]s: the DVI registers `w`, `x`,
//! `y`, `z` and the current font are resolved while decoding (a packet is straight-line
//! code and `pop` restores them), so the PDF writer only moves, sets glyphs and rules.
//!
//! The parser follows pdfTeX's `do_vf` (pdftex.web §707ff) and never panics: any
//! malformed input is a [`VfError`].
//!
//! Licence: GPL-2.0-or-later, not folio's MIT OR Apache-2.0: this file follows
//! pdftex.web's `do_vf` (NOTICE.md, ADR-0003).

use crate::font::FontId;
use crate::scaled::Scaled;
use crate::tfm::Scaler;
use std::fmt;

/// Why a VF file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VfError {
    /// Missing `pre` 247 / id 202.
    BadPreamble,
    /// The file ends in the middle of a command.
    Truncated,
    /// A packet uses an opcode not allowed in VF packets.
    BadOpcode(u8),
    /// A packet selects a local font that was not defined.
    UndefinedFont(u32),
    /// `pop` without `push`, or a packet ends with open `push`es.
    BadStack,
    /// A character code above 255, or a packet that is too long.
    BadChar,
    /// The file does not end with `post` (248).
    BadPostamble,
    /// A dimension is not a valid `fix_word`.
    BadDimension,
}

impl fmt::Display for VfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VfError::BadPreamble => f.write_str("bad VF preamble"),
            VfError::Truncated => f.write_str("VF file is truncated"),
            VfError::BadOpcode(o) => write!(f, "invalid DVI command {o} in a VF packet"),
            VfError::UndefinedFont(k) => write!(f, "VF packet selects undefined font {k}"),
            VfError::BadStack => f.write_str("unbalanced push/pop in a VF packet"),
            VfError::BadChar => f.write_str("bad character packet in VF file"),
            VfError::BadPostamble => f.write_str("bad VF postamble"),
            VfError::BadDimension => f.write_str("bad dimension in VF file"),
        }
    }
}

impl std::error::Error for VfError {}

/// A local font definition (`fnt_def`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VfFontDef {
    /// The external font number `k`.
    pub number: u32,
    /// TFM checksum.
    pub checksum: u32,
    /// Scaled size as a `fix_word` relative to the virtual font's size.
    pub scale: i32,
    /// Design size (`fix_word` / 16, as pdfTeX stores it).
    pub design: i32,
    /// TFM name (area and name concatenated).
    pub name: String,
}

/// One decoded packet operation. Dimensions are `fix_word`s in [`RawVf`] and scaled
/// points in [`VirtualFont`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VfOp {
    /// Typeset character `ch` of local font `font` (an index into the font list);
    /// `advance` is `true` for `set` (move right by its width), `false` for `put`.
    Char {
        /// Index of the local font.
        font: u16,
        /// Character code.
        ch: u16,
        /// `set` (true) or `put` (false).
        advance: bool,
    },
    /// A rule of `height` × `width` with its bottom-left corner at the current point;
    /// `advance` for `set_rule`.
    Rule {
        /// Height.
        height: i32,
        /// Width.
        width: i32,
        /// `set_rule` (true) or `put_rule` (false).
        advance: bool,
    },
    /// Move right.
    Right(i32),
    /// Move down.
    Down(i32),
    /// Save the position.
    Push,
    /// Restore the position.
    Pop,
    /// An `xxx` special (ignored by the PDF writer).
    Special(Vec<u8>),
}

/// A parsed, unscaled VF file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawVf {
    /// TFM checksum from the preamble.
    pub checksum: u32,
    /// Design size (`fix_word` / 16).
    pub design: i32,
    /// Local fonts in definition order; the first is the default font of every packet.
    pub fonts: Vec<VfFontDef>,
    /// Packets by character code (256 entries).
    pub packets: Vec<Option<Vec<VfOp>>>,
}

/// A virtual font at one size: local fonts loaded in a font store and scaled packets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualFont {
    /// The local fonts, indexed by [`VfOp::Char::font`].
    pub fonts: Vec<FontId>,
    /// Packets by character code (256 entries), dimensions in sp.
    pub packets: Vec<Option<Vec<VfOp>>>,
}

impl VirtualFont {
    /// The packet of character `c`, if any.
    pub fn packet(&self, c: u16) -> Option<&[VfOp]> {
        self.packets.get(usize::from(c))?.as_deref()
    }
}

/// Maximum depth of `push` (pdfTeX's `vf_stack_size`).
const VF_STACK_SIZE: usize = 100;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, VfError> {
        let b = *self.data.get(self.pos).ok_or(VfError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }
    fn bytes(&mut self, n: usize) -> Result<&[u8], VfError> {
        let end = self.pos.checked_add(n).ok_or(VfError::Truncated)?;
        let s = self.data.get(self.pos..end).ok_or(VfError::Truncated)?;
        self.pos = end;
        Ok(s)
    }
    fn unsigned(&mut self, n: usize) -> Result<u32, VfError> {
        let mut v: u32 = 0;
        for &b in self.bytes(n)? {
            v = v.wrapping_shl(8) | u32::from(b);
        }
        Ok(v)
    }
    fn signed(&mut self, n: usize) -> Result<i32, VfError> {
        let s = self.bytes(n)?;
        let mut v: i32 = i32::from(s[0] as i8);
        for &b in &s[1..] {
            v = v.wrapping_shl(8) | i32::from(b);
        }
        Ok(v)
    }
}

/// Parses a VF file.
///
/// # Errors
/// A [`VfError`] if the file is malformed.
pub fn parse_vf(data: &[u8]) -> Result<RawVf, VfError> {
    let mut r = Reader { data, pos: 0 };
    if r.byte()? != 247 || r.byte()? != 202 {
        return Err(VfError::BadPreamble);
    }
    let k = usize::from(r.byte()?);
    r.bytes(k)?;
    let checksum = r.unsigned(4)?;
    let design = r.signed(4)? / 16;
    let mut fonts = Vec::new();
    let mut cmd = r.byte()?;
    while (243..=246).contains(&cmd) {
        let number = r.unsigned(usize::from(cmd - 242))?;
        let checksum = r.unsigned(4)?;
        let scale = r.signed(4)?;
        let design = r.signed(4)? / 16;
        let a = usize::from(r.byte()?);
        let l = usize::from(r.byte()?);
        let name = String::from_utf8_lossy(r.bytes(a + l)?).into_owned();
        fonts.push(VfFontDef {
            number,
            checksum,
            scale,
            design,
            name,
        });
        cmd = r.byte()?;
    }
    let mut packets: Vec<Option<Vec<VfOp>>> = vec![None; 256];
    while cmd <= 242 {
        let (len, cc) = if cmd == 242 {
            let len = r.unsigned(4)?;
            let cc = r.unsigned(4)?;
            r.signed(4)?; // keep: tfm width
            (len, cc)
        } else {
            let cc = u32::from(r.byte()?);
            r.unsigned(3)?; // keep: tfm width
            (u32::from(cmd), cc)
        };
        if cc > 255 || len > 10_000 {
            return Err(VfError::BadChar);
        }
        let body = r.bytes(len as usize)?;
        let ops = decode_packet(body, &fonts)?;
        packets[cc as usize] = Some(ops);
        cmd = r.byte()?;
    }
    if cmd != 248 {
        return Err(VfError::BadPostamble);
    }
    Ok(RawVf {
        checksum,
        design,
        fonts,
        packets,
    })
}

/// Decodes one packet, resolving `w`/`x`/`y`/`z` and font selection.
#[allow(clippy::too_many_lines)]
fn decode_packet(body: &[u8], fonts: &[VfFontDef]) -> Result<Vec<VfOp>, VfError> {
    let mut r = Reader { data: body, pos: 0 };
    let mut ops = Vec::new();
    let mut font: u16 = 0;
    let mut reg = [0i32; 4];
    let mut stack: Vec<[i32; 4]> = Vec::new();
    let select = |k: u32| -> Result<u16, VfError> {
        fonts
            .iter()
            .position(|d| d.number == k)
            .and_then(|i| u16::try_from(i).ok())
            .ok_or(VfError::UndefinedFont(k))
    };
    let need_font = |font: u16| -> Result<(), VfError> {
        if usize::from(font) < fonts.len() {
            Ok(())
        } else {
            Err(VfError::UndefinedFont(0))
        }
    };
    while r.pos < body.len() {
        let cmd = r.byte()?;
        match cmd {
            0..=127 => {
                need_font(font)?;
                ops.push(VfOp::Char {
                    font,
                    ch: u16::from(cmd),
                    advance: true,
                });
            }
            128..=131 | 133..=136 => {
                let set = cmd <= 131;
                let n = usize::from(if set { cmd - 127 } else { cmd - 132 });
                let c = r.unsigned(n)?;
                let ch = u16::try_from(c)
                    .ok()
                    .filter(|&c| c < 256)
                    .ok_or(VfError::BadChar)?;
                need_font(font)?;
                ops.push(VfOp::Char {
                    font,
                    ch,
                    advance: set,
                });
            }
            132 | 137 => {
                let height = r.signed(4)?;
                let width = r.signed(4)?;
                ops.push(VfOp::Rule {
                    height,
                    width,
                    advance: cmd == 132,
                });
            }
            138 => {}
            141 => {
                if stack.len() >= VF_STACK_SIZE {
                    return Err(VfError::BadStack);
                }
                stack.push(reg);
                ops.push(VfOp::Push);
            }
            142 => {
                reg = stack.pop().ok_or(VfError::BadStack)?;
                ops.push(VfOp::Pop);
            }
            143..=146 => ops.push(VfOp::Right(r.signed(usize::from(cmd - 142))?)),
            147..=151 => {
                if cmd > 147 {
                    reg[0] = r.signed(usize::from(cmd - 147))?;
                }
                ops.push(VfOp::Right(reg[0]));
            }
            152..=156 => {
                if cmd > 152 {
                    reg[1] = r.signed(usize::from(cmd - 152))?;
                }
                ops.push(VfOp::Right(reg[1]));
            }
            157..=160 => ops.push(VfOp::Down(r.signed(usize::from(cmd - 156))?)),
            161..=165 => {
                if cmd > 161 {
                    reg[2] = r.signed(usize::from(cmd - 161))?;
                }
                ops.push(VfOp::Down(reg[2]));
            }
            166..=170 => {
                if cmd > 166 {
                    reg[3] = r.signed(usize::from(cmd - 166))?;
                }
                ops.push(VfOp::Down(reg[3]));
            }
            171..=234 => font = select(u32::from(cmd - 171))?,
            235..=238 => font = select(r.unsigned(usize::from(cmd - 234))?)?,
            239..=242 => {
                let n = r.unsigned(usize::from(cmd - 238))?;
                if n > 10_000 {
                    return Err(VfError::BadChar);
                }
                ops.push(VfOp::Special(r.bytes(n as usize)?.to_vec()));
            }
            _ => return Err(VfError::BadOpcode(cmd)),
        }
    }
    if !stack.is_empty() {
        return Err(VfError::BadStack);
    }
    Ok(ops)
}

impl RawVf {
    /// The sizes (sp) at which the local fonts are loaded for a virtual font of size
    /// `size`: `store_scaled(s, size)`.
    ///
    /// # Errors
    /// [`VfError::BadDimension`] if a scale is not a valid `fix_word`.
    pub fn font_sizes(&self, size: Scaled) -> Result<Vec<Scaled>, VfError> {
        let sc = Scaler::new(size.0);
        self.fonts
            .iter()
            .map(|d| sc.scale_signed(d.scale).map_err(|_| VfError::BadDimension))
            .collect()
    }

    /// Scales the packets to `size` with the local fonts `fonts` (in definition order).
    ///
    /// # Errors
    /// [`VfError::BadDimension`] if a dimension is not a valid `fix_word`.
    pub fn scale(&self, size: Scaled, fonts: Vec<FontId>) -> Result<VirtualFont, VfError> {
        let sc = Scaler::new(size.0);
        let s = |v: i32| -> Result<i32, VfError> {
            sc.scale_signed(v)
                .map(|x| x.0)
                .map_err(|_| VfError::BadDimension)
        };
        let mut packets = Vec::with_capacity(256);
        for p in &self.packets {
            let Some(ops) = p else {
                packets.push(None);
                continue;
            };
            let mut out = Vec::with_capacity(ops.len());
            for op in ops {
                out.push(match op {
                    VfOp::Rule {
                        height,
                        width,
                        advance,
                    } => VfOp::Rule {
                        height: s(*height)?,
                        width: s(*width)?,
                        advance: *advance,
                    },
                    VfOp::Right(d) => VfOp::Right(s(*d)?),
                    VfOp::Down(d) => VfOp::Down(s(*d)?),
                    o => o.clone(),
                });
            }
            packets.push(Some(out));
        }
        Ok(VirtualFont { fonts, packets })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small VF: one local font `cmr10` at 1.0, char 65 = push, right 1/8 (1.25pt at 10pt),
    /// `set_char` 66, pop, w1 -1, w0, `fnt_num_0`, set1 67, `set_rule`.
    fn sample() -> Vec<u8> {
        let mut v = vec![247, 202, 0];
        v.extend_from_slice(&[0, 0, 0, 0]); // keep: checksum
        v.extend_from_slice(&(10i32 << 20).to_be_bytes()); // keep: design 10pt (fix_word * 16)
                                                           // keep: fnt_def1 0
        v.extend_from_slice(&[243, 0, 0, 0, 0, 0]);
        v.extend_from_slice(&(1i32 << 20).to_be_bytes());
        v.extend_from_slice(&(10i32 << 20).to_be_bytes());
        v.extend_from_slice(&[0, 5]);
        v.extend_from_slice(b"cmr10");
        let eighth = (1i32 << 20) / 8; // keep: 1/8: exact at 10pt (1.25pt)
        let mut p = vec![141, 146];
        p.extend_from_slice(&eighth.to_be_bytes());
        p.extend_from_slice(&[66, 142, 148, 0xff, 147, 171, 128, 67, 132]);
        p.extend_from_slice(&eighth.to_be_bytes());
        p.extend_from_slice(&eighth.to_be_bytes());
        v.push(u8::try_from(p.len()).unwrap_or(0));
        v.push(65);
        v.extend_from_slice(&[0, 0, 0]);
        v.extend_from_slice(&p);
        v.push(248);
        v
    }

    // SPEC §6.4: VF packets decode into ops with registers resolved.
    #[test]
    fn s6_4_vf_parse_and_scale() {
        let raw = parse_vf(&sample()).expect("valid VF");
        assert_eq!(raw.fonts.len(), 1);
        assert_eq!(raw.fonts[0].name, "cmr10");
        let ops = raw.packets[65].as_ref().expect("packet");
        assert_eq!(ops[0], VfOp::Push);
        assert_eq!(
            ops[2],
            VfOp::Char {
                font: 0,
                ch: 66,
                advance: true
            }
        );
        assert_eq!(ops[4], VfOp::Right(-1));
        assert_eq!(ops[5], VfOp::Right(-1));
        let v = raw.scale(Scaled::pt(10), vec![FontId(3)]).expect("scaled");
        let ops = v.packet(65).expect("packet");
        assert_eq!(ops[1], VfOp::Right(81_920));
        assert!(matches!(ops[7], VfOp::Rule { height, width, advance: true }
            if height == 81_920 && width == 81_920));
        assert_eq!(raw.font_sizes(Scaled::pt(10)), Ok(vec![Scaled::pt(10)]));
    }

    // SPEC §6.4: malformed VFs are errors.
    #[test]
    fn s6_4_vf_malformed() {
        assert_eq!(parse_vf(&[]), Err(VfError::Truncated));
        assert_eq!(parse_vf(&[1, 2, 3]), Err(VfError::BadPreamble));
        let mut v = sample();
        v.truncate(v.len() - 3);
        assert!(parse_vf(&v).is_err());
        let mut v = sample();
        // keep: replace the pop (142) by a nop: unbalanced push
        if let Some(i) = v.iter().rposition(|&b| b == 142) {
            v[i] = 138;
        }
        assert_eq!(parse_vf(&v), Err(VfError::BadStack));
    }
}
