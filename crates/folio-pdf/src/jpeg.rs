//! JPEG inclusion (SPEC §8, "Images"): the file is copied as a `/DCTDecode` stream. Its
//! size, components and precision come from the start-of-frame marker (JPEG, ITU T.81
//! §B.2.2), its resolution from the JFIF `APP0` density, and an Adobe `APP14` marker on
//! a CMYK image means inverted samples (`/Decode [1 0 1 0 1 0 1 0]`).

/// What a JPEG file says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JpegInfo {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub precision: u8,
    /// Resolution in dpi (0: unknown).
    pub x_res: i32,
    pub y_res: i32,
    /// An Adobe `APP14` marker.
    pub adobe: bool,
}

/// Reads the markers of a JPEG file up to its first start-of-frame.
pub(crate) fn probe(b: &[u8]) -> Result<JpegInfo, String> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return Err("not a JPEG file".into());
    }
    let mut info = JpegInfo {
        width: 0,
        height: 0,
        components: 0,
        precision: 0,
        x_res: 0,
        y_res: 0,
        adobe: false,
    };
    let mut i = 2;
    loop {
        // keep: markers may be preceded by any number of 0xFF fill bytes
        while i < b.len() && b[i] != 0xFF {
            i += 1;
        }
        while i < b.len() && b[i] == 0xFF {
            i += 1;
        }
        let Some(&m) = b.get(i) else {
            return Err("JPEG file without a frame header".into());
        };
        i += 1;
        if matches!(m, 0x01 | 0xD0..=0xD8) {
            continue;
        }
        if m == 0xD9 || m == 0xDA {
            return Err("JPEG file without a frame header".into());
        }
        let len = usize::from(u16::from_be_bytes([
            *b.get(i).ok_or("truncated JPEG")?,
            *b.get(i + 1).ok_or("truncated JPEG")?,
        ]));
        let seg = b.get(i + 2..i + len).ok_or("truncated JPEG")?;
        match m {
            0xE0 if seg.starts_with(b"JFIF\0") && seg.len() >= 12 => {
                let units = seg[7];
                let xd = i32::from(u16::from_be_bytes([seg[8], seg[9]]));
                let yd = i32::from(u16::from_be_bytes([seg[10], seg[11]]));
                match units {
                    1 => (info.x_res, info.y_res) = (xd, yd),
                    2 => {
                        info.x_res = (f64::from(xd) * 2.54).round() as i32;
                        info.y_res = (f64::from(yd) * 2.54).round() as i32;
                    }
                    _ => {}
                }
            }
            0xEE if seg.starts_with(b"Adobe") => info.adobe = true,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if seg.len() >= 6 => {
                info.precision = seg[0];
                info.height = u32::from(u16::from_be_bytes([seg[1], seg[2]]));
                info.width = u32::from(u16::from_be_bytes([seg[3], seg[4]]));
                info.components = seg[5];
                if info.width == 0 || info.height == 0 {
                    return Err("JPEG file with a zero size".into());
                }
                if !matches!(info.components, 1 | 3 | 4) {
                    return Err(format!("JPEG with {} components", info.components));
                }
                if info.precision != 8 {
                    return Err(format!(
                        "{}-bit JPEG (only 8-bit is supported)",
                        info.precision
                    ));
                }
                return Ok(info);
            }
            _ => {}
        }
        i += len;
    }
}

/// The image dictionary entries (without `/Length`) of a JPEG `XObject`.
pub(crate) fn dict(info: &JpegInfo) -> String {
    let cs = match info.components {
        1 => "/DeviceGray",
        4 => "/DeviceCMYK",
        _ => "/DeviceRGB",
    };
    let mut d = format!(
        "/Type /XObject /Subtype /Image /Width {} /Height {} /BitsPerComponent 8 /ColorSpace {cs} /Filter /DCTDecode",
        info.width, info.height
    );
    if info.components == 4 && info.adobe {
        d.push_str(" /Decode [1 0 1 0 1 0 1 0]");
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(app0: Option<(u8, u16, u16)>, comps: u8, adobe: bool) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8];
        if let Some((u, x, y)) = app0 {
            j.extend_from_slice(&[0xFF, 0xE0, 0, 16]);
            j.extend_from_slice(b"JFIF\0\x01\x01");
            j.push(u);
            j.extend_from_slice(&x.to_be_bytes());
            j.extend_from_slice(&y.to_be_bytes());
            j.extend_from_slice(&[0, 0]);
        }
        if adobe {
            j.extend_from_slice(&[0xFF, 0xEE, 0, 14]);
            j.extend_from_slice(b"Adobe\0\x64\0\0\0\0\x02");
        }
        j.extend_from_slice(&[0xFF, 0xFF, 0xC2, 0, 8 + 3 * comps, 8, 0, 80, 0, 120, comps]);
        j.extend(std::iter::repeat_n(0, 3 * usize::from(comps)));
        j.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        j
    }

    // SPEC §8: JPEG size, colour space and resolution from the markers.
    #[test]
    fn s8_jpeg_markers() {
        let i = probe(&jpeg(Some((1, 300, 150)), 3, false)).expect("jpeg");
        assert_eq!((i.width, i.height, i.x_res, i.y_res), (120, 80, 300, 150));
        assert_eq!(
            dict(&i),
            "/Type /XObject /Subtype /Image /Width 120 /Height 80 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /DCTDecode"
        );
        let i = probe(&jpeg(Some((2, 100, 100)), 1, false)).expect("jpeg");
        assert_eq!((i.x_res, i.components), (254, 1));
        let i = probe(&jpeg(None, 4, true)).expect("jpeg");
        assert!(dict(&i)
            .ends_with("/ColorSpace /DeviceCMYK /Filter /DCTDecode /Decode [1 0 1 0 1 0 1 0]"));
        assert!(probe(b"\xFF\xD8\xFF\xD9").is_err());
        assert!(probe(b"GIF89a").is_err());
    }
}
