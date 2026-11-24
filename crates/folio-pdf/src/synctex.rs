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

/// The `SyncTeX` boxes of one page as the (parallel) page writer records them: a box
/// whose list has no point before its first glyph takes the last point before it,
/// which may be on an earlier page ([`resolve_pages`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct PageSync {
    /// The boxes; `None` sources wait for the previous pages' last point.
    pub boxes: Vec<(Option<Source>, SyncBox)>,
    /// The last point of the page.
    pub last: Option<Source>,
}

/// Fills in the sources the page writer could not know (continuation lines at the top
/// of a page) from the last point of the pages before, in page order; boxes before the
/// document's first point are left out.
pub(crate) fn resolve_pages(pages: Vec<(PageSync, i64, i64)>) -> Vec<SyncPage> {
    let mut carry = None;
    pages
        .into_iter()
        .map(|(p, width, height)| {
            let boxes = p
                .boxes
                .into_iter()
                .filter_map(|(s, mut b)| {
                    b.source = s.or(carry)?;
                    Some(b)
                })
                .collect();
            carry = p.last.or(carry);
            SyncPage {
                width,
                height,
                boxes,
            }
        })
        .collect()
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
            // keep: the page as one vbox, so every box has a parent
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
    let raw = miniz_oxide::deflate::compress_to_vec(data, 6);
    let mut out = Vec::with_capacity(raw.len() + 18);
    // keep: magic, deflate, no flags, no mtime, no extra flags, unknown OS
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]);
    out.extend_from_slice(&raw);
    out.extend_from_slice(&crc32(data).to_le_bytes());
    #[allow(clippy::cast_possible_truncation)] // keep: ISIZE is the length mod 2^32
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
                    source: 99, // keep: generated text: left out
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
        let raw = miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).expect("inflate");
        assert_eq!(raw, t.as_bytes());
    }

    /// SPEC §9.4: a box with no point of its own takes the last point before it, also
    /// across pages; boxes before the first point are left out.
    #[test]
    fn s9_4_continuation_lines_take_the_previous_point() {
        let b = |v| SyncBox {
            h: 0,
            v,
            width: 1,
            height: 1,
            depth: 0,
            source: 0,
            points: Vec::new(),
        };
        let p1 = PageSync {
            boxes: vec![(None, b(1)), (Some(5), b(2)), (None, b(3))],
            last: Some(7),
        };
        let p2 = PageSync {
            boxes: vec![(None, b(4))],
            last: None,
        };
        let pages = resolve_pages(vec![(p1, 10, 10), (p2, 10, 10)]);
        let src: Vec<Vec<(i64, u32)>> = pages
            .iter()
            .map(|p| p.boxes.iter().map(|b| (b.v, b.source)).collect())
            .collect();
        // keep: the writer gives (None, box 3) only when no point precedes it on its page
        assert_eq!(src, vec![vec![(2, 5)], vec![(4, 7)]]);
    }
}
