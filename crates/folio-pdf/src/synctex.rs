//! `SyncTeX` output (SPEC §9.4): the `<job>.synctex.gz` file viewers and editors use to
//! jump between PDF positions and source lines, in the format pdfTeX writes
//! (`synctex` 1.x reads it).
//!
//! The PDF writer collects one [`SyncBox`] per placed horizontal list that holds
//! glyphs (a line of text, a heading, a cell) and one [`SyncPoint`] per
//! `Whatsit::Source` in it. Sources are bytes of the parsed text; the caller maps
//! them to an input file and a line when writing the file.

/// A source position: a byte of the text folio parsed.
pub type Source = u32;

/// A point of the PDF that starts material from `source` (a word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncPoint {
    /// Horizontal position, sp from the left edge of the page.
    pub h: i64,
    /// Baseline, sp from the top edge of the page.
    pub v: i64,
    /// Where the material comes from.
    pub source: Source,
}

/// A placed horizontal list with text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncBox {
    /// Reference point (left end of the baseline), sp from the page's top-left corner.
    pub h: i64,
    /// See `h`.
    pub v: i64,
    /// Width, sp.
    pub width: i64,
    /// Height above the baseline, sp.
    pub height: i64,
    /// Depth below the baseline, sp.
    pub depth: i64,
    /// The first source point in the box, or the last one before it.
    pub source: Source,
    /// The source points in the box, in output order.
    pub points: Vec<SyncPoint>,
}

/// The boxes of one page, in output order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPage {
    /// Page width, sp.
    pub width: i64,
    /// Page height, sp.
    pub height: i64,
    /// The boxes.
    pub boxes: Vec<SyncBox>,
}

/// Writes the uncompressed `SyncTeX` text. `inputs` are the input file names as the
/// records refer to them (tag `i + 1` is `inputs[i]`); `resolve` maps a source to
/// `(tag, line)`, `None` for generated text, whose boxes and points are left out.
pub fn synctex_text(
    pages: &[SyncPage],
    inputs: &[String],
    resolve: &dyn Fn(Source) -> Option<(u32, u32)>,
) -> String {
    use std::fmt::Write as _;
    let mut s = String::from("SyncTeX Version:1\n");
    for (i, name) in inputs.iter().enumerate() {
        let _ = writeln!(s, "Input:{}:{name}", i + 1);
    }
    s.push_str("Output:pdf\nMagnification:1000\nUnit:1\nX Offset:0\nY Offset:0\nContent:\n");
    let mut count = 0usize;
    for (n, page) in pages.iter().enumerate() {
        let boxes: Vec<(&SyncBox, (u32, u32))> = page
            .boxes
            .iter()
            .filter_map(|b| resolve(b.source).map(|t| (b, t)))
            .collect();
        let _ = writeln!(s, "{{{}", n + 1);
        if let Some((_, (tag, line))) = boxes.first() {
            // the page as one vbox, so every box has a parent
            let _ = writeln!(
                s,
                "[{tag},{line}:0,{h}:{w},{h},0",
                h = page.height,
                w = page.width
            );
            for (b, (tag, line)) in &boxes {
                let _ = writeln!(
                    s,
                    "({tag},{line}:{},{}:{},{},{}",
                    b.h, b.v, b.width, b.height, b.depth
                );
                for p in &b.points {
                    if let Some((tag, line)) = resolve(p.source) {
                        let _ = writeln!(s, "g{tag},{line}:{},{}", p.h, p.v);
                        count += 1;
                    }
                }
                s.push_str(")\n");
                count += 2;
            }
            s.push_str("]\n");
            count += 2;
        }
        let _ = writeln!(s, "}}{}", n + 1);
    }
    let _ = write!(s, "Postamble:\nCount:{count}\nPost scriptum:\n");
    s
}

/// `data` as a gzip file (RFC 1952), as `.synctex.gz` is.
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let z = slimtex_images::deflate::zlib_compress(data, 6);
    // a zlib stream is a 2-byte header, the raw deflate data and an Adler-32
    let raw = z.get(2..z.len().saturating_sub(4)).unwrap_or_default();
    let mut out = Vec::with_capacity(raw.len() + 18);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]);
    out.extend_from_slice(raw);
    out.extend_from_slice(&crc32(data).to_le_bytes());
    #[allow(clippy::cast_possible_truncation)] // ISIZE is the length mod 2^32
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in (0u32..).zip(table.iter_mut()) {
        let mut c = i;
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    !data.iter().fold(!0u32, |c, &b| {
        table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s9_4_records_and_gzip() {
        let page = SyncPage {
            width: 100,
            height: 200,
            boxes: vec![
                SyncBox {
                    h: 10,
                    v: 20,
                    width: 50,
                    height: 7,
                    depth: 2,
                    source: 3,
                    points: vec![SyncPoint {
                        h: 10,
                        v: 20,
                        source: 3,
                    }],
                },
                SyncBox {
                    h: 10,
                    v: 40,
                    width: 50,
                    height: 7,
                    depth: 2,
                    source: 99, // generated text: left out
                    points: vec![],
                },
            ],
        };
        let t = synctex_text(&[page], &["./main.tex".into()], &|s| {
            (s < 50).then_some((1, s + 1))
        });
        assert!(
            t.starts_with("SyncTeX Version:1\nInput:1:./main.tex\n"),
            "{t}"
        );
        assert!(
            t.contains("{1\n[1,4:0,200:100,200,0\n(1,4:10,20:50,7,2\ng1,4:10,20\n)\n]\n}1\n"),
            "{t}"
        );
        assert!(t.ends_with("Postamble:\nCount:5\nPost scriptum:\n"), "{t}");
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let gz = gzip(t.as_bytes());
        assert_eq!(&gz[..3], &[0x1f, 0x8b, 8]);
    }
}
