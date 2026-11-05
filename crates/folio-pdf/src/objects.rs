//! The PDF object writer: indirect objects, object streams and the
//! cross-reference stream (PDF 1.5, SPEC §8).
//!
//! The byte-level interface mirrors pdfTeX's `pdf_begin_dict`/
//! `pdf_begin_stream`/... procedures so that `slimtex-fonts` and
//! `slimtex-images` can write into it through their writer traits.

use slimtex_images::deflate::zlib_compress;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// One finished object: its body without `N 0 obj`/`endobj`.
#[derive(Debug, Clone)]
struct Obj {
    body: Vec<u8>,
    /// May go into an object stream (pdfTeX's `pdf_os_level > 0`, no stream).
    compressible: bool,
}

/// Collects objects and assembles the file.
#[derive(Debug)]
pub(crate) struct Objects {
    next: i32,
    objs: BTreeMap<i32, Obj>,
    cur: Option<(i32, Vec<u8>, i32)>,
    is_stream: bool,
    last_byte: u8,
    zipping: bool,
    zbuf: Vec<u8>,
    length_offset: Option<usize>,
    save_offset: usize,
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
            cur: None,
            is_stream: false,
            last_byte: 0,
            zipping: false,
            zbuf: Vec::new(),
            length_offset: None,
            save_offset: 0,
            compress_level,
            object_streams,
        }
    }

    pub fn alloc(&mut self) -> i32 {
        let n = self.next;
        self.next += 1;
        n
    }

    fn push(&mut self, b: &[u8]) {
        if self.zipping {
            self.zbuf.extend_from_slice(b);
        } else if let Some((_, buf, _)) = &mut self.cur {
            buf.extend_from_slice(b);
        }
    }

    fn finish(&mut self) {
        if let Some((n, body, level)) = self.cur.take() {
            let compressible = level > 0 && !self.is_stream;
            self.objs.insert(n, Obj { body, compressible });
        }
        self.is_stream = false;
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
        let _ = write!(String::new(), "{filter}");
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

impl slimtex_fonts::PdfWriter for Objects {
    fn new_objnum(&mut self) -> i32 {
        self.alloc()
    }
    fn begin_obj(&mut self, objnum: i32, os_level: i32) {
        self.finish();
        self.cur = Some((objnum, Vec::new(), os_level));
    }
    fn end_obj(&mut self) {
        self.finish();
    }
    fn begin_dict(&mut self, objnum: i32, os_level: i32) {
        self.finish();
        self.cur = Some((objnum, b"<<\n".to_vec(), os_level));
    }
    fn end_dict(&mut self) {
        self.push(b">>\n");
        self.finish();
    }
    fn begin_stream(&mut self) {
        slimtex_images::PdfOut::begin_stream(self);
    }
    fn end_stream(&mut self) {
        slimtex_images::PdfOut::end_stream(self);
    }
    fn out(&mut self, bytes: &[u8]) {
        slimtex_images::PdfOut::puts(self, bytes);
    }
}

impl slimtex_images::PdfOut for Objects {
    fn new_objnum(&mut self) -> i32 {
        self.alloc()
    }
    fn puts(&mut self, s: &[u8]) {
        self.push(s);
        if let Some(&c) = s.last() {
            self.last_byte = c;
        }
    }
    fn out_raw(&mut self, s: &[u8]) {
        self.push(s);
    }
    fn last_byte(&self) -> u8 {
        self.last_byte
    }
    fn set_last_byte(&mut self, b: u8) {
        self.last_byte = b;
    }
    fn begin_stream(&mut self) {
        self.is_stream = true;
        let level = self.compress_level;
        if let Some((_, buf, _)) = &mut self.cur {
            buf.extend_from_slice(b"/Length           \n");
            self.length_offset = Some(buf.len() - 11);
            if level > 0 {
                buf.extend_from_slice(b"/Filter /FlateDecode\n>>\nstream\n");
                self.zipping = true;
                self.zbuf.clear();
            } else {
                buf.extend_from_slice(b">>\nstream\n");
                self.save_offset = buf.len();
            }
        }
        self.last_byte = b'\n';
    }
    fn end_stream(&mut self) {
        self.is_stream = true;
        let zipping = std::mem::replace(&mut self.zipping, false);
        let z = if zipping {
            Some(zlib_compress(&self.zbuf, self.compress_level))
        } else {
            None
        };
        self.zbuf.clear();
        let length_offset = self.length_offset.take();
        let save = self.save_offset;
        if let Some((_, buf, _)) = &mut self.cur {
            let len = if let Some(z) = z {
                buf.extend_from_slice(&z);
                z.len()
            } else {
                buf.len().saturating_sub(save)
            };
            if let Some(o) = length_offset {
                let s = len.to_string();
                if s.len() <= 10 {
                    buf[o..o + s.len()].copy_from_slice(s.as_bytes());
                }
            }
            buf.extend_from_slice(b"\nendstream\n");
        }
        self.finish();
    }
    fn begin_dict(&mut self, objnum: i32, os_level: i32) {
        slimtex_fonts::PdfWriter::begin_dict(self, objnum, os_level);
    }
    fn end_dict(&mut self) {
        slimtex_fonts::PdfWriter::end_dict(self);
    }
    fn begin_obj(&mut self, objnum: i32, os_level: i32) {
        slimtex_fonts::PdfWriter::begin_obj(self, objnum, os_level);
    }
    fn end_obj(&mut self) {
        self.finish();
    }
    fn flush(&mut self) {}
    fn compress_level(&self) -> i32 {
        self.compress_level
    }
}
