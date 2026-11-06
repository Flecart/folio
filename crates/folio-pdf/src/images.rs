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
//! - gray+alpha and RGBA images without a fully transparent pixel are split
//!   from their *filtered* rows (`split_filtered`): PNG filters predict a byte
//!   from the same byte of the neighbouring pixels, so the colour and alpha
//!   bytes of a filtered row are the filtered colour and alpha rows; only
//!   the alpha bytes are unfiltered (and not even those for a row that is
//!   provably opaque from its filtered bytes, `opaque_row`), and the streams
//!   are deflated again without refiltering. The output is byte for byte the
//!   general path's;
//! - other gray+alpha and RGBA images are inflated and unfiltered one row at a
//!   time and split into colour and alpha rows; fully transparent pixels take
//!   the colour before them (`fill_transparent`, D-091); the rows are
//!   refiltered with the row's original PNG filter and deflated; an alpha
//!   channel that turns out to be fully opaque is dropped;
//! - interlaced PNGs (rare) are inflated whole, their seven Adam7 passes put back
//!   into rows (passes 1–6, the even rows, and pass 7, the odd rows, on two
//!   threads for large images), and then handled as above.
//!
//! Re-encoded streams are filtered and compressed in strips (`RowStream`,
//! `Deflate`): raw deflate blocks ended by a sync flush, for large images on
//! up to `MAX_STRIP_WORKERS` of the threads the other images leave free, joined into one zlib stream with the combined
//! Adler-32 (`adler32`, summed in vectorised lanes); the output does not
//! depend on the number of threads. The zlib checksums of the source IDAT
//! streams are not verified (a row's length and filter type are). Images of
//! at least `LARGE_IMAGE` decoded bytes use deflate level 6 when the document has
//! at most `MAX_BEST_IMAGES` of them, else `MANY_LARGE_LEVEL` (2); smaller
//! images level 1.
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

/// Images of at least this many decoded bytes are recompressed at level 6:
/// their strips are spread over the idle cores, so the better ratio costs no
/// wall time (a 2935x2980 RGBA logo: 0.9 MB at level 1, 0.27 MB at level 6).
/// The choice depends on the image only, so the output does not depend on the
/// machine.
const LARGE_IMAGE: usize = 4 << 20;

/// The level of the large images of a document with more than
/// `MAX_BEST_IMAGES` of them. miniz's level 1 is a separate greedy path;
/// level 2 is its lazy matcher with few probes: on the six 3923x2123 RGBA
/// plots of a figure-heavy paper 2.60 MB instead of 3.42 MB for about twice
/// level 1's deflate time (images 60 ms -> 115 ms on 20 threads; level 6:
/// 2.47 MB, 190 ms). With the copy of the filtered rows (`split_filtered`)
/// that is still half of what level 1 cost before.
const MANY_LARGE_LEVEL: i32 = 2;

/// A document with at most this many large images gets level 6 for them.
const MAX_BEST_IMAGES: usize = 2;

/// The most threads one image's strips are compressed on.
const MAX_STRIP_WORKERS: usize = 12;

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
    /// Rows already inflated and unfiltered (filter byte 0 first), for the
    /// deinterlaced image instead of `idat`.
    rows: Option<&'a [u8]>,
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
        rows: None,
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
    let (w, h) = (png.width as usize, png.height as usize);
    let bits = channels(png.color_type) * usize::from(png.bit_depth);
    let bpp = bits.div_ceil(8);
    let rb = (w * bits).div_ceil(8);
    // the passes' size, inflated straight into one buffer of that size
    let size: usize = PASSES
        .iter()
        .map(|&(x0, y0, dx, dy)| {
            let pw = w.saturating_sub(x0).div_ceil(dx);
            let ph = h.saturating_sub(y0).div_ceil(dy);
            if pw == 0 {
                0
            } else {
                ph * ((pw * bits).div_ceil(8) + 1)
            }
        })
        .sum();
    let mut raw = vec![0u8; size];
    let n = miniz_oxide::inflate::decompress_slice_iter_to_slice(
        &mut raw,
        png.idat.iter().copied(),
        true,
        // as for `inflate_rows`: the rows are checked by their length
        true,
    )
    .ok()?;
    if n < size {
        return None;
    }
    let mut out = vec![0u8; (rb + 1) * h];
    // passes 1-6 fill the even rows, pass 7 the odd ones, from disjoint parts of
    // `raw`: the two halves are unfiltered on two threads
    let mut even: Vec<&mut [u8]> = Vec::with_capacity(h.div_ceil(2));
    let mut odd: Vec<&mut [u8]> = Vec::with_capacity(h / 2);
    for (y, row) in out.chunks_exact_mut(rb + 1).enumerate() {
        if y % 2 == 0 {
            even.push(&mut row[1..]);
        } else {
            odd.push(&mut row[1..]);
        }
    }
    let mut start = 0;
    let mut spans = Vec::with_capacity(7);
    for (x0, y0, dx, dy) in PASSES {
        let pw = w.saturating_sub(x0).div_ceil(dx);
        let ph = h.saturating_sub(y0).div_ceil(dy);
        let len = if pw == 0 {
            0
        } else {
            ph * ((pw * bits).div_ceil(8) + 1)
        };
        spans.push(start..start + len);
        start += len;
    }
    let (first, last) = raw.split_at_mut(spans[6].start);
    let run = |passes: &[(usize, usize, usize, usize)], data: &mut [u8], rows: &mut [&mut [u8]]| {
        let mut pos = 0;
        for &(x0, y0, dx, dy) in passes {
            let pw = w.saturating_sub(x0).div_ceil(dx);
            let ph = h.saturating_sub(y0).div_ceil(dy);
            if pw == 0 || ph == 0 {
                continue;
            }
            let prb = (pw * bits).div_ceil(8);
            let mut prev = vec![0u8; prb];
            for j in 0..ph {
                let row = data.get_mut(pos..=pos + prb)?;
                pos += prb + 1;
                let (ft, cur) = row.split_at_mut(1);
                if !unfilter(ft[0], cur, &prev, bpp) {
                    return None;
                }
                // the row's index among the even or the odd rows
                let dst = &mut *rows[(y0 + j * dy) / 2];
                place(cur, dst, x0, dx, pw, bits);
                prev.copy_from_slice(cur);
            }
        }
        Some(())
    };
    let (a, b) = if h > 1 && w > 1 && first.len() + last.len() >= LARGE_IMAGE {
        std::thread::scope(|s| {
            let t = s.spawn(|| run(&PASSES[6..], last, &mut odd));
            let a = run(&PASSES[..6], first, &mut even);
            (a, t.join().ok().flatten())
        })
    } else {
        (
            run(&PASSES[..6], first, &mut even),
            run(&PASSES[6..], last, &mut odd),
        )
    };
    a?;
    b?;
    Some(out)
}

/// Encodes a PNG file natively; `None` for a file that cannot be decoded.
#[cfg(test)]
pub(crate) fn encode_png(data: &[u8]) -> Option<Encoded> {
    encode_png_with(data, 0, false)
}

/// Encodes one PNG; `workers` extra threads compress its re-encoded streams
/// (0: on this thread).
pub(crate) fn encode_png_with(data: &[u8], workers: usize, best: bool) -> Option<Encoded> {
    let png = parse(data)?;
    if png.interlaced && matches!(png.color_type, 4 | 6) {
        // the alpha split re-encodes every row anyway: no recompression first
        let rows = deinterlace(&png)?;
        let flat = Png {
            interlaced: false,
            rows: Some(&rows),
            ..png
        };
        return encode_parsed(&flat, workers, best);
    }
    if png.interlaced {
        let rows = deinterlace(&png)?;
        let z = crate::objects::zlib_compress(&rows, 6);
        let flat = Png {
            interlaced: false,
            idat: vec![&z],
            ..png
        };
        return encode_parsed(&flat, workers, best);
    }
    encode_parsed(&png, workers, best)
}

fn encode_parsed(png: &Png<'_>, workers: usize, best: bool) -> Option<Encoded> {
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
            let (alpha, mut strips) = with_deflate(workers, decoded_size(png), best, |d| {
                decode(png, d, &mut |row, _, a| {
                    palette_alpha(row, t, png.bit_depth, a);
                })
            });
            let smask = match alpha?.smask {
                Some(a) => Some((smask_dict(w, h, 8), Deflate::assemble(&a, &mut strips)?)),
                None => None,
            };
            Some(Encoded {
                dict: image_dict(w, h, bd, &cs, 1),
                data: copy(),
                flate: true,
                smask,
            })
        }
        (4 | 6, _) => split_alpha(png, &cs, workers, best),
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

/// Bytes of rows per independently compressed strip. Strips are raw deflate
/// streams ended by a sync flush, so they concatenate into one zlib stream
/// (as pigz does); 256 KiB keeps the loss at strip boundaries below 0.1%.
const STRIP: usize = 256 * 1024;

/// One strip: unfiltered rows, each after its PNG filter type byte, and the
/// unfiltered row before them (zeros for the first strip).
struct Strip {
    id: usize,
    rows: Vec<u8>,
    prev: Vec<u8>,
    bpp: usize,
    last: bool,
    level: i32,
    /// The rows are already PNG-filtered (copied from the source's filtered
    /// rows): only compressed.
    prefiltered: bool,
}

/// A compressed strip: raw deflate data, the Adler-32 of its filtered bytes
/// and their number.
struct Done {
    z: Vec<u8>,
    adler: u32,
    len: usize,
}

/// Filters, checksums and compresses strips of rows, on worker threads when
/// there are any. Strips are numbered in submission order;
/// [`Deflate::assemble`] puts one stream's strips back together after the
/// workers are done.
struct Deflate {
    tx: Option<std::sync::mpsc::SyncSender<Strip>>,
    next: std::cell::Cell<usize>,
    done: std::sync::Arc<Mutex<Vec<Option<Done>>>>,
    level: i32,
}

/// PNG-filters a strip in place (last row first, so every row is filtered
/// against its unfiltered predecessor) and compresses it as raw deflate.
fn compress_strip(s: &mut Strip) -> Done {
    use miniz_oxide::deflate::core::{
        compress_to_output, create_comp_flags_from_zip_params, CompressorOxide, TDEFLFlush,
    };
    let rb = s.prev.len();
    let n = if s.prefiltered {
        0
    } else {
        s.rows.len() / (rb + 1)
    };
    let mut tmp = vec![0u8; if s.prefiltered { 0 } else { rb }];
    for i in (0..n).rev() {
        let (before, this) = s.rows.split_at_mut(i * (rb + 1));
        let prev = if i == 0 {
            &s.prev[..]
        } else {
            &before[before.len() - rb..]
        };
        let ft = this[0];
        filter(ft, &this[1..=rb], prev, s.bpp, &mut tmp);
        this[1..=rb].copy_from_slice(&tmp);
    }
    // one compressor per thread, reset for every strip (its tables are large)
    thread_local! {
        static COMPRESSOR: std::cell::RefCell<Option<Box<CompressorOxide>>> =
            const { std::cell::RefCell::new(None) };
    }
    let mut z = Vec::with_capacity(s.rows.len() / 8 + 64);
    let flush = if s.last {
        TDEFLFlush::Finish
    } else {
        TDEFLFlush::Sync
    };
    COMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let c = slot.get_or_insert_with(|| {
            Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(
                s.level, -15, 0,
            )))
        });
        c.reset();
        c.set_format_and_level(miniz_oxide::DataFormat::Raw, s.level.clamp(0, 10) as u8);
        compress_to_output(c, &s.rows, flush, |b| {
            z.extend_from_slice(b);
            true
        });
    });
    Done {
        z,
        adler: adler32(&s.rows),
        len: s.rows.len(),
    }
}

/// Runs `f` with a [`Deflate`] backed by `workers` threads (0: compress
/// inline) at the level for an image of `bytes` decoded bytes, then returns
/// its result and the compressed strips.
fn with_deflate<R>(
    workers: usize,
    bytes: usize,
    best: bool,
    f: impl FnOnce(&Deflate) -> R,
) -> (R, Vec<Option<Done>>) {
    let level = match (bytes >= LARGE_IMAGE, best) {
        (true, true) => 6,
        (true, false) => MANY_LARGE_LEVEL,
        (false, _) => RECOMPRESS_LEVEL,
    };
    // only large images are worth the threads; a few workers and a short queue keep
    // the strips in flight (and the peak memory) small
    let workers = if bytes >= LARGE_IMAGE {
        workers.min(MAX_STRIP_WORKERS)
    } else {
        0
    };
    let done = std::sync::Arc::new(Mutex::new(Vec::new()));
    let r = std::thread::scope(|s| {
        let tx = if workers > 0 {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Strip>(workers);
            let rx = std::sync::Arc::new(Mutex::new(rx));
            for _ in 0..workers {
                let rx = rx.clone();
                let done = done.clone();
                s.spawn(move || loop {
                    let job = match rx.lock() {
                        Ok(r) => r.recv(),
                        Err(_) => break,
                    };
                    let Ok(mut strip) = job else { break };
                    let d = compress_strip(&mut strip);
                    drop(strip.rows);
                    if let Ok(mut all) = done.lock() {
                        store(&mut all, strip.id, d);
                    }
                });
            }
            Some(tx)
        } else {
            None
        };
        let d = Deflate {
            tx,
            next: std::cell::Cell::new(0),
            done: done.clone(),
            level,
        };
        f(&d)
        // `d` (the sender) is dropped here: the workers finish the queue and exit
    });
    let strips = std::sync::Arc::try_unwrap(done)
        .ok()
        .and_then(|m| m.into_inner().ok())
        .unwrap_or_default();
    (r, strips)
}

fn store(all: &mut Vec<Option<Done>>, id: usize, d: Done) {
    if all.len() <= id {
        all.resize_with(id + 1, || None);
    }
    all[id] = Some(d);
}

impl Deflate {
    /// Queues a strip; returns its number and, when it was compressed here, its
    /// buffer for reuse.
    fn submit(
        &self,
        rows: Vec<u8>,
        prev: Vec<u8>,
        bpp: usize,
        last: bool,
        prefiltered: bool,
    ) -> (usize, Option<Vec<u8>>) {
        let id = self.next.get();
        self.next.set(id + 1);
        let strip = Strip {
            id,
            rows,
            prev,
            bpp,
            last,
            level: self.level,
            prefiltered,
        };
        let back = match &self.tx {
            Some(tx) => match tx.send(strip) {
                Ok(()) => None,
                // no worker left (one panicked): compress here
                Err(e) => Some(self.store_now(e.0)),
            },
            None => Some(self.store_now(strip)),
        };
        (id, back)
    }

    fn store_now(&self, mut strip: Strip) -> Vec<u8> {
        let d = compress_strip(&mut strip);
        if let Ok(mut all) = self.done.lock() {
            store(&mut all, strip.id, d);
        }
        let mut rows = strip.rows;
        rows.clear();
        rows
    }

    /// The zlib stream of `p`'s strips.
    fn assemble(p: &Pending, strips: &mut [Option<Done>]) -> Option<Vec<u8>> {
        let mut out = vec![0x78, 0x9C];
        let mut adler = 1;
        for &id in &p.ids {
            let d = strips.get_mut(id)?.take()?;
            out.extend_from_slice(&d.z);
            adler = adler32_combine(adler, d.adler, d.len);
        }
        out.extend_from_slice(&adler.to_be_bytes());
        Some(out)
    }
}

/// A finished row stream whose strips may still be compressing.
struct Pending {
    ids: Vec<usize>,
}

const ADLER_MOD: u32 = 65521;

/// The Adler-32 (RFC 1950) of `data`, summed in four lanes that the
/// compiler vectorises (about twice the speed of a byte loop; wider lanes
/// spill registers on baseline x86-64).
#[allow(clippy::cast_possible_truncation)] // sums are reduced mod 65521
fn adler32(data: &[u8]) -> u32 {
    // the largest block whose sums fit in u32 lanes
    const BLOCK: usize = 5552;
    let m = u64::from(ADLER_MOD);
    let (mut a, mut b) = (1u64, 0u64);
    for block in data.chunks(BLOCK) {
        let mut lanes = block.chunks_exact(4);
        let n = lanes.len() as u64;
        let mut sa = [0u32; 4];
        let mut sp = [0u32; 4];
        for chunk in &mut lanes {
            for ((s, p), &x) in sa.iter_mut().zip(sp.iter_mut()).zip(chunk) {
                *s += u32::from(x);
                *p += *s;
            }
        }
        // byte t of the 4n counts (4n - t) times in b: 4 * (groups from its
        // own to the last) - its lane
        let mut sum_a = 0u64;
        let mut sum_b = 0u64;
        for (k, (&s, &p)) in sa.iter().zip(&sp).enumerate() {
            sum_a += u64::from(s);
            sum_b += 4 * u64::from(p) - k as u64 * u64::from(s);
        }
        b = (b + 4 * n * a + sum_b) % m;
        a = (a + sum_a) % m;
        for &x in lanes.remainder() {
            a += u64::from(x);
            b += a;
        }
        a %= m;
        b %= m;
    }
    ((b << 16) | a) as u32
}

/// The Adler-32 of two byte sequences joined, from their checksums and the
/// second one's length (RFC 1950's sums are linear in the bytes).
#[allow(clippy::cast_possible_truncation)] // reduced mod 65521 first
fn adler32_combine(a1: u32, a2: u32, len2: usize) -> u32 {
    let m = ADLER_MOD;
    let rem = (len2 % m as usize) as u32;
    let (first_a, first_b) = (a1 & 0xFFFF, a1 >> 16);
    let (second_a, second_b) = (a2 & 0xFFFF, a2 >> 16);
    // the second part was summed from 1: shift its sums by the first part's
    let s1 = (first_a + second_a + m - 1) % m;
    let shift = (u64::from(rem) * u64::from(first_a) % u64::from(m)) as u32;
    let s2 = (shift + first_b + second_b + m - rem) % m;
    (s2 << 16) | s1
}

/// A stream of PNG rows, filtered and compressed in strips.
struct RowStream {
    buf: Vec<u8>,
    /// The last row submitted (unfiltered), for the next strip's first row.
    prev: Vec<u8>,
    bpp: usize,
    ids: Vec<usize>,
    /// Rows are pushed already filtered ([`RowStream::prefiltered`]).
    prefiltered: bool,
}

impl RowStream {
    fn new(rowbytes: usize, bpp: usize) -> RowStream {
        RowStream {
            buf: Vec::with_capacity(STRIP + rowbytes + 1),
            prev: vec![0; rowbytes],
            bpp,
            ids: Vec::new(),
            prefiltered: false,
        }
    }

    /// A stream whose rows are pushed already PNG-filtered: they are only
    /// compressed (the split of a source's filtered rows, `split_filtered`).
    fn prefiltered(rowbytes: usize, bpp: usize) -> RowStream {
        RowStream {
            prev: Vec::new(),
            prefiltered: true,
            ..RowStream::new(rowbytes, bpp)
        }
    }

    /// Queues `row`, to be PNG-filtered with filter type `ft` against the
    /// previous row and compressed.
    fn push(&mut self, d: &Deflate, ft: u8, row: &[u8]) {
        self.buf.push(ft);
        self.buf.extend_from_slice(row);
        if self.buf.len() >= STRIP {
            self.flush(d, false);
        }
    }

    fn flush(&mut self, d: &Deflate, last: bool) {
        let rb = self.prev.len();
        let rows = std::mem::take(&mut self.buf);
        let prev = if self.prefiltered {
            Vec::new()
        } else if last {
            std::mem::take(&mut self.prev)
        } else {
            let tail = rows.len().saturating_sub(rb);
            std::mem::replace(&mut self.prev, rows[tail..].to_vec())
        };
        let (id, back) = d.submit(rows, prev, self.bpp, last, self.prefiltered);
        self.ids.push(id);
        if !last {
            // the buffer comes back when the strip was compressed here
            self.buf = back.unwrap_or_else(|| Vec::with_capacity(STRIP + rb + 1));
        }
    }

    fn finish(mut self, d: &Deflate) -> Pending {
        self.flush(d, true);
        Pending { ids: self.ids }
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
    /// The alpha rows, or `None` if every pixel is opaque.
    smask: Option<Pending>,
}

/// Streams the unfiltered rows of a non-interlaced PNG to
/// `each(row, ft, alpha)`, which fills `alpha` with the alpha bytes of the
/// row. The alpha rows are queued on `d` as they come; the result is `None`
/// on a decoding error.
fn decode(png: &Png<'_>, d: &Deflate, each: &mut RowFn<'_>) -> Option<Decoded> {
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
    if let Some(raw) = png.rows {
        for row in raw.chunks_exact(rb + 1).take(png.height as usize) {
            // re-encoded with the Up filter, which suits most images
            each(&row[1..], 2, &mut arow);
            opaque = opaque && arow.iter().all(|&v| v == 255);
            alpha.push(d, 2, &arow);
        }
        let a = alpha.finish(d);
        return Some(Decoded {
            smask: (!opaque).then_some(a),
        });
    }
    let mut prev = vec![0u8; rb];
    let ok = inflate_rows(png, rb, &mut |cur| {
        let ft = cur[0];
        if !unfilter(ft, &mut cur[1..], &prev, bpp) {
            return None;
        }
        each(&cur[1..], ft, &mut arow);
        opaque = opaque && arow.iter().all(|&v| v == 255);
        alpha.push(d, ft, &arow);
        prev.copy_from_slice(&cur[1..]);
        Some(true)
    });
    ok?;
    let a = alpha.finish(d);
    Some(Decoded {
        smask: (!opaque).then_some(a),
    })
}

/// Rows inflated per call of the inflater: about 256 KiB of them.
const INFLATE_CHUNK: usize = 256 * 1024;

/// Inflates a non-interlaced PNG's IDAT stream and calls `each` with every
/// filtered row (its filter type byte first, `rb + 1` bytes, which `each` may
/// change), in order. `each` returns `Some(true)` to go on, `Some(false)` to
/// stop early, `None` on an error. The result is `None` on a decoding error,
/// `Some(false)` when `each` stopped, `Some(true)` after the last row. The
/// zlib checksum is not verified (the row data is checked by its length and
/// filter types).
fn inflate_rows(
    png: &Png<'_>,
    rb: usize,
    each: &mut dyn FnMut(&mut [u8]) -> Option<bool>,
) -> Option<bool> {
    let stride = rb + 1;
    let height = png.height as usize;
    // whole rows per inflate call: fewer calls and copies out of the window
    let per = (INFLATE_CHUNK / stride).clamp(1, height);
    let mut buf = vec![0u8; per * stride];
    let mut filled = 0usize;
    let mut rows = 0usize;
    let mut state = miniz_oxide::inflate::stream::InflateState::new_boxed(
        miniz_oxide::DataFormat::ZLibIgnoreChecksum,
    );
    let mut chunks = png.idat.iter();
    let mut input: &[u8] = chunks.next().copied().unwrap_or(&[]);
    while rows < height {
        // never inflate past the last row
        let want = ((height - rows) * stride).min(buf.len());
        let r = miniz_oxide::inflate::stream::inflate(
            &mut state,
            input,
            &mut buf[filled..want],
            miniz_oxide::MZFlush::None,
        );
        input = &input[r.bytes_consumed..];
        filled += r.bytes_written;
        let whole = filled / stride;
        if whole > 0 {
            for row in buf[..whole * stride].chunks_exact_mut(stride) {
                if !each(row)? {
                    return Some(false);
                }
            }
            rows += whole;
            buf.copy_within(whole * stride..filled, 0);
            filled -= whole * stride;
            continue;
        }
        if r.bytes_consumed == 0 && r.bytes_written == 0 && !input.is_empty() {
            return None;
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
    Some(true)
}

/// Gray+alpha and RGBA without a fully transparent pixel, not interlaced:
/// every PNG filter predicts a byte from the same byte of the pixel to the
/// left, above and above-left, so splitting the *filtered* rows into colour
/// and alpha bytes gives the colour and alpha rows filtered with the same
/// filter (`/Predictor 15` with fewer colours). The colour stream is the
/// filtered bytes recompressed, without unfiltering and refiltering; only
/// the alpha bytes are unfiltered, to see whether the image is opaque. The
/// result is byte for byte what [`split_alpha`]'s general path writes, as
/// the colours are kept when no pixel is fully transparent. `Err(())` (with
/// nothing kept) at the first fully transparent pixel: its colour is
/// replaced (D-091), so the general path has to unfilter the colours.
#[allow(clippy::result_unit_err)]
fn split_filtered(
    png: &Png<'_>,
    cs: &str,
    workers: usize,
    best: bool,
) -> Result<Option<Encoded>, ()> {
    let (w, h, bd) = (png.width, png.height, png.bit_depth);
    let nc = channels(png.color_type) - 1;
    let sz = usize::from(bd / 8);
    let (cb, pb) = (nc * sz, (nc + 1) * sz);
    let rb = w as usize * pb;
    let mut transparent = false;
    let ((color, alpha, ok), mut strips) = with_deflate(workers, decoded_size(png), best, |d| {
        let mut color = RowStream::prefiltered(w as usize * cb, cb);
        let mut alpha = RowStream::prefiltered(w as usize * sz, sz);
        let mut crow = vec![0u8; w as usize * cb];
        let mut arow = vec![0u8; w as usize * sz];
        // the unfiltered alpha row and the one above it
        let mut acur = vec![0u8; w as usize * sz];
        let mut aprev = vec![0u8; w as usize * sz];
        let mut opaque = true;
        // the row above is all 255 (the first row's is all 0)
        let mut prev_opaque = false;
        let ok = inflate_rows(png, rb, &mut |row| {
            let ft = row[0];
            let px = &row[1..];
            match (nc, sz) {
                (3, 1) => {
                    for ((p, c), a) in px
                        .chunks_exact(4)
                        .zip(crow.chunks_exact_mut(3))
                        .zip(arow.iter_mut())
                    {
                        c.copy_from_slice(&p[..3]);
                        *a = p[3];
                    }
                }
                (1, 1) => {
                    for ((p, c), a) in px.chunks_exact(2).zip(crow.iter_mut()).zip(arow.iter_mut())
                    {
                        *c = p[0];
                        *a = p[1];
                    }
                }
                _ => {
                    for ((p, c), a) in px
                        .chunks_exact(pb)
                        .zip(crow.chunks_exact_mut(cb))
                        .zip(arow.chunks_exact_mut(sz))
                    {
                        c.copy_from_slice(&p[..cb]);
                        a.copy_from_slice(&p[cb..]);
                    }
                }
            }
            if opaque_row(ft, &arow, sz, prev_opaque) {
                // the common case, an opaque row: no unfiltering
                if !prev_opaque {
                    aprev.fill(255);
                    prev_opaque = true;
                }
            } else {
                acur.copy_from_slice(&arow);
                if !unfilter(ft, &mut acur, &aprev, sz) {
                    return None;
                }
                if acur.chunks_exact(sz).any(|a| a.iter().all(|&v| v == 0)) {
                    transparent = true;
                    return Some(false);
                }
                prev_opaque = acur.iter().all(|&v| v == 255);
                opaque = opaque && prev_opaque;
                std::mem::swap(&mut acur, &mut aprev);
            }
            color.push(d, ft, &crow);
            alpha.push(d, ft, &arow);
            Some(true)
        });
        (color.finish(d), (!opaque).then(|| alpha.finish(d)), ok)
    });
    if transparent {
        return Err(());
    }
    if ok != Some(true) {
        return Ok(None);
    }
    let encoded = (|| {
        Some(Encoded {
            dict: image_dict(w, h, bd, cs, nc),
            data: Deflate::assemble(&color, &mut strips)?,
            flate: true,
            smask: match &alpha {
                Some(a) => Some((smask_dict(w, h, bd), Deflate::assemble(a, &mut strips)?)),
                None => None,
            },
        })
    })();
    Ok(encoded)
}

/// Puts the `pw` pixels of an Adam7 pass row into the image row `dst`,
/// from column `x0` every `dx` columns (`bits` bits per pixel).
fn place(cur: &[u8], dst: &mut [u8], x0: usize, dx: usize, pw: usize, bits: usize) {
    if bits >= 8 {
        let n = bits / 8;
        for (px, d) in cur
            .chunks_exact(n)
            .zip(dst[x0 * n..].chunks_exact_mut(n).step_by(dx))
        {
            d.copy_from_slice(px);
        }
        return;
    }
    let per = 8 / bits;
    let mask = (1u8 << bits) - 1;
    for i in 0..pw {
        let x = x0 + i * dx;
        let v = (cur[i / per] >> (8 - bits * (i % per + 1))) & mask;
        dst[x / per] |= v << (8 - bits * (x % per + 1));
    }
}

/// Whether the alpha row filtered as `f` with filter type `ft` (samples of
/// `sz` bytes) is all 255, decided from the filtered bytes without
/// unfiltering: with an all-255 row above (`prev_opaque`) the opaque row is
/// all zero under Up and Paeth, 128 then zeros under Average; under Sub it
/// is 255 then zeros. `false` means "unfilter to know".
fn opaque_row(ft: u8, f: &[u8], sz: usize, prev_opaque: bool) -> bool {
    let (first, rest) = f.split_at(sz.min(f.len()));
    let zeros = || rest.iter().all(|&v| v == 0);
    match ft {
        0 => f.iter().all(|&v| v == 255),
        1 => first.iter().all(|&v| v == 255) && zeros(),
        2 | 4 => prev_opaque && first.iter().all(|&v| v == 0) && zeros(),
        3 => prev_opaque && first.iter().all(|&v| v == 128) && zeros(),
        _ => false,
    }
}

/// SPEC §8, D-091: the colour of a fully transparent pixel is never seen, so it
/// becomes the colour of the pixel before it in the row (the pixel above for
/// the leading ones). Logos and icons keep arbitrary colours under alpha 0;
/// uniform runs compress to almost nothing.
fn fill_transparent(crow: &mut [u8], prev: &[u8], alpha: &[u8], cb: usize, ab: usize) {
    let mut seen = false;
    for (x, a) in alpha.chunks_exact(ab).enumerate() {
        let at = x * cb;
        if a.iter().any(|&v| v != 0) {
            seen = true;
        } else if seen {
            crow.copy_within(at - cb..at, at);
        } else {
            crow[at..at + cb].copy_from_slice(&prev[at..at + cb]);
        }
    }
}

/// The size of the decoded pixel data.
fn decoded_size(png: &Png<'_>) -> usize {
    let bits = channels(png.color_type) * usize::from(png.bit_depth);
    (png.width as usize * bits).div_ceil(8) * png.height as usize
}

/// Gray+alpha and RGBA: separate colour and alpha streams.
fn split_alpha(png: &Png<'_>, cs: &str, workers: usize, best: bool) -> Option<Encoded> {
    if png.rows.is_none() {
        if let Ok(e) = split_filtered(png, cs, workers, best) {
            return e;
        }
    }
    split_unfiltered(png, cs, workers, best)
}

/// [`split_alpha`]'s general path: rows unfiltered, fully transparent pixels
/// filled (D-091), refiltered.
fn split_unfiltered(png: &Png<'_>, cs: &str, workers: usize, best: bool) -> Option<Encoded> {
    let (w, h, bd) = (png.width, png.height, png.bit_depth);
    let nc = channels(png.color_type) - 1;
    let sz = usize::from(bd / 8);
    let ((color, alpha), mut strips) = with_deflate(workers, decoded_size(png), best, |d| {
        let mut color = RowStream::new(w as usize * nc * sz, nc * sz);
        let mut crow = vec![0u8; w as usize * nc * sz];
        let mut cprev = vec![0u8; w as usize * nc * sz];
        let alpha = decode(png, d, &mut |row, ft, a| {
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
                    for ((px, c), av) in row.chunks_exact(2).zip(crow.iter_mut()).zip(a.iter_mut())
                    {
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
            fill_transparent(&mut crow, &cprev, a, nc * sz, sz);
            color.push(d, ft, &crow);
            std::mem::swap(&mut crow, &mut cprev);
        });
        (color.finish(d), alpha)
    });
    let alpha = alpha?;
    Some(Encoded {
        dict: image_dict(w, h, bd, cs, nc),
        data: Deflate::assemble(&color, &mut strips)?,
        flate: true,
        smask: match alpha.smask {
            Some(a) => Some((smask_dict(w, h, bd), Deflate::assemble(&a, &mut strips)?)),
            None => None,
        },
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
    let images = order.len().max(1);
    let total = threads.max(1);
    let threads = total.clamp(1, images);
    // the threads the images leave free compress the strips of the large ones
    let per_image = (total / threads).saturating_sub(1);
    // level 6 for the large images of a document with only a few (a logo, a cover):
    // their strips run on idle cores; with many, level 1 keeps the CPU time below the
    // copy-less baseline. The choice depends on the document only, not the machine.
    let large = order
        .iter()
        .filter(|&&i| {
            jobs[i]
                .as_deref()
                .and_then(parse)
                .is_some_and(|p| matches!(p.color_type, 4 | 6) && decoded_size(&p) >= LARGE_IMAGE)
        })
        .count();
    let best = large <= MAX_BEST_IMAGES;
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(&i) = order.get(k) else { break };
                let e = jobs[i]
                    .as_deref()
                    .and_then(|d| encode_png_with(d, per_image, best));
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

    // SPEC §8, D-091: fully transparent pixels take the colour before them;
    // every visible pixel and every alpha value is kept.
    #[test]
    fn s8_transparent_pixels_take_the_colour_before_them() {
        // row 0: transparent, red, transparent; row 1: transparent, transparent, blue
        let px: [[u8; 4]; 6] = [
            [9, 9, 9, 0],
            [255, 0, 0, 255],
            [7, 7, 7, 0],
            [5, 5, 5, 0],
            [6, 6, 6, 0],
            [0, 0, 255, 128],
        ];
        let mut raw = Vec::new();
        for row in px.chunks(3) {
            raw.push(0);
            raw.extend(row.iter().flatten());
        }
        let p = make_png(3, 2, 8, 6, &raw, &[]);
        let e = encode_png(&p).expect("encodes");
        let rgb = unpredict(&inflate(&e.data), 9, 3);
        let a = unpredict(&inflate(&e.smask.expect("alpha").1), 3, 1);
        assert_eq!(a, [0, 255, 0, 0, 0, 128]);
        // the leading pixel of row 0 takes the (zero) row above; the others the
        // pixel before them
        assert_eq!(&rgb[..9], &[0, 0, 0, 255, 0, 0, 255, 0, 0]);
        assert_eq!(&rgb[9..], &[0, 0, 0, 255, 0, 0, 0, 0, 255]);
    }

    // SPEC §8: large images are compressed in strips on worker threads; the
    // strips form one valid zlib stream, whatever the number of workers.
    #[test]
    fn s8_strips_form_one_stream() {
        let (w, h) = (1100u32, 1000u32);
        let mut raw = Vec::new();
        for y in 0..h {
            raw.push((y % 5) as u8);
            for x in 0..w {
                let v = (x * 7 + y * 13) as u8;
                raw.extend_from_slice(&[v, v ^ 0x55, v.wrapping_mul(3), 255 - (x % 200) as u8]);
            }
        }
        let p = make_png(w, h, 8, 6, &raw, &[]);
        let one = encode_png_with(&p, 0, true).expect("encodes");
        let four = encode_png_with(&p, 4, true).expect("encodes");
        assert!(w as usize * h as usize * 4 > LARGE_IMAGE.max(2 * STRIP));
        assert_eq!(one.data, four.data);
        assert_eq!(inflate(&one.data).len(), (w as usize * 3 + 1) * h as usize);
        let sm = four.smask.expect("alpha").1;
        assert_eq!(inflate(&sm).len(), (w as usize + 1) * h as usize);
    }

    // SPEC §8: the own Adler-32 is RFC 1950's (the reference crate), at every
    // length around the block and lane sizes.
    #[test]
    fn s8_adler32_matches_the_reference() {
        let data: Vec<u8> = (0..40_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        for n in [0, 1, 15, 16, 17, 5535, 5536, 5537, 5552, 11_073, 40_000] {
            assert_eq!(
                adler32(&data[..n]),
                adler2::adler32_slice(&data[..n]),
                "{n}"
            );
        }
        let ff = vec![255u8; 100_000];
        assert_eq!(adler32(&ff), adler2::adler32_slice(&ff));
    }

    // SPEC §8: an alpha image without fully transparent pixels is split from
    // its filtered rows; the streams are those of the general path, for every
    // filter type, 8 and 16 bits, gray and RGB, opaque or not.
    #[test]
    fn s8_filtered_split_equals_the_general_path() {
        for (ct, bd, alpha_min) in [
            (6u8, 8u8, 1u8),
            (6, 8, 255),
            (4, 8, 7),
            (6, 16, 3),
            (4, 16, 255),
        ] {
            let (w, h) = (300u32, 900u32);
            let ch = if ct == 6 { 4 } else { 2 };
            let bps = usize::from(bd / 8);
            let mut raw = Vec::new();
            let mut prev = vec![0u8; w as usize * ch * bps];
            for y in 0..h {
                let ft = (y % 5) as u8;
                let mut row = Vec::new();
                for x in 0..w {
                    for c in 0..ch {
                        let v = if c == ch - 1 && alpha_min == 0 {
                            // opaque rows, and a translucent one every seventh
                            if y % 7 == 3 {
                                1.max((x * 3 + y) as u8)
                            } else {
                                255
                            }
                        } else if c == ch - 1 {
                            alpha_min.max((x * 3 + y) as u8)
                        } else {
                            (x * 7 + y * 13 + c as u32 * 31) as u8
                        };
                        for _ in 0..bps {
                            row.push(v);
                        }
                    }
                }
                let mut f = vec![0u8; row.len()];
                filter(ft, &row, &prev, ch * bps, &mut f);
                raw.push(ft);
                raw.extend_from_slice(&f);
                prev = row;
            }
            let p = make_png(w, h, bd, ct, &raw, &[]);
            let png = parse(&p).expect("parses");
            let cs = color_space(&png).expect("colour space");
            for workers in [0, 3] {
                let fast = split_filtered(&png, &cs, workers, true)
                    .expect("no transparent pixel")
                    .expect("encodes");
                let slow = split_unfiltered(&png, &cs, workers, true).expect("encodes");
                assert_eq!(fast.data, slow.data, "ct {ct} bd {bd}");
                assert_eq!(
                    fast.smask.map(|s| s.1),
                    slow.smask.map(|s| s.1),
                    "ct {ct} bd {bd}"
                );
            }
        }
        // a fully transparent pixel goes to the general path
        let raw = [0u8, 10, 20, 30, 0, 40, 50, 60, 255];
        let p = make_png(2, 1, 8, 6, &raw, &[]);
        let png = parse(&p).expect("parses");
        assert!(split_filtered(&png, "/DeviceRGB", 0, false).is_err());
    }

    #[test]
    #[ignore = "timing probe: FOLIO_PNG=file.png"]
    fn time_png() {
        let Ok(f) = std::env::var("FOLIO_PNG") else {
            return;
        };
        if f.contains(',') {
            // several files: the document path, on all threads
            let jobs: Vec<Option<Vec<u8>>> = f.split(',').map(|p| std::fs::read(p).ok()).collect();
            let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
            for _ in 0..5 {
                let t = std::time::Instant::now();
                let e = encode_all(&jobs, threads);
                let size: usize = e
                    .iter()
                    .flatten()
                    .map(|e| e.data.len() + e.smask.as_ref().map_or(0, |s| s.1.len()))
                    .sum();
                eprintln!(
                    "{} images, {threads} threads: {:?} {size}",
                    jobs.len(),
                    t.elapsed()
                );
            }
            return;
        }
        let d = std::fs::read(f).expect("file");
        for w in [0, 3, 7, 15] {
            let t = std::time::Instant::now();
            let e = encode_png_with(&d, w, true).expect("encodes");
            eprintln!(
                "workers {w}: {:?} {} + {}",
                t.elapsed(),
                e.data.len(),
                e.smask.map_or(0, |s| s.1.len())
            );
        }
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
