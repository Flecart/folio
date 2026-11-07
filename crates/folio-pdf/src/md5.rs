//! MD5 (RFC 1321) for the file `/ID` (SPEC §8). Whole blocks are hashed
//! straight from the input slices, so hashing a file with megabytes of
//! image data costs a few milliseconds.

/// `floor(|sin(i + 1)| × 2^32)`.
const K: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

/// An incremental MD5 hasher.
#[derive(Clone, Debug)]
pub(crate) struct Md5 {
    state: [u32; 4],
    len: u64,
    buf: [u8; 64],
    nbuf: usize,
}

impl Md5 {
    pub fn new() -> Md5 {
        Md5 {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            len: 0,
            buf: [0; 64],
            nbuf: 0,
        }
    }

    #[allow(clippy::many_single_char_names)] // RFC 1321's names
    fn block(state: &mut [u32; 4], b: &[u8]) {
        let mut m = [0u32; 16];
        for (w, c) in m.iter_mut().zip(b.chunks_exact(4)) {
            *w = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        let [mut a, mut bb, mut c, mut d] = *state;
        // the 64 steps written out (RFC 1321 §3.4), so that every step's function,
        // message word, constant and rotation are known at compile time
        macro_rules! step {
            ($a:ident, $b:ident, $c:ident, $d:ident, $f:expr, $g:literal, $i:literal, $s:literal) => {
                $a = $b.wrapping_add(
                    $a.wrapping_add($f)
                        .wrapping_add(K[$i])
                        .wrapping_add(m[$g])
                        .rotate_left($s),
                );
            };
        }
        step!(a, bb, c, d, (bb & c) | (!bb & d), 0, 0, 7);
        step!(d, a, bb, c, (a & bb) | (!a & c), 1, 1, 12);
        step!(c, d, a, bb, (d & a) | (!d & bb), 2, 2, 17);
        step!(bb, c, d, a, (c & d) | (!c & a), 3, 3, 22);
        step!(a, bb, c, d, (bb & c) | (!bb & d), 4, 4, 7);
        step!(d, a, bb, c, (a & bb) | (!a & c), 5, 5, 12);
        step!(c, d, a, bb, (d & a) | (!d & bb), 6, 6, 17);
        step!(bb, c, d, a, (c & d) | (!c & a), 7, 7, 22);
        step!(a, bb, c, d, (bb & c) | (!bb & d), 8, 8, 7);
        step!(d, a, bb, c, (a & bb) | (!a & c), 9, 9, 12);
        step!(c, d, a, bb, (d & a) | (!d & bb), 10, 10, 17);
        step!(bb, c, d, a, (c & d) | (!c & a), 11, 11, 22);
        step!(a, bb, c, d, (bb & c) | (!bb & d), 12, 12, 7);
        step!(d, a, bb, c, (a & bb) | (!a & c), 13, 13, 12);
        step!(c, d, a, bb, (d & a) | (!d & bb), 14, 14, 17);
        step!(bb, c, d, a, (c & d) | (!c & a), 15, 15, 22);
        step!(a, bb, c, d, (d & bb) | (!d & c), 1, 16, 5);
        step!(d, a, bb, c, (c & a) | (!c & bb), 6, 17, 9);
        step!(c, d, a, bb, (bb & d) | (!bb & a), 11, 18, 14);
        step!(bb, c, d, a, (a & c) | (!a & d), 0, 19, 20);
        step!(a, bb, c, d, (d & bb) | (!d & c), 5, 20, 5);
        step!(d, a, bb, c, (c & a) | (!c & bb), 10, 21, 9);
        step!(c, d, a, bb, (bb & d) | (!bb & a), 15, 22, 14);
        step!(bb, c, d, a, (a & c) | (!a & d), 4, 23, 20);
        step!(a, bb, c, d, (d & bb) | (!d & c), 9, 24, 5);
        step!(d, a, bb, c, (c & a) | (!c & bb), 14, 25, 9);
        step!(c, d, a, bb, (bb & d) | (!bb & a), 3, 26, 14);
        step!(bb, c, d, a, (a & c) | (!a & d), 8, 27, 20);
        step!(a, bb, c, d, (d & bb) | (!d & c), 13, 28, 5);
        step!(d, a, bb, c, (c & a) | (!c & bb), 2, 29, 9);
        step!(c, d, a, bb, (bb & d) | (!bb & a), 7, 30, 14);
        step!(bb, c, d, a, (a & c) | (!a & d), 12, 31, 20);
        step!(a, bb, c, d, bb ^ c ^ d, 5, 32, 4);
        step!(d, a, bb, c, a ^ bb ^ c, 8, 33, 11);
        step!(c, d, a, bb, d ^ a ^ bb, 11, 34, 16);
        step!(bb, c, d, a, c ^ d ^ a, 14, 35, 23);
        step!(a, bb, c, d, bb ^ c ^ d, 1, 36, 4);
        step!(d, a, bb, c, a ^ bb ^ c, 4, 37, 11);
        step!(c, d, a, bb, d ^ a ^ bb, 7, 38, 16);
        step!(bb, c, d, a, c ^ d ^ a, 10, 39, 23);
        step!(a, bb, c, d, bb ^ c ^ d, 13, 40, 4);
        step!(d, a, bb, c, a ^ bb ^ c, 0, 41, 11);
        step!(c, d, a, bb, d ^ a ^ bb, 3, 42, 16);
        step!(bb, c, d, a, c ^ d ^ a, 6, 43, 23);
        step!(a, bb, c, d, bb ^ c ^ d, 9, 44, 4);
        step!(d, a, bb, c, a ^ bb ^ c, 12, 45, 11);
        step!(c, d, a, bb, d ^ a ^ bb, 15, 46, 16);
        step!(bb, c, d, a, c ^ d ^ a, 2, 47, 23);
        step!(a, bb, c, d, c ^ (bb | !d), 0, 48, 6);
        step!(d, a, bb, c, bb ^ (a | !c), 7, 49, 10);
        step!(c, d, a, bb, a ^ (d | !bb), 14, 50, 15);
        step!(bb, c, d, a, d ^ (c | !a), 5, 51, 21);
        step!(a, bb, c, d, c ^ (bb | !d), 12, 52, 6);
        step!(d, a, bb, c, bb ^ (a | !c), 3, 53, 10);
        step!(c, d, a, bb, a ^ (d | !bb), 10, 54, 15);
        step!(bb, c, d, a, d ^ (c | !a), 1, 55, 21);
        step!(a, bb, c, d, c ^ (bb | !d), 8, 56, 6);
        step!(d, a, bb, c, bb ^ (a | !c), 15, 57, 10);
        step!(c, d, a, bb, a ^ (d | !bb), 6, 58, 15);
        step!(bb, c, d, a, d ^ (c | !a), 13, 59, 21);
        step!(a, bb, c, d, c ^ (bb | !d), 4, 60, 6);
        step!(d, a, bb, c, bb ^ (a | !c), 11, 61, 10);
        step!(c, d, a, bb, a ^ (d | !bb), 2, 62, 15);
        step!(bb, c, d, a, d ^ (c | !a), 9, 63, 21);
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(bb);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if self.nbuf > 0 {
            let n = (64 - self.nbuf).min(data.len());
            self.buf[self.nbuf..self.nbuf + n].copy_from_slice(&data[..n]);
            self.nbuf += n;
            data = &data[n..];
            if self.nbuf < 64 {
                return;
            }
            let b = self.buf;
            Md5::block(&mut self.state, &b);
            self.nbuf = 0;
        }
        let mut blocks = data.chunks_exact(64);
        for b in &mut blocks {
            Md5::block(&mut self.state, b);
        }
        let rest = blocks.remainder();
        self.buf[..rest.len()].copy_from_slice(rest);
        self.nbuf = rest.len();
    }

    pub fn finish(mut self) -> [u8; 16] {
        let bits = self.len.wrapping_mul(8);
        let pad = if self.nbuf < 56 {
            56 - self.nbuf
        } else {
            120 - self.nbuf
        };
        let mut tail = vec![0u8; pad];
        tail[0] = 0x80;
        self.update(&tail);
        self.update(&bits.to_le_bytes());
        let mut out = [0u8; 16];
        for (o, s) in out.chunks_exact_mut(4).zip(self.state) {
            o.copy_from_slice(&s.to_le_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Md5;

    fn hex(d: [u8; 16]) -> String {
        d.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    // SPEC §8: the /ID digest is RFC 1321 MD5.
    #[test]
    fn s8_md5_rfc1321_vectors() {
        let h = |s: &[u8]| {
            let mut m = Md5::new();
            m.update(s);
            hex(m.finish())
        };
        assert_eq!(h(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(h(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            h(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
        // split updates give the same digest
        let mut m = Md5::new();
        for c in b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            .chunks(7)
        {
            m.update(c);
        }
        assert_eq!(hex(m.finish()), "57edf4a22be3c955ac49da2e2107b67a");
    }
}
