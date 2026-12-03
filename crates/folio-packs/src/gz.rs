//! gzip (RFC 1952) around raw deflate (`miniz_oxide`): the packs' transport compression.

const ID: [u8; 3] = [0x1f, 0x8b, 8];

/// The CRC-32 of `data` (ISO-HDLC, as gzip and zip use it).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, e) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    !data.iter().fold(!0u32, |c, &b| {
        t[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8)
    })
}

/// Compresses `data` (mtime 0, no name, OS "unknown": reproducible).
pub fn compress(data: &[u8], level: u8) -> Vec<u8> {
    let mut out = vec![ID[0], ID[1], ID[2], 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, level));
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// Decompresses one gzip member of at most `limit` bytes, checking its CRC and size.
pub fn decompress(gz: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    if gz.len() < 18 || gz[..3] != ID {
        return Err("not a gzip file".into());
    }
    let flg = gz[3];
    let mut p = 10usize;
    if flg & 4 != 0 {
        let x = usize::from(u16::from_le_bytes([gz[p], gz[p + 1]]));
        p += 2 + x;
    }
    for bit in [8u8, 16] {
        if flg & bit != 0 {
            p += gz
                .get(p..)
                .and_then(|r| r.iter().position(|&c| c == 0))
                .ok_or("bad gzip header")?
                + 1;
        }
    }
    if flg & 2 != 0 {
        p += 2;
    }
    if p + 8 > gz.len() {
        return Err("truncated gzip file".into());
    }
    let body = &gz[p..gz.len() - 8];
    let data = miniz_oxide::inflate::decompress_to_vec_with_limit(body, limit)
        .map_err(|e| format!("corrupt deflate stream ({:?})", e.status))?;
    let t = &gz[gz.len() - 8..];
    let crc = u32::from_le_bytes([t[0], t[1], t[2], t[3]]);
    let size = u32::from_le_bytes([t[4], t[5], t[6], t[7]]);
    if crc != crc32(&data) || size != data.len() as u32 {
        return Err("gzip checksum mismatch".into());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s8_1_gzip_round_trip() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let d: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let z = compress(&d, 9);
        assert_eq!(decompress(&z, d.len()).expect("inflates"), d);
        assert!(decompress(&z, 100).is_err());
        let mut bad = z.clone();
        let n = bad.len();
        bad[n - 6] ^= 1;
        assert!(decompress(&bad, d.len()).is_err());
    }
}
