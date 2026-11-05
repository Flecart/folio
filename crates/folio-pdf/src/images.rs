//! Native PNG inclusion (SPEC §8, "Images").
//!
//! pdfTeX's `writepng` copies the IDAT stream of an opaque, non-interlaced
//! PNG into the PDF unchanged (the PNG row filters are PDF's `/Predictor`
//! filters), and otherwise decodes the whole image with libpng and
//! recompresses it. Folio keeps the copy and widens it, and never holds a
//! decoded bitmap:
//!
//! - gray, RGB and palette images without transparency are copied (pdfTeX
//!   also refuses the copy for `sRGB`/`gAMA`/`iCCP`/... chunks, but as it
//!   does not apply gamma by default the pixels it writes are the same);
//! - a `tRNS` colour key on a gray or RGB image becomes a `/Mask` colour-key
//!   array and the IDAT is still copied;
//! - palette images with `tRNS` keep the copied index stream and get an
//!   `/SMask` computed row by row;
//! - gray+alpha and RGBA images are inflated and unfiltered one row at a
//!   time, split into colour and alpha rows, refiltered with the row's
//!   original PNG filter and deflated as they are produced; an alpha channel
//!   that turns out to be fully opaque is dropped;
//! - interlaced PNGs (rare) are inflated whole, their seven Adam7 passes put back
//!   into rows, and then handled as above.
//!
//! Images are independent, so they are encoded on worker threads (largest
//! first); the results are written in image order, so the output does not
//! depend on scheduling.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Deflate level (`miniz_oxide`) used when PNG pixel data has to be
/// recompressed. Level 1 (miniz's fast greedy path) on PNG-filtered rows is
/// about 20% larger than level 6 on the plots of the paper target, and
/// four times faster; it is the speed of a decoder-bound copy.
const RECOMPRESS_LEVEL: i32 = 1;

/// A finished image `XObject`: its dictionary entries (without `/Length` and
/// `/Filter`) and its stream data, plus an optional soft mask.
#[derive(Debug)]
pub(crate) struct Encoded {
    /// Dictionary entries, without `<<`/`>>`, `/Length` or `/SMask`.
    pub dict: String,
    /// The stream data (already filtered).
    pub data: Vec<u8>,
    /// `/Filter /FlateDecode` applies to `data`.
    pub flate: bool,
    /// The soft mask: dictionary entries and data (always Flate).
    pub smask: Option<(String, Vec<u8>)>,
}

/// The parts of a PNG file we need.
struct Png<'a> {
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    interlaced: bool,
    /// `pHYs`: pixels per unit x, y and the unit (1 = metre).
    phys: Option<(u32, u32, u8)>,
    palette: &'a [u8],
    trns: Option<&'a [u8]>,
    idat: Vec<&'a [u8]>,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn parse(data: &[u8]) -> Option<Png<'_>> {
    if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut png = Png {
        width: 0,
        height: 0,
        bit_depth: 0,
        color_type: 0,
        interlaced: false,
        phys: None,
        palette: &[],
        trns: None,
        idat: Vec::new(),
    };
    let mut pos = 8;
    while pos + 8 <= data.len() {
        let len = be32(&data[pos..]) as usize;
        let ty = &data[pos + 4..pos + 8];
        let body = data.get(pos + 8..pos + 8 + len)?;
        match ty {
            b"IHDR" if len >= 13 => {
                png.width = be32(body);
                png.height = be32(&body[4..]);
                png.bit_depth = body[8];
                png.color_type = body[9];
                png.interlaced = body[12] != 0;
            }
            b"PLTE" => png.palette = body,
            b"pHYs" if len >= 9 => png.phys = Some((be32(body), be32(&body[4..]), body[8])),
            b"tRNS" => png.trns = Some(body),
            b"IDAT" => png.idat.push(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    let ok_depth = match png.color_type {
        0 => matches!(png.bit_depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(png.bit_depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(png.bit_depth, 8 | 16),
        _ => false,
    };
    (ok_depth && png.width > 0 && png.height > 0 && !png.idat.is_empty()).then_some(png)
}

fn channels(color_type: u8) -> usize {
    match color_type {
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn image_dict(w: u32, h: u32, bpc: u8, cs: &str, colors: usize) -> String {
    format!(
        "/Type /XObject /Subtype /Image /Width {w} /Height {h} /BitsPerComponent {bpc} /ColorSpace {cs} /DecodeParms << /Predictor 15 /Colors {colors} /BitsPerComponent {bpc} /Columns {w} >>"
    )
}

fn color_space(png: &Png<'_>) -> Option<String> {
    Some(match png.color_type {
        0 | 4 => "/DeviceGray".to_string(),
        2 | 6 => "/DeviceRGB".to_string(),
        _ => {
            let n = png.palette.len() / 3;
            if n == 0 {
                return None;
            }
            format!(
                "[/Indexed /DeviceRGB {} <{}>]",
                n - 1,
                hex(&png.palette[..n * 3])
            )
        }
    })
}

/// The size of a PNG and its resolution in dpi (0 when it has none), from `IHDR` and
/// `pHYs` (pixels per metre × 0.0254, rounded).
pub(crate) fn png_info(data: &[u8]) -> Option<(u32, u32, i32, i32)> {
    let png = parse(data)?;
    let (xr, yr) = match png.phys {
        Some((x, y, 1)) => (
            (f64::from(x) * 0.0254).round() as i32,
            (f64::from(y) * 0.0254).round() as i32,
        ),
        _ => (0, 0),
    };
    Some((png.width, png.height, xr, yr))
}

/// The rows (filter byte 0 first) of an interlaced PNG, from its seven Adam7 passes.
#[allow(clippy::many_single_char_names, clippy::similar_names)] // the PNG spec's names
fn deinterlace(png: &Png<'_>) -> Option<Vec<u8>> {
    const PASSES: [(usize, usize, usize, usize); 7] = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    let z = png.idat.concat();
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&z).ok()?;
    let (w, h) = (png.width as usize, png.height as usize);
    let bits = channels(png.color_type) * usize::from(png.bit_depth);
    let bpp = bits.div_ceil(8);
    let rb = (w * bits).div_ceil(8);
    let mut out = vec![0u8; (rb + 1) * h];
    let mut pos = 0;
    for (x0, y0, dx, dy) in PASSES {
        let pw = w.saturating_sub(x0).div_ceil(dx);
        let ph = h.saturating_sub(y0).div_ceil(dy);
        if pw == 0 || ph == 0 {
            continue;
        }
        let prb = (pw * bits).div_ceil(8);
        let mut prev = vec![0u8; prb];
        for j in 0..ph {
            let row = raw.get(pos..=pos + prb)?;
            pos += prb + 1;
            let mut cur = row[1..].to_vec();
            if !unfilter(row[0], &mut cur, &prev, bpp) {
                return None;
            }
            let y = y0 + j * dy;
            let dst = &mut out[y * (rb + 1) + 1..(y + 1) * (rb + 1)];
            for i in 0..pw {
                let x = x0 + i * dx;
                if bits >= 8 {
                    let n = bits / 8;
                    dst[x * n..x * n + n].copy_from_slice(&cur[i * n..i * n + n]);
                } else {
                    let per = 8 / bits;
                    let mask = (1u8 << bits) - 1;
                    let v = (cur[i / per] >> (8 - bits * (i % per + 1))) & mask;
                    dst[x / per] |= v << (8 - bits * (x % per + 1));
                }
            }
            prev = cur;
        }
    }
    Some(out)
}

/// Encodes a PNG file natively; `None` for a file that cannot be decoded.
pub(crate) fn encode_png(data: &[u8]) -> Option<Encoded> {
    let png = parse(data)?;
    if png.interlaced {
        let rows = deinterlace(&png)?;
        let z = crate::objects::zlib_compress(&rows, 6);
        let flat = Png {
            interlaced: false,
            idat: vec![&z],
            ..png
        };
        return encode_parsed(&flat);
    }
    encode_parsed(&png)
}

fn encode_parsed(png: &Png<'_>) -> Option<Encoded> {
    let cs = color_space(png)?;
    let ct = png.color_type;
    let (w, h, bd) = (png.width, png.height, png.bit_depth);
    let copy = || png.idat.concat();
    match (ct, png.trns) {
        (0 | 2, trns) => {
            let mut dict = image_dict(w, h, bd, &cs, channels(ct));
            if let Some(t) = trns {
                // colour key: one 16-bit sample per channel
                let n = channels(ct);
                if t.len() >= 2 * n {
                    dict.push_str(" /Mask [");
                    for c in 0..n {
                        let v = u16::from_be_bytes([t[2 * c], t[2 * c + 1]]);
                        let _ = write!(dict, "{v} {v} ");
                    }
                    dict.pop();
                    dict.push(']');
                }
            }
            Some(Encoded {
                dict,
                data: copy(),
                flate: true,
                smask: None,
            })
        }
        (3, None) => Some(Encoded {
            dict: image_dict(w, h, bd, &cs, 1),
            data: copy(),
            flate: true,
            smask: None,
        }),
        (3, Some(t)) => {
            let alpha = decode(png, &mut |row, _, a| {
                palette_alpha(row, t, png.bit_depth, a);
            })?;
            Some(Encoded {
                dict: image_dict(w, h, bd, &cs, 1),
                data: copy(),
                flate: true,
                smask: alpha.smask.map(|a| (smask_dict(w, h, 8), a)),
            })
        }
        (4 | 6, _) => split_alpha(png, &cs),
        _ => None,
    }
}

fn smask_dict(w: u32, h: u32, bpc: u8) -> String {
    image_dict(w, h, bpc, "/DeviceGray", 1)
}

/// Alpha values of one row of palette indices.
fn palette_alpha(row: &[u8], trns: &[u8], bd: u8, out: &mut [u8]) {
    let per = 8 / usize::from(bd);
    let mask = (1u16 << bd) - 1;
    for (x, o) in out.iter_mut().enumerate() {
        let byte = row[x / per];
        let shift = 8 - usize::from(bd) * (x % per + 1);
        let idx = usize::from((u16::from(byte) >> shift) & mask);
        *o = trns.get(idx).copied().unwrap_or(255);
    }
}

/// A deflate stream of PNG-filtered rows.
struct RowStream {
    z: Box<miniz_oxide::deflate::core::CompressorOxide>,
    out: Vec<u8>,
    prev: Vec<u8>,
    buf: Vec<u8>,
    bpp: usize,
}

impl RowStream {
    fn new(rowbytes: usize, bpp: usize) -> RowStream {
        RowStream {
            z: Box::new(miniz_oxide::deflate::core::CompressorOxide::new(
                miniz_oxide::deflate::core::create_comp_flags_from_zip_params(
                    RECOMPRESS_LEVEL,
                    15,
                    0,
                ),
            )),
            out: Vec::new(),
            prev: vec![0; rowbytes],
            buf: vec![0; rowbytes + 1],
            bpp,
        }
    }

    /// Filters `row` with PNG filter `ft` (against the previous row) and
    /// compresses it.
    fn push(&mut self, ft: u8, row: &[u8]) {
        self.buf[0] = ft;
        filter(ft, row, &self.prev, self.bpp, &mut self.buf[1..]);
        let out = &mut self.out;
        miniz_oxide::deflate::core::compress_to_output(
            &mut self.z,
            &self.buf,
            miniz_oxide::deflate::core::TDEFLFlush::None,
            |b| {
                out.extend_from_slice(b);
                true
            },
        );
        self.prev.copy_from_slice(row);
    }

    fn finish(self) -> Vec<u8> {
        let mut s = self;
        let out = &mut s.out;
        miniz_oxide::deflate::core::compress_to_output(
            &mut s.z,
            &[],
            miniz_oxide::deflate::core::TDEFLFlush::Finish,
            |b| {
                out.extend_from_slice(b);
                true
            },
        );
        s.out
    }
}

/// PNG-filters `row` (against `prev`) with filter type `ft` into `dst`.
#[allow(clippy::cast_possible_truncation)] // PNG filter arithmetic is mod 256
fn filter(ft: u8, row: &[u8], prev: &[u8], bpp: usize, dst: &mut [u8]) {
    let n = row.len();
    assert!(
        prev.len() == n && dst.len() == n && bpp <= n,
        "row buffers have the row size"
    );
    match ft {
        1 => {
            dst[..bpp].copy_from_slice(&row[..bpp]);
            for i in bpp..n {
                dst[i] = row[i].wrapping_sub(row[i - bpp]);
            }
        }
        2 => {
            for ((d, &x), &b) in dst.iter_mut().zip(row).zip(prev) {
                *d = x.wrapping_sub(b);
            }
        }
        3 => {
            for i in 0..bpp {
                dst[i] = row[i].wrapping_sub(prev[i] / 2);
            }
            for i in bpp..n {
                dst[i] =
                    row[i].wrapping_sub(((u16::from(row[i - bpp]) + u16::from(prev[i])) / 2) as u8);
            }
        }
        4 => {
            for i in 0..bpp {
                dst[i] = row[i].wrapping_sub(prev[i]);
            }
            for i in bpp..n {
                dst[i] = row[i].wrapping_sub(paeth(row[i - bpp], prev[i], prev[i - bpp]));
            }
        }
        _ => dst.copy_from_slice(row),
    }
}

#[inline]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let pa = (ib - ic).abs();
    let pb = (ia - ic).abs();
    let pc = (ia + ib - 2 * ic).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[allow(clippy::cast_possible_truncation)] // PNG filter arithmetic is mod 256
fn unfilter(ft: u8, cur: &mut [u8], prev: &[u8], bpp: usize) -> bool {
    let n = cur.len();
    assert!(prev.len() == n && bpp <= n, "row buffers have the row size");
    match ft {
        0 => {}
        1 => {
            for i in bpp..n {
                cur[i] = cur[i].wrapping_add(cur[i - bpp]);
            }
        }
        2 => {
            for (x, &b) in cur.iter_mut().zip(prev) {
                *x = x.wrapping_add(b);
            }
        }
        3 => {
            for i in 0..bpp {
                cur[i] = cur[i].wrapping_add(prev[i] / 2);
            }
            for i in bpp..n {
                cur[i] =
                    cur[i].wrapping_add(((u16::from(cur[i - bpp]) + u16::from(prev[i])) / 2) as u8);
            }
        }
        4 => match bpp {
            1 => unpaeth::<1>(cur, prev),
            2 => unpaeth::<2>(cur, prev),
            3 => unpaeth::<3>(cur, prev),
            4 => unpaeth::<4>(cur, prev),
            6 => unpaeth::<6>(cur, prev),
            8 => unpaeth::<8>(cur, prev),
            _ => {
                for i in 0..bpp {
                    cur[i] = cur[i].wrapping_add(prev[i]);
                }
                for i in bpp..n {
                    cur[i] = cur[i].wrapping_add(paeth(cur[i - bpp], prev[i], prev[i - bpp]));
                }
            }
        },
        _ => return false,
    }
    true
}

/// Paeth unfiltering with a fixed pixel size (the channels of a pixel are
/// independent, which the compiler can exploit).
fn unpaeth<const B: usize>(cur: &mut [u8], prev: &[u8]) {
    let mut a = [0u8; B];
    let mut c = [0u8; B];
    for (px, up) in cur.chunks_exact_mut(B).zip(prev.chunks_exact(B)) {
        for k in 0..B {
            let b = up[k];
            let v = px[k].wrapping_add(paeth(a[k], b, c[k]));
            px[k] = v;
            a[k] = v;
            c[k] = b;
        }
    }
}

/// Called with each unfiltered row, its PNG filter type and the alpha row to fill.
type RowFn<'a> = dyn FnMut(&[u8], u8, &mut [u8]) + 'a;

/// The result of streaming a PNG's rows.
struct Decoded {
    /// The compressed alpha rows, or `None` if every pixel is opaque.
    smask: Option<Vec<u8>>,
}

/// Streams the unfiltered rows of a non-interlaced PNG to
/// `each(row, ft, alpha)`, which fills `alpha` with the alpha bytes of the
/// row. The alpha rows are compressed as they come; the result is `None` on a
/// decoding error.
fn decode(png: &Png<'_>, each: &mut RowFn<'_>) -> Option<Decoded> {
    let ch = channels(png.color_type);
    let bits = ch * usize::from(png.bit_depth);
    let bpp = bits.div_ceil(8);
    let rb = (png.width as usize * bits).div_ceil(8);
    let alpha_bytes = if png.bit_depth == 16 && png.color_type != 3 {
        2
    } else {
        1
    };
    let mut alpha = RowStream::new(png.width as usize * alpha_bytes, alpha_bytes);
    let mut arow = vec![0u8; png.width as usize * alpha_bytes];
    let mut opaque = true;
    let mut rows = 0u32;
    // the row being inflated (filter byte first) and the previous row
    let mut cur = vec![0u8; rb + 1];
    let mut prev = vec![0u8; rb + 1];
    let mut filled = 0usize;
    let mut state =
        miniz_oxide::inflate::stream::InflateState::new_boxed(miniz_oxide::DataFormat::Zlib);
    let mut chunks = png.idat.iter();
    let mut input: &[u8] = chunks.next().copied().unwrap_or(&[]);
    while rows < png.height {
        let r = miniz_oxide::inflate::stream::inflate(
            &mut state,
            input,
            &mut cur[filled..],
            miniz_oxide::MZFlush::None,
        );
        input = &input[r.bytes_consumed..];
        filled += r.bytes_written;
        if r.bytes_consumed == 0 && r.bytes_written == 0 && !input.is_empty() {
            return None;
        }
        if filled == rb + 1 {
            let ft = cur[0];
            if !unfilter(ft, &mut cur[1..], &prev[1..], bpp) {
                return None;
            }
            each(&cur[1..], ft, &mut arow);
            opaque = opaque && arow.iter().all(|&v| v == 255);
            alpha.push(ft, &arow);
            std::mem::swap(&mut cur, &mut prev);
            filled = 0;
            rows += 1;
            continue;
        }
        match r.status {
            // the stream ended early, or the data is corrupt
            Ok(miniz_oxide::MZStatus::StreamEnd) => return None,
            Err(e) if e != miniz_oxide::MZError::Buf => return None,
            // `Buf`: no progress without more input
            _ => {}
        }
        if input.is_empty() {
            match chunks.next() {
                Some(c) => input = c,
                None if r.bytes_written == 0 && r.bytes_consumed == 0 => return None,
                None => {}
            }
        }
    }
    Some(Decoded {
        smask: (!opaque).then(|| alpha.finish()),
    })
}

/// Gray+alpha and RGBA: separate colour and alpha streams.
fn split_alpha(png: &Png<'_>, cs: &str) -> Option<Encoded> {
    let (w, h, bd) = (png.width, png.height, png.bit_depth);
    let nc = channels(png.color_type) - 1;
    let sz = usize::from(bd / 8);
    let mut color = RowStream::new(w as usize * nc * sz, nc * sz);
    let mut crow = vec![0u8; w as usize * nc * sz];
    let alpha = decode(png, &mut |row, ft, a| {
        match (nc, sz) {
            (3, 1) => {
                for ((px, c), av) in row
                    .chunks_exact(4)
                    .zip(crow.chunks_exact_mut(3))
                    .zip(a.iter_mut())
                {
                    c[0] = px[0];
                    c[1] = px[1];
                    c[2] = px[2];
                    *av = px[3];
                }
            }
            (1, 1) => {
                for ((px, c), av) in row.chunks_exact(2).zip(crow.iter_mut()).zip(a.iter_mut()) {
                    *c = px[0];
                    *av = px[1];
                }
            }
            _ => {
                let (cb, pb) = (nc * sz, (nc + 1) * sz);
                for ((px, c), av) in row
                    .chunks_exact(pb)
                    .zip(crow.chunks_exact_mut(cb))
                    .zip(a.chunks_exact_mut(sz))
                {
                    c.copy_from_slice(&px[..cb]);
                    av.copy_from_slice(&px[cb..]);
                }
            }
        }
        color.push(ft, &crow);
    })?;
    Some(Encoded {
        dict: image_dict(w, h, bd, cs, nc),
        data: color.finish(),
        flate: true,
        smask: alpha.smask.map(|a| (smask_dict(w, h, bd), a)),
    })
}

/// Encodes `jobs` (file contents) on up to `threads` worker threads,
/// largest first. `None` entries (and files that need the general path)
/// give `None`.
pub(crate) fn encode_all(jobs: &[Option<Vec<u8>>], threads: usize) -> Vec<Option<Encoded>> {
    let mut order: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].is_some()).collect();
    // longest first: the cost is about the decoded size
    let cost = |d: &[u8]| {
        parse(d).map_or(0, |p| {
            u64::from(p.width) * u64::from(p.height) * channels(p.color_type) as u64
        })
    };
    order.sort_by_key(|&i| std::cmp::Reverse(jobs[i].as_deref().map_or(0, cost)));
    let results: Mutex<Vec<Option<Encoded>>> =
        Mutex::new(std::iter::repeat_with(|| None).take(jobs.len()).collect());
    let next = AtomicUsize::new(0);
    let threads = threads.clamp(1, order.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(&i) = order.get(k) else { break };
                let e = jobs[i].as_deref().and_then(encode_png);
                // a poisoned lock means another worker panicked; that panic
                // propagates out of the scope anyway
                if let Ok(mut r) = results.lock() {
                    r[i] = e;
                }
            });
        }
    });
    results.into_inner().unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::many_single_char_names, clippy::similar_names)] // PNG field names
mod tests {
    use super::*;

    fn chunk(out: &mut Vec<u8>, ty: &[u8], body: &[u8]) {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(ty);
        out.extend_from_slice(body);
        out.extend_from_slice(&[0; 4]); // CRC is not checked
    }

    /// A PNG with the given rows (each starting with its filter byte).
    pub(crate) fn make_png(
        w: u32,
        h: u32,
        bd: u8,
        ct: u8,
        raw: &[u8],
        extra: &[(&[u8], &[u8])],
    ) -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[bd, ct, 0, 0, 0]);
        chunk(&mut p, b"IHDR", &ihdr);
        for (t, b) in extra {
            chunk(&mut p, t, b);
        }
        let z = crate::objects::zlib_compress(raw, 6);
        // split the IDAT to exercise chunk boundaries
        let (a, b) = z.split_at(z.len() / 2);
        chunk(&mut p, b"IDAT", a);
        chunk(&mut p, b"IDAT", b);
        chunk(&mut p, b"IEND", &[]);
        p
    }

    fn inflate(z: &[u8]) -> Vec<u8> {
        miniz_oxide::inflate::decompress_to_vec_zlib(z).expect("valid zlib")
    }

    /// Undo the PNG predictors of a `/Predictor 15` stream.
    fn unpredict(data: &[u8], rb: usize, bpp: usize) -> Vec<u8> {
        let mut prev = vec![0; rb];
        let mut out = Vec::new();
        for r in data.chunks(rb + 1) {
            let mut cur = r[1..].to_vec();
            assert!(unfilter(r[0], &mut cur, &prev, bpp));
            out.extend_from_slice(&cur);
            prev = cur;
        }
        out
    }

    // SPEC §8: opaque RGB PNGs are copied (IDAT verbatim).
    #[test]
    fn s8_rgb_png_is_copied() {
        let raw = [0u8, 1, 2, 3, 4, 5, 6, 2, 1, 1, 1, 1, 1, 1];
        let p = make_png(2, 2, 8, 2, &raw, &[]);
        let e = encode_png(&p).expect("encodes");
        assert!(e.smask.is_none());
        assert_eq!(inflate(&e.data), raw);
        assert!(e.dict.contains("/Predictor 15 /Colors 3"));
        assert!(e.dict.contains("/DeviceRGB"));
    }

    // SPEC §8: RGBA becomes RGB + /SMask; colours and alpha survive every
    // PNG filter type.
    #[test]
    fn s8_rgba_png_splits_alpha() {
        let mut raw = Vec::new();
        let mut pixels = Vec::new();
        for (y, ft) in [0u8, 1, 2, 3, 4].into_iter().enumerate() {
            let row: Vec<u8> = (0..3 * 4).map(|i| (i * 37 + y * 11) as u8).collect();
            // write the row filtered with ft so that decoding must unfilter
            let prev = if y == 0 {
                vec![0; 12]
            } else {
                pixels[(y - 1) * 12..y * 12].to_vec()
            };
            raw.push(ft);
            let mut f = vec![0; row.len()];
            filter(ft, &row, &prev, 4, &mut f);
            raw.extend_from_slice(&f);
            pixels.extend_from_slice(&row);
        }
        let p = make_png(3, 5, 8, 6, &raw, &[]);
        let e = encode_png(&p).expect("encodes");
        let rgb = unpredict(&inflate(&e.data), 9, 3);
        let (sd, sm) = e.smask.expect("alpha is not opaque");
        let a = unpredict(&inflate(&sm), 3, 1);
        for (k, px) in pixels.chunks(4).enumerate() {
            assert_eq!(&rgb[k * 3..k * 3 + 3], &px[..3]);
            assert_eq!(a[k], px[3]);
        }
        assert!(sd.contains("/DeviceGray"));
    }

    // SPEC §8: a fully opaque alpha channel is dropped.
    #[test]
    fn s8_opaque_alpha_is_dropped() {
        let raw = [0u8, 10, 20, 30, 255, 40, 50, 60, 255];
        let p = make_png(2, 1, 8, 6, &raw, &[]);
        let e = encode_png(&p).expect("encodes");
        assert!(e.smask.is_none());
        assert_eq!(unpredict(&inflate(&e.data), 6, 3), [10, 20, 30, 40, 50, 60]);
    }

    // SPEC §8: palette + tRNS keeps the index stream and adds an SMask.
    #[test]
    fn s8_palette_trns_gets_smask() {
        let raw = [0u8, 0b0001_1011]; // 2-bit indices 0,1,2,3
        let pal = [0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let p = make_png(4, 1, 2, 3, &raw, &[(b"PLTE", &pal), (b"tRNS", &[0, 128])]);
        let e = encode_png(&p).expect("encodes");
        assert!(e
            .dict
            .contains("[/Indexed /DeviceRGB 3 <000000ff000000ff000000ff>]"));
        assert_eq!(inflate(&e.data), raw);
        let (_, sm) = e.smask.expect("has transparency");
        assert_eq!(unpredict(&inflate(&sm), 4, 1), [0, 128, 255, 255]);
    }

    // SPEC §8: a gray/RGB colour key becomes /Mask.
    #[test]
    fn s8_color_key_becomes_mask() {
        let raw = [0u8, 7, 9];
        let p = make_png(2, 1, 8, 0, &raw, &[(b"tRNS", &[0, 7])]);
        let e = encode_png(&p).expect("encodes");
        assert!(e.dict.contains("/Mask [7 7]"));
    }

    // SPEC §8: an interlaced PNG is put back into rows (Adam7).
    #[test]
    fn s8_interlaced_png_is_deinterlaced() {
        // 3×3 gray, pixel (x, y) = 10y + x, as the seven passes store it
        let passes: [&[u8]; 6] = [
            &[0, 0],
            &[0, 2],
            &[0, 20, 22],
            &[0, 1],
            &[0, 21],
            &[0, 10, 11, 12],
        ];
        let raw: Vec<u8> = passes.concat();
        let mut p = make_png(3, 3, 8, 0, &raw, &[]);
        p[8 + 8 + 12] = 1; // interlace method
        let e = encode_png(&p).expect("encodes");
        let rows = unpredict(&inflate(&e.data), 3, 1);
        assert_eq!(rows, vec![0, 1, 2, 10, 11, 12, 20, 21, 22]);
        // and 2-bit samples
        let mut p = make_png(
            3,
            3,
            2,
            0,
            &[
                0,
                0b1100_0000,
                0,
                0b0100_0000,
                0,
                0b1010_0000,
                0,
                0,
                0,
                0b0100_0000,
                0,
                0b0001_1011,
            ],
            &[],
        );
        p[8 + 8 + 12] = 1;
        let e = encode_png(&p).expect("encodes");
        let rows = unpredict(&inflate(&e.data), 1, 1);
        // (0,0)=3 (2,0)=1 | row 1: 0 1 2 | (0,2)=2 (1,2)=1 (2,2)=2
        assert_eq!(rows, vec![0b1100_0100, 0b0001_1000, 0b1001_1000]);
    }

    // SPEC §8: malformed files are rejected.
    #[test]
    fn s8_unusual_pngs_fall_back() {
        assert!(encode_png(b"not a png").is_none());
        // truncated data
        let p = make_png(4, 4, 8, 6, &[0, 1, 2], &[]);
        assert!(encode_png(&p).is_none());
    }

    #[test]
    fn s8_encode_all_keeps_order() {
        let a = make_png(1, 1, 8, 0, &[0, 5], &[]);
        let b = make_png(1, 1, 8, 2, &[0, 1, 2, 3], &[]);
        let r = encode_all(&[Some(a), None, Some(b)], 4);
        assert!(r[0].as_ref().is_some_and(|e| e.dict.contains("DeviceGray")));
        assert!(r[1].is_none());
        assert!(r[2].as_ref().is_some_and(|e| e.dict.contains("DeviceRGB")));
    }
}
