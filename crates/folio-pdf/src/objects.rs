//! The PDF object writer: indirect objects, object streams and the
//! cross-reference stream (PDF 1.5, SPEC §8).
//!
//! Streams are compressed with zlib-format Flate (`miniz_oxide`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// zlib-format Flate compression of `data` at `level` (1–9).
pub(crate) fn zlib_compress(data: &[u8], level: i32) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, level.clamp(1, 9) as u8)
}

/// One finished object: its body without `N 0 obj`/`endobj`.
#[derive(Debug, Clone)]
struct Obj {
    body: Vec<u8>,
    /// May go into an object stream (not a stream itself).
    compressible: bool,
}

/// Collects objects and assembles the file.
#[derive(Debug)]
pub(crate) struct Objects {
    next: i32,
    objs: BTreeMap<i32, Obj>,
    /// zlib level (0 = no compression).
    pub compress_level: i32,
    /// Put small objects into object streams.
    pub object_streams: bool,
}

impl Objects {
    pub fn new(compress_level: i32, object_streams: bool) -> Objects {
        Objects {
            next: 1,
            objs: BTreeMap::new(),
            compress_level,
            object_streams,
        }
    }

    pub fn alloc(&mut self) -> i32 {
        let n = self.next;
        self.next += 1;
        n
    }

    /// Adds a complete non-stream object (e.g. `<< /Type /Page ... >>`).
    pub fn add(&mut self, n: i32, body: impl Into<Vec<u8>>) {
        self.objs.insert(
            n,
            Obj {
                body: body.into(),
                compressible: true,
            },
        );
    }

    /// Adds a stream object with dictionary entries `dict` (without `<<>>`
    /// and `/Length`), compressing `data` if compression is on.
    pub fn add_stream(&mut self, n: i32, dict: &str, data: &[u8]) {
        let mut body = Vec::with_capacity(data.len() / 2 + 64);
        let (data, filter) = if self.compress_level > 0 {
            (
                zlib_compress(data, self.compress_level),
                "/Filter /FlateDecode ",
            )
        } else {
            (data.to_vec(), "")
        };
        body.extend_from_slice(
            format!("<< {dict} {filter}/Length {} >>\nstream\n", data.len()).as_bytes(),
        );
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\nendstream\n");
        self.objs.insert(
            n,
            Obj {
                body,
                compressible: false,
            },
        );
    }

    /// Adds a stream object whose `data` is already encoded (`flate` says
    /// whether `/Filter /FlateDecode` applies), with dictionary entries
    /// `dict` (without `<<>>` and `/Length`).
    pub fn add_encoded_stream(&mut self, n: i32, dict: &str, data: &[u8], flate: bool) {
        let filter = if flate { "/Filter /FlateDecode " } else { "" };
        let mut body = Vec::with_capacity(data.len() + dict.len() + 64);
        body.extend_from_slice(
            format!("<< {dict} {filter}/Length {} >>\nstream\n", data.len()).as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream\n");
        self.objs.insert(
            n,
            Obj {
                body,
                compressible: false,
            },
        );
    }

    /// Assembles the file: header, objects (small ones in object streams),
    /// cross-reference stream and trailer.
    pub fn assemble(mut self, root: i32, info: i32, id: [u8; 16]) -> Vec<u8> {
        let mut out: Vec<u8> = b"%PDF-1.5\n%\xD0\xD4\xC5\xD8\n".to_vec();
        // (type, field2, field3) per object number
        let mut xref: BTreeMap<i32, (u8, u64, u32)> = BTreeMap::new();
        let mut packed: Vec<(i32, Vec<u8>)> = Vec::new();
        let objs = std::mem::take(&mut self.objs);
        for (n, o) in objs {
            if o.compressible && self.object_streams && self.compress_level > 0 {
                packed.push((n, o.body));
            } else {
                xref.insert(n, (1, out.len() as u64, 0));
                out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
                out.extend_from_slice(&o.body);
                if out.last() != Some(&b'\n') {
                    out.push(b'\n');
                }
                out.extend_from_slice(b"endobj\n");
            }
        }
        // object streams of up to 100 objects each, as pdfTeX does
        for chunk in packed.chunks(100) {
            let stm = self.alloc();
            let mut index = String::new();
            let mut data = Vec::new();
            for (i, (n, body)) in chunk.iter().enumerate() {
                let _ = write!(index, "{} {} ", n, data.len());
                data.extend_from_slice(body);
                data.push(b'\n');
                xref.insert(*n, (2, stm as u64, i as u32));
            }
            index.pop();
            index.push('\n');
            let first = index.len();
            let mut content = index.into_bytes();
            content.extend_from_slice(&data);
            let z = zlib_compress(&content, self.compress_level);
            xref.insert(stm, (1, out.len() as u64, 0));
            out.extend_from_slice(
                format!("{stm} 0 obj\n<< /Type /ObjStm /N {} /First {first} /Filter /FlateDecode /Length {} >>\nstream\n", chunk.len(), z.len())
                    .as_bytes(),
            );
            out.extend_from_slice(&z);
            out.extend_from_slice(b"\nendstream\nendobj\n");
        }
        // cross-reference stream
        let xref_num = self.alloc();
        let xref_off = out.len() as u64;
        xref.insert(xref_num, (1, xref_off, 0));
        let size = xref_num + 1;
        let mut rows = Vec::with_capacity(size as usize * 7);
        for n in 0..size {
            let (t, a, b) = match xref.get(&n) {
                Some(&e) => e,
                None => (0, 0, if n == 0 { 65535 } else { 0 }),
            };
            rows.push(t);
            rows.extend_from_slice(&(a as u32).to_be_bytes());
            rows.extend_from_slice(&(b as u16).to_be_bytes());
        }
        let hex = id.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02X}");
            s
        });
        let (data, filter) = if self.compress_level > 0 {
            (
                zlib_compress(&rows, self.compress_level),
                "/Filter /FlateDecode ",
            )
        } else {
            (rows, "")
        };
        out.extend_from_slice(
            format!(
                "{xref_num} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root {root} 0 R /Info {info} 0 R /ID [<{hex}> <{hex}>] {filter}/Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&data);
        out.extend_from_slice(b"\nendstream\nendobj\n");
        out.extend_from_slice(format!("startxref\n{xref_off}\n%%EOF\n").as_bytes());
        out
    }

    /// The content of all objects, for computing a deterministic `/ID`.
    pub fn digest(&self) -> [u8; 16] {
        let mut m = crate::md5::Md5::new();
        for (n, o) in &self.objs {
            m.update(&n.to_be_bytes());
            m.update(&o.body);
        }
        m.finish()
    }
}
