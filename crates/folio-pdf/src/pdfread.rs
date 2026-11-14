//! Reading PDF files for inclusion (SPEC §8, "Images"; ISO 32000-1 §7): the object
//! syntax, cross-reference tables and streams (with `/Prev` chains and hybrid
//! `/XRefStm` files), object streams, the standard filters, and the page tree with its
//! inherited attributes. A page becomes a Form `XObject` (§8.10) whose resources are
//! copied deep, with fresh object numbers, by [`Copier`].
//!
//! Encrypted files are rejected. A file whose cross-reference data is damaged is read by
//! scanning it for `N G obj` headers.

// Names follow ISO 32000 (W, n, g, ...); PDF numbers are f64 by definition.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::float_cmp
)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// A PDF object.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    /// A real number, as written (so that copies are exact).
    Real(String),
    Str(Vec<u8>),
    Name(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32, u16),
    Stream(Dict, Vec<u8>),
}

pub(crate) type Dict = Vec<(Vec<u8>, Obj)>;

pub(crate) fn get<'a>(d: &'a Dict, key: &str) -> Option<&'a Obj> {
    d.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v)
}

impl Obj {
    fn num(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) => r.parse().ok(),
            _ => None,
        }
    }
    fn int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            Obj::Real(r) => r.parse::<f64>().ok().map(|f| f as i64),
            _ => None,
        }
    }
    fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }
    fn name_is(&self, n: &str) -> bool {
        matches!(self, Obj::Name(x) if x == n.as_bytes())
    }
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | 0)
}

fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if is_ws(c) {
                self.i += 1;
            } else if c == b'%' {
                while self.i < self.b.len() && !matches!(self.b[self.i], b'\r' | b'\n') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &[u8] {
        self.skip();
        let s = self.i;
        while self.i < self.b.len() && !is_ws(self.b[self.i]) && !is_delim(self.b[self.i]) {
            self.i += 1;
        }
        &self.b[s..self.i]
    }

    fn peek_word(&mut self) -> Vec<u8> {
        let save = self.i;
        let w = self.word().to_vec();
        self.i = save;
        w
    }

    fn uint(&mut self) -> Option<u64> {
        let w = self.word();
        if w.is_empty() || !w.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(w).ok()?.parse().ok()
    }

    /// Parses one object (no stream data; `R` references are recognised).
    fn obj(&mut self, depth: u32) -> Option<Obj> {
        if depth > 64 {
            return None;
        }
        self.skip();
        let c = *self.b.get(self.i)?;
        match c {
            b'/' => {
                self.i += 1;
                let s = self.i;
                while self.i < self.b.len() && !is_ws(self.b[self.i]) && !is_delim(self.b[self.i]) {
                    self.i += 1;
                }
                let raw = &self.b[s..self.i];
                let mut n = Vec::with_capacity(raw.len());
                let mut k = 0;
                while k < raw.len() {
                    if raw[k] == b'#' && k + 2 < raw.len() {
                        if let Ok(v) =
                            u8::from_str_radix(std::str::from_utf8(&raw[k + 1..k + 3]).ok()?, 16)
                        {
                            n.push(v);
                            k += 3;
                            continue;
                        }
                    }
                    n.push(raw[k]);
                    k += 1;
                }
                Some(Obj::Name(n))
            }
            b'(' => Some(Obj::Str(self.literal())),
            b'<' if self.b.get(self.i + 1) == Some(&b'<') => {
                self.i += 2;
                let mut d = Dict::new();
                loop {
                    self.skip();
                    match self.b.get(self.i) {
                        Some(b'>') => {
                            self.i += 2;
                            break;
                        }
                        Some(b'/') => {
                            let Obj::Name(k) = self.obj(depth + 1)? else {
                                return None;
                            };
                            let v = self.obj(depth + 1)?;
                            d.push((k, v));
                        }
                        Some(_) => {
                            // a stray token: skip it
                            self.obj(depth + 1)?;
                        }
                        None => return None,
                    }
                }
                Some(Obj::Dict(d))
            }
            b'<' => {
                self.i += 1;
                let mut out = Vec::new();
                let mut hi: Option<u8> = None;
                while let Some(&c) = self.b.get(self.i) {
                    self.i += 1;
                    if c == b'>' {
                        break;
                    }
                    if let Some(v) = (c as char).to_digit(16) {
                        match hi.take() {
                            Some(h) => out.push(h * 16 + v as u8),
                            None => hi = Some(v as u8),
                        }
                    }
                }
                if let Some(h) = hi {
                    out.push(h * 16);
                }
                Some(Obj::Str(out))
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.skip();
                    match self.b.get(self.i) {
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        Some(_) => a.push(self.obj(depth + 1)?),
                        None => return None,
                    }
                }
                Some(Obj::Array(a))
            }
            _ => {
                let w = self.word().to_vec();
                if w.is_empty() {
                    self.i += 1;
                    return Some(Obj::Null);
                }
                match w.as_slice() {
                    b"null" => return Some(Obj::Null),
                    b"true" => return Some(Obj::Bool(true)),
                    b"false" => return Some(Obj::Bool(false)),
                    _ => {}
                }
                let s = std::str::from_utf8(&w).ok()?;
                if let Ok(i) = s.parse::<i64>() {
                    // `n g R`?
                    let save = self.i;
                    if let Some(g) = self.uint() {
                        if self.word() == b"R" && i >= 0 {
                            return Some(Obj::Ref(i as u32, g as u16));
                        }
                    }
                    self.i = save;
                    return Some(Obj::Int(i));
                }
                if s.parse::<f64>().is_ok() {
                    let t = if s.starts_with('.') {
                        format!("0{s}")
                    } else if let Some(r) = s.strip_prefix("-.") {
                        format!("-0.{r}")
                    } else {
                        s.to_string()
                    };
                    return Some(Obj::Real(t));
                }
                // an unknown keyword (e.g. `endobj` of a broken object)
                Some(Obj::Null)
            }
        }
    }

    fn literal(&mut self) -> Vec<u8> {
        self.i += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(&c) = self.b.get(self.i) {
            self.i += 1;
            match c {
                b'\\' => {
                    let Some(&e) = self.b.get(self.i) else { break };
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.b.get(self.i) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        b'\r' => {
                            if self.b.get(self.i) == Some(&b'\n') {
                                self.i += 1;
                            }
                        }
                        b'\n' => {}
                        _ => out.push(e),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
        out
    }
}

/// Where an object is.
#[derive(Clone, Copy, Debug)]
enum Loc {
    Offset(usize),
    InStream(u32, u32),
}

/// A PDF file opened for reading.
pub(crate) struct PdfDoc {
    data: std::sync::Arc<Vec<u8>>,
    xref: HashMap<u32, Loc>,
    trailer: Dict,
    objstm: std::cell::RefCell<HashMap<u32, std::sync::Arc<Vec<(u32, Obj)>>>>,
}

impl std::fmt::Debug for PdfDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfDoc")
            .field("objects", &self.xref.len())
            .finish_non_exhaustive()
    }
}

/// A page box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PdfBox {
    /// `/MediaBox`.
    Media,
    /// `/CropBox` (graphicx's default).
    #[default]
    Crop,
    /// `/BleedBox`.
    Bleed,
    /// `/TrimBox`.
    Trim,
    /// `/ArtBox`.
    Art,
}

impl PdfBox {
    /// graphicx's `pagebox` key values (`mediabox`, `cropbox`, ...).
    pub fn from_key(s: &str) -> Option<PdfBox> {
        Some(match s.trim() {
            "mediabox" => PdfBox::Media,
            "cropbox" => PdfBox::Crop,
            "bleedbox" => PdfBox::Bleed,
            "trimbox" => PdfBox::Trim,
            "artbox" => PdfBox::Art,
            _ => return None,
        })
    }
}

/// A page, ready to become a Form `XObject`.
#[derive(Debug)]
pub(crate) struct Page {
    /// The box (llx, lly, urx, ury) in default user space.
    pub bbox: [f64; 4],
    /// `/Rotate` (0, 90, 180 or 270).
    pub rotate: i64,
    pub resources: Obj,
    pub group: Option<Obj>,
    /// The content stream(s), decoded and joined when there are several.
    pub content: Vec<u8>,
    /// `/Filter` and `/DecodeParms` that still apply to `content`.
    pub filter: Option<(Obj, Option<Obj>)>,
}

impl Page {
    /// The size of the placed form in bp (after rotation).
    pub fn size(&self) -> (f64, f64) {
        let (w, h) = (self.bbox[2] - self.bbox[0], self.bbox[3] - self.bbox[1]);
        if self.rotate % 180 == 0 {
            (w, h)
        } else {
            (h, w)
        }
    }

    /// The form matrix: the box's lower-left corner to the origin, rotated clockwise
    /// by `/Rotate` (ISO 32000-1 §8.10.1, §14.11).
    pub fn matrix(&self) -> Option<[f64; 6]> {
        let [x0, y0, x1, y1] = self.bbox;
        let m = match self.rotate {
            90 => [0.0, -1.0, 1.0, 0.0, -y0, x1],
            180 => [-1.0, 0.0, 0.0, -1.0, x1, y1],
            270 => [0.0, 1.0, -1.0, 0.0, y1, -x0],
            _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
        };
        (m != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).then_some(m)
    }
}

fn find_from_end(b: &[u8], key: &[u8]) -> Option<usize> {
    let start = b.len().saturating_sub(4096);
    b[start..]
        .windows(key.len())
        .rposition(|w| w == key)
        .map(|p| start + p)
}

impl PdfDoc {
    /// Opens the bytes of a PDF file.
    pub fn parse(data: impl Into<std::sync::Arc<Vec<u8>>>) -> Result<PdfDoc, String> {
        let data = data.into();
        if !data.starts_with(b"%PDF")
            && !data[..data.len().min(1024)]
                .windows(4)
                .any(|w| w == b"%PDF")
        {
            return Err("not a PDF file".into());
        }
        let mut doc = PdfDoc {
            data,
            xref: HashMap::new(),
            trailer: Dict::new(),
            objstm: std::cell::RefCell::new(HashMap::new()),
        };
        if doc.read_xref().is_err() || get(&doc.trailer, "Root").is_none() {
            doc.repair();
        }
        if get(&doc.trailer, "Encrypt").is_some() {
            return Err("encrypted PDF files are not supported".into());
        }
        if get(&doc.trailer, "Root").is_none() {
            return Err("PDF file without a document catalog".into());
        }
        Ok(doc)
    }

    fn read_xref(&mut self) -> Result<(), ()> {
        let sx = find_from_end(&self.data, b"startxref").ok_or(())?;
        let mut lx = Lexer {
            b: &self.data,
            i: sx + 9,
        };
        let mut off = lx.uint().ok_or(())? as usize;
        let mut seen = HashSet::new();
        let mut first = true;
        while seen.insert(off) && off < self.data.len() {
            let trailer = if self.data[off..].starts_with(b"xref") {
                self.xref_table(off)?
            } else {
                self.xref_stream(off)?
            };
            if let Some(Obj::Int(x)) = get(&trailer, "XRefStm") {
                let _ = self.xref_stream(*x as usize);
            }
            let prev = get(&trailer, "Prev").and_then(Obj::int);
            if first {
                self.trailer = trailer;
                first = false;
            }
            match prev {
                Some(p) if p >= 0 => off = p as usize,
                _ => break,
            }
        }
        Ok(())
    }

    fn xref_table(&mut self, off: usize) -> Result<Dict, ()> {
        let mut lx = Lexer {
            b: &self.data,
            i: off + 4,
        };
        loop {
            if lx.peek_word() == b"trailer" {
                lx.word();
                break;
            }
            let start = lx.uint().ok_or(())? as u32;
            let n = lx.uint().ok_or(())? as u32;
            for k in 0..n {
                let o = lx.uint().ok_or(())?;
                let _g = lx.uint().ok_or(())?;
                let t = lx.word();
                if t == b"n" && o > 0 {
                    self.xref
                        .entry(start + k)
                        .or_insert(Loc::Offset(o as usize));
                } else if t != b"f" && t != b"n" {
                    return Err(());
                }
            }
        }
        match lx.obj(0) {
            Some(Obj::Dict(d)) => Ok(d),
            _ => Err(()),
        }
    }

    fn xref_stream(&mut self, off: usize) -> Result<Dict, ()> {
        let (_, obj) = self.parse_at(off).ok_or(())?;
        let Obj::Stream(d, raw) = obj else {
            return Err(());
        };
        let data = decode(&d, &raw).map_err(|_| ())?;
        let w: Vec<usize> = match get(&d, "W") {
            Some(Obj::Array(a)) => a.iter().map(|x| x.int().unwrap_or(0) as usize).collect(),
            _ => return Err(()),
        };
        if w.len() != 3 {
            return Err(());
        }
        let size = get(&d, "Size").and_then(Obj::int).unwrap_or(0);
        let index: Vec<i64> = match get(&d, "Index") {
            Some(Obj::Array(a)) => a.iter().filter_map(Obj::int).collect(),
            _ => vec![0, size],
        };
        let row = w[0] + w[1] + w[2];
        let field = |s: &[u8]| s.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x));
        let mut pos = 0;
        for pair in index.chunks(2) {
            let (start, n) = (pair[0], pair.get(1).copied().unwrap_or(0));
            for k in 0..n {
                let Some(r) = data.get(pos..pos + row) else {
                    return Ok(d);
                };
                pos += row;
                let t = if w[0] == 0 { 1 } else { field(&r[..w[0]]) };
                let a = field(&r[w[0]..w[0] + w[1]]);
                let b = field(&r[w[0] + w[1]..]);
                let num = (start + k) as u32;
                match t {
                    1 => {
                        self.xref.entry(num).or_insert(Loc::Offset(a as usize));
                    }
                    2 => {
                        self.xref
                            .entry(num)
                            .or_insert(Loc::InStream(a as u32, b as u32));
                    }
                    _ => {}
                }
            }
        }
        Ok(d)
    }

    /// Rebuilds the cross-reference data by scanning for `N G obj` headers.
    fn repair(&mut self) {
        self.xref.clear();
        let b = &self.data;
        let mut i = 0;
        let mut found: Vec<(u32, usize)> = Vec::new();
        while let Some(p) = b[i..].windows(3).position(|w| w == b"obj") {
            let at = i + p;
            i = at + 3;
            // walk back over `N G `
            let mut s = at;
            while s > 0 && is_ws(b[s - 1]) {
                s -= 1;
            }
            let ge = s;
            while s > 0 && b[s - 1].is_ascii_digit() {
                s -= 1;
            }
            if s == ge {
                continue;
            }
            while s > 0 && is_ws(b[s - 1]) {
                s -= 1;
            }
            let ne = s;
            while s > 0 && b[s - 1].is_ascii_digit() {
                s -= 1;
            }
            if s == ne {
                continue;
            }
            if let Ok(n) = std::str::from_utf8(&b[s..ne]).unwrap_or("").parse::<u32>() {
                found.push((n, s));
            }
        }
        for (n, s) in found {
            self.xref.insert(n, Loc::Offset(s));
        }
        // the trailer: the last `trailer` dictionary, else an XRef stream's
        if let Some(t) = find_from_end(&self.data, b"trailer") {
            let mut lx = Lexer {
                b: &self.data,
                i: t + 7,
            };
            if let Some(Obj::Dict(d)) = lx.obj(0) {
                self.trailer = d;
            }
        }
        if get(&self.trailer, "Root").is_none() {
            let nums: Vec<u32> = self.xref.keys().copied().collect();
            for n in nums {
                if let Some(Obj::Dict(d)) = self.load(n) {
                    if get(&d, "Type").is_some_and(|t| t.name_is("Catalog")) {
                        self.trailer = vec![(b"Root".to_vec(), Obj::Ref(n, 0))];
                        break;
                    }
                }
            }
        }
    }

    /// Parses `N G obj ...` at `off`.
    fn parse_at(&self, off: usize) -> Option<(u32, Obj)> {
        let mut lx = Lexer {
            b: &self.data,
            i: off,
        };
        let n = lx.uint()? as u32;
        lx.uint()?;
        if lx.word() != b"obj" {
            return None;
        }
        let o = lx.obj(0)?;
        if let Obj::Dict(d) = &o {
            let save = lx.i;
            if lx.word() == b"stream" {
                let mut s = lx.i;
                if self.data.get(s) == Some(&b'\r') {
                    s += 1;
                }
                if self.data.get(s) == Some(&b'\n') {
                    s += 1;
                }
                let len = match get(d, "Length") {
                    Some(Obj::Int(l)) => Some(*l as usize),
                    Some(Obj::Ref(r, _)) if *r != n => {
                        self.load(*r).and_then(|o| o.int()).map(|l| l as usize)
                    }
                    _ => None,
                };
                let ok = |e: usize| {
                    e <= self.data.len() && {
                        let mut t = Lexer {
                            b: &self.data,
                            i: e,
                        };
                        t.word() == b"endstream"
                    }
                };
                let end = match len {
                    Some(l) if ok(s + l) => s + l,
                    _ => {
                        let p = self.data[s..].windows(9).position(|w| w == b"endstream")?;
                        let mut e = s + p;
                        while e > s && matches!(self.data[e - 1], b'\r' | b'\n') {
                            e -= 1;
                        }
                        e
                    }
                };
                return Some((n, Obj::Stream(d.clone(), self.data[s..end].to_vec())));
            }
            lx.i = save;
        }
        Some((n, o))
    }

    /// Loads object `n` (resolving object streams).
    pub fn load(&self, n: u32) -> Option<Obj> {
        match *self.xref.get(&n)? {
            Loc::Offset(o) => self.parse_at(o).filter(|(k, _)| *k == n).map(|(_, o)| o),
            Loc::InStream(s, idx) => {
                let objs = self.objstm(s)?;
                objs.get(idx as usize)
                    .filter(|(k, _)| *k == n)
                    .or_else(|| objs.iter().find(|(k, _)| *k == n))
                    .map(|(_, o)| o.clone())
            }
        }
    }

    fn objstm(&self, s: u32) -> Option<std::sync::Arc<Vec<(u32, Obj)>>> {
        if let Some(v) = self.objstm.borrow().get(&s) {
            return Some(v.clone());
        }
        let Obj::Stream(d, raw) = (match *self.xref.get(&s)? {
            Loc::Offset(o) => self.parse_at(o)?.1,
            Loc::InStream(..) => return None,
        }) else {
            return None;
        };
        let data = decode(&d, &raw).ok()?;
        let n = get(&d, "N").and_then(Obj::int)? as usize;
        let first = get(&d, "First").and_then(Obj::int)? as usize;
        let mut lx = Lexer { b: &data, i: 0 };
        let mut heads = Vec::with_capacity(n);
        for _ in 0..n {
            let num = lx.uint()? as u32;
            let off = lx.uint()? as usize;
            heads.push((num, off));
        }
        let mut out = Vec::with_capacity(n);
        for (num, off) in heads {
            let mut l = Lexer {
                b: &data,
                i: first + off,
            };
            out.push((num, l.obj(0).unwrap_or(Obj::Null)));
        }
        let rc = std::sync::Arc::new(out);
        self.objstm.borrow_mut().insert(s, rc.clone());
        Some(rc)
    }

    /// Follows a reference (other objects are returned as they are).
    pub fn resolve(&self, o: &Obj) -> Obj {
        let mut cur = o.clone();
        for _ in 0..16 {
            match cur {
                Obj::Ref(n, _) => cur = self.load(n).unwrap_or(Obj::Null),
                _ => return cur,
            }
        }
        Obj::Null
    }

    fn pages(&self) -> Vec<(Dict, Vec<(Vec<u8>, Obj)>)> {
        let root = self.resolve(get(&self.trailer, "Root").unwrap_or(&Obj::Null));
        let Some(pages) = root.dict().and_then(|d| get(d, "Pages")).cloned() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.walk(&pages, &Vec::new(), &mut out, &mut seen, 0);
        out
    }

    /// Collects the leaves of the page tree with the inheritable attributes in force.
    fn walk(
        &self,
        node: &Obj,
        inherited: &Dict,
        out: &mut Vec<(Dict, Dict)>,
        seen: &mut HashSet<u32>,
        depth: u32,
    ) {
        if depth > 64 {
            return;
        }
        if let Obj::Ref(n, _) = node {
            if !seen.insert(*n) {
                return;
            }
        }
        let o = self.resolve(node);
        let Some(d) = o.dict() else { return };
        let mut inh = inherited.clone();
        for k in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(v) = get(d, k) {
                inh.retain(|(a, _)| a != k.as_bytes());
                inh.push((k.as_bytes().to_vec(), v.clone()));
            }
        }
        let is_pages =
            get(d, "Type").is_some_and(|t| t.name_is("Pages")) || get(d, "Kids").is_some();
        if is_pages {
            if let Some(Obj::Array(kids)) = get(d, "Kids").map(|k| self.resolve(k)) {
                for k in &kids {
                    self.walk(k, &inh, out, seen, depth + 1);
                }
            }
        } else {
            out.push((d.clone(), inh));
        }
    }

    /// The number of pages.
    #[cfg(test)]
    pub fn page_count(&self) -> usize {
        self.pages().len()
    }

    fn rect(&self, o: Option<&Obj>) -> Option<[f64; 4]> {
        let Obj::Array(a) = self.resolve(o?) else {
            return None;
        };
        let v: Vec<f64> = a.iter().filter_map(|x| self.resolve(x).num()).collect();
        (v.len() == 4).then(|| {
            [
                v[0].min(v[2]),
                v[1].min(v[3]),
                v[0].max(v[2]),
                v[1].max(v[3]),
            ]
        })
    }

    /// Page `n` (1-based): its dictionary and the inherited attributes in force.
    fn page_dict(&self, n: usize) -> Result<(Dict, Dict), String> {
        let pages = self.pages();
        let count = pages.len();
        pages
            .into_iter()
            .nth(n.saturating_sub(1))
            .ok_or_else(|| format!("page {n} does not exist (the file has {count})"))
    }

    /// The box `which` (llx, lly, urx, ury) and the `/Rotate` of a page dictionary `d`
    /// with inherited attributes `inh`.
    fn page_geometry(&self, d: &Dict, inh: &Dict, which: PdfBox) -> ([f64; 4], i64) {
        let attr = |k: &str| get(d, k).or_else(|| get(inh, k));
        let media = self
            .rect(attr("MediaBox"))
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let clip = |r: [f64; 4]| {
            [
                r[0].max(media[0]),
                r[1].max(media[1]),
                r[2].min(media[2]),
                r[3].min(media[3]),
            ]
        };
        let crop = self.rect(attr("CropBox")).map_or(media, clip);
        let bbox = match which {
            PdfBox::Media => media,
            PdfBox::Crop => crop,
            PdfBox::Bleed => self.rect(get(d, "BleedBox")).map_or(crop, clip),
            PdfBox::Trim => self.rect(get(d, "TrimBox")).map_or(crop, clip),
            PdfBox::Art => self.rect(get(d, "ArtBox")).map_or(crop, clip),
        };
        let rotate = attr("Rotate")
            .and_then(|r| self.resolve(r).int())
            .unwrap_or(0)
            .rem_euclid(360);
        (bbox, rotate - rotate % 90)
    }

    /// The size in bp of page `n` (1-based) with box `which`, as [`Page::size`], without
    /// reading its content.
    pub fn page_size(&self, n: usize, which: PdfBox) -> Result<(f64, f64), String> {
        let (d, inh) = self.page_dict(n)?;
        let (bbox, rotate) = self.page_geometry(&d, &inh, which);
        let p = Page {
            bbox,
            rotate,
            resources: Obj::Null,
            group: None,
            content: Vec::new(),
            filter: None,
        };
        Ok(p.size())
    }

    /// Page `n` (1-based) with box `which`.
    pub fn page(&self, n: usize, which: PdfBox) -> Result<Page, String> {
        let (d, inh) = self.page_dict(n)?;
        let attr = |k: &str| get(&d, k).or_else(|| get(&inh, k));
        let (bbox, rotate) = self.page_geometry(&d, &inh, which);
        let resources = attr("Resources").cloned().unwrap_or(Obj::Dict(Dict::new()));
        let group = get(&d, "Group").cloned();
        let contents = get(&d, "Contents").map(|c| self.resolve(c));
        let streams: Vec<Obj> = match contents {
            Some(Obj::Array(a)) => a.iter().map(|x| self.resolve(x)).collect(),
            Some(s @ Obj::Stream(..)) => vec![s],
            _ => Vec::new(),
        };
        let (content, filter) = if let [Obj::Stream(sd, raw)] = streams.as_slice() {
            match get(sd, "Filter").map(|f| self.resolve(f)) {
                None | Some(Obj::Null) => (raw.clone(), None),
                Some(f) => {
                    let parms = get(sd, "DecodeParms").map(|p| self.resolve(p));
                    (raw.clone(), Some((f, parms)))
                }
            }
        } else {
            let mut joined = Vec::new();
            for s in &streams {
                if let Obj::Stream(sd, raw) = s {
                    let sd = self.resolved_dict(sd);
                    joined.extend(decode(&sd, raw)?);
                    joined.push(b'\n');
                }
            }
            (joined, None)
        };
        Ok(Page {
            bbox,
            rotate,
            resources,
            group,
            content,
            filter,
        })
    }

    fn resolved_dict(&self, d: &Dict) -> Dict {
        d.iter()
            .map(|(k, v)| (k.clone(), self.resolve(v)))
            .collect()
    }
}

/// Decodes a stream's data through its filters.
pub(crate) fn decode(d: &Dict, raw: &[u8]) -> Result<Vec<u8>, String> {
    let filters: Vec<Obj> = match get(d, "Filter") {
        None | Some(Obj::Null) => return Ok(raw.to_vec()),
        Some(Obj::Array(a)) => a.clone(),
        Some(f) => vec![f.clone()],
    };
    let parms: Vec<Option<Dict>> = match get(d, "DecodeParms").or_else(|| get(d, "DP")) {
        Some(Obj::Array(a)) => a.iter().map(|p| p.dict().cloned()).collect(),
        Some(p) => vec![p.dict().cloned()],
        None => Vec::new(),
    };
    let mut data = raw.to_vec();
    for (k, f) in filters.iter().enumerate() {
        let Obj::Name(n) = f else {
            return Err("bad /Filter".into());
        };
        let p = parms.get(k).cloned().flatten();
        data = match n.as_slice() {
            b"FlateDecode" | b"Fl" => predict(inflate(&data)?, p.as_ref())?,
            b"LZWDecode" | b"LZW" => {
                let early = p
                    .as_ref()
                    .and_then(|p| get(p, "EarlyChange"))
                    .and_then(Obj::int)
                    .unwrap_or(1);
                predict(lzw(&data, early != 0), p.as_ref())?
            }
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data),
            b"ASCII85Decode" | b"A85" => ascii85(&data)?,
            b"RunLengthDecode" | b"RL" => run_length(&data),
            other => {
                return Err(format!(
                    "unsupported filter /{}",
                    String::from_utf8_lossy(other)
                ))
            }
        };
    }
    Ok(data)
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    match miniz_oxide::inflate::decompress_to_vec_zlib(data) {
        Ok(v) => Ok(v),
        Err(e) => {
            // a bad checksum or a missing zlib header: take what inflates
            if !e.output.is_empty() {
                return Ok(e.output);
            }
            miniz_oxide::inflate::decompress_to_vec(data.get(2..).unwrap_or(&[]))
                .or_else(|e2| {
                    if e2.output.is_empty() {
                        Err(())
                    } else {
                        Ok(e2.output)
                    }
                })
                .map_err(|()| "corrupt Flate stream".to_string())
        }
    }
}

/// Undoes PNG (10–15) and TIFF (2) predictors.
fn predict(data: Vec<u8>, p: Option<&Dict>) -> Result<Vec<u8>, String> {
    let Some(p) = p else { return Ok(data) };
    let pred = get(p, "Predictor").and_then(Obj::int).unwrap_or(1);
    if pred < 2 {
        return Ok(data);
    }
    let colors = get(p, "Colors").and_then(Obj::int).unwrap_or(1).max(1) as usize;
    let bpc = get(p, "BitsPerComponent")
        .and_then(Obj::int)
        .unwrap_or(8)
        .max(1) as usize;
    let cols = get(p, "Columns").and_then(Obj::int).unwrap_or(1).max(1) as usize;
    let bpp = (colors * bpc).div_ceil(8);
    let rb = (colors * bpc * cols).div_ceil(8);
    if pred == 2 {
        if bpc != 8 {
            return Err("TIFF predictor with fewer than 8 bits".into());
        }
        let mut d = data;
        for row in d.chunks_mut(rb) {
            for i in bpp..row.len() {
                row[i] = row[i].wrapping_add(row[i - bpp]);
            }
        }
        return Ok(d);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; rb];
    for chunk in data.chunks(rb + 1) {
        if chunk.len() < 2 {
            break;
        }
        let ft = chunk[0];
        let mut cur = chunk[1..].to_vec();
        cur.resize(rb, 0);
        for i in 0..rb {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = cur[i].wrapping_add(match ft {
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let pa = (i16::from(b) - i16::from(c)).abs();
                    let pb = (i16::from(a) - i16::from(c)).abs();
                    let pc = (i16::from(a) + i16::from(b) - 2 * i16::from(c)).abs();
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                _ => 0,
            });
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Ok(out)
}

fn lzw(data: &[u8], early: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
    table.push(Vec::new());
    table.push(Vec::new());
    let (mut bits, mut acc, mut nbits) = (9u32, 0u32, 0u32);
    let mut prev: Option<Vec<u8>> = None;
    for &byte in data {
        acc = (acc << 8) | u32::from(byte);
        nbits += 8;
        while nbits >= bits {
            let code = ((acc >> (nbits - bits)) & ((1 << bits) - 1)) as usize;
            nbits -= bits;
            if code == 256 {
                table.truncate(258);
                bits = 9;
                prev = None;
                continue;
            }
            if code == 257 {
                return out;
            }
            let entry = if code < table.len() {
                table[code].clone()
            } else if let Some(p) = &prev {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                return out;
            };
            out.extend_from_slice(&entry);
            if let Some(p) = prev.take() {
                let mut e = p;
                e.push(entry[0]);
                table.push(e);
            }
            prev = Some(entry);
            let limit = table.len() + usize::from(early);
            bits = match limit {
                ..=511 => 9,
                512..=1023 => 10,
                1024..=2047 => 11,
                _ => 12,
            };
        }
    }
    out
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut hi: Option<u8> = None;
    for &c in data {
        if c == b'>' {
            break;
        }
        if let Some(v) = (c as char).to_digit(16) {
            match hi.take() {
                Some(h) => out.push(h * 16 + v as u8),
                None => hi = Some(v as u8),
            }
        }
    }
    if let Some(h) = hi {
        out.push(h * 16);
    }
    out
}

fn ascii85(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut n = 0;
    let body = data.strip_prefix(b"<~").unwrap_or(data);
    for &c in body {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = u32::from(c - b'!');
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |a, &d| a * 85 + u64::from(d));
                    out.extend_from_slice(&(v as u32).to_be_bytes());
                    n = 0;
                }
            }
            c if is_ws(c) => {}
            _ => return Err("bad ASCII85 data".into()),
        }
    }
    if n > 1 {
        for g in group.iter_mut().skip(n) {
            *g = 84;
        }
        let v = group.iter().fold(0u64, |a, &d| a * 85 + u64::from(d));
        out.extend_from_slice(&(v as u32).to_be_bytes()[..n - 1]);
    }
    Ok(out)
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let l = data[i];
        i += 1;
        match l {
            128 => break,
            0..=127 => {
                let n = usize::from(l) + 1;
                out.extend_from_slice(data.get(i..i + n).unwrap_or(&data[i.min(data.len())..]));
                i += n;
            }
            _ => {
                if let Some(&b) = data.get(i) {
                    out.extend(std::iter::repeat_n(b, 257 - usize::from(l)));
                }
                i += 1;
            }
        }
    }
    out
}

/// Writes objects with PDF syntax.
pub(crate) fn write_obj(o: &Obj, out: &mut String, map: &mut dyn FnMut(u32, u16) -> Option<i32>) {
    match o {
        Obj::Null => out.push_str("null"),
        Obj::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Obj::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Obj::Real(r) => out.push_str(r),
        Obj::Str(s) => {
            out.push('<');
            for b in s {
                let _ = write!(out, "{b:02X}");
            }
            out.push('>');
        }
        Obj::Name(n) => {
            out.push('/');
            for &b in n {
                if b <= b' ' || b >= 0x7f || is_delim(b) || b == b'#' {
                    let _ = write!(out, "#{b:02X}");
                } else {
                    out.push(b as char);
                }
            }
        }
        Obj::Array(a) => {
            out.push('[');
            for (k, x) in a.iter().enumerate() {
                if k > 0 {
                    out.push(' ');
                }
                write_obj(x, out, map);
            }
            out.push(']');
        }
        Obj::Dict(d) | Obj::Stream(d, _) => {
            out.push_str("<<");
            for (k, v) in d {
                out.push(' ');
                write_obj(&Obj::Name(k.clone()), out, map);
                out.push(' ');
                write_obj(v, out, map);
            }
            out.push_str(" >>");
        }
        Obj::Ref(n, g) => match map(*n, *g) {
            Some(m) => {
                let _ = write!(out, "{m} 0 R");
            }
            None => out.push_str("null"),
        },
    }
}

/// Copies objects of one included file into the output with fresh numbers. Copies
/// are shared: an object reached twice (from two pages of the same file) is written
/// once.
pub(crate) struct Copier<'d> {
    pub doc: &'d PdfDoc,
    map: HashMap<(u32, u16), i32>,
    todo: Vec<(u32, u16)>,
}

impl<'d> Copier<'d> {
    #[cfg(test)]
    pub fn new(doc: &'d PdfDoc) -> Copier<'d> {
        Copier::with_map(doc, HashMap::new())
    }

    /// A copier that reuses the copies made by an earlier one of the same file.
    pub fn with_map(doc: &'d PdfDoc, map: HashMap<(u32, u16), i32>) -> Copier<'d> {
        Copier {
            doc,
            map,
            todo: Vec::new(),
        }
    }

    /// The copies made, for [`Copier::with_map`].
    pub fn into_map(self) -> HashMap<(u32, u16), i32> {
        self.map
    }

    /// Serialises `o`, allocating numbers for the objects it references.
    pub fn ser(&mut self, o: &Obj, alloc: &mut dyn FnMut() -> i32) -> String {
        let mut s = String::new();
        let doc = self.doc;
        let map = &mut self.map;
        let todo = &mut self.todo;
        write_obj(o, &mut s, &mut |n, g| {
            if let Some(&m) = map.get(&(n, g)) {
                return Some(m);
            }
            // never pull in the page tree (`/Parent`, `/P` of annotations, ...)
            let t = doc.load(n)?;
            if t.dict().is_some_and(|d| {
                get(d, "Type").is_some_and(|t| t.name_is("Page") || t.name_is("Pages"))
            }) {
                return None;
            }
            let m = alloc();
            map.insert((n, g), m);
            todo.push((n, g));
            Some(m)
        });
        s
    }

    /// Serialises every object queued by [`Copier::ser`] (and what they reference):
    /// `(number, object or stream dictionary, stream data)`.
    pub fn flush(&mut self, alloc: &mut dyn FnMut() -> i32) -> Vec<(i32, String, Option<Vec<u8>>)> {
        let mut out = Vec::new();
        while let Some((n, g)) = self.todo.pop() {
            let m = self.map[&(n, g)];
            match self.doc.load(n).unwrap_or(Obj::Null) {
                Obj::Stream(d, data) => {
                    let d: Dict = d
                        .into_iter()
                        .filter(|(k, _)| k != b"Length")
                        .map(|(k, v)| {
                            // a /DecodeParms or /Filter given indirectly is inlined
                            if k == b"Filter" || k == b"DecodeParms" {
                                (k, self.doc.resolve(&v))
                            } else {
                                (k, v)
                            }
                        })
                        .collect();
                    let s = self.ser(&Obj::Dict(d), alloc);
                    out.push((m, s, Some(data)));
                }
                o => {
                    let s = self.ser(&o, alloc);
                    out.push((m, s, None));
                }
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A one-page PDF with a classic xref table.
    pub(crate) fn tiny_pdf(content: &[u8], extra_page: &str) -> Vec<u8> {
        let mut f = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 100] >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R {extra_page} >>").into_bytes(),
            {
                let mut s = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
                s.extend_from_slice(content);
                s.extend_from_slice(b"\nendstream");
                s
            },
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Name (a\\(b) >>".to_vec(),
        ];
        for (k, o) in objs.iter().enumerate() {
            offs.push(f.len());
            f.extend_from_slice(format!("{} 0 obj\n", k + 1).as_bytes());
            f.extend_from_slice(o);
            f.extend_from_slice(b"\nendobj\n");
        }
        let x = f.len();
        f.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for o in offs {
            f.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        f.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        f
    }

    // SPEC §8: PDF inclusion reads the page tree with inheritance.
    #[test]
    fn s8_pdf_page_and_inheritance() {
        let d =
            PdfDoc::parse(tiny_pdf(b"0 0 m 10 10 l S", "/CropBox [10 10 110 90]")).expect("parses");
        assert_eq!(d.page_count(), 1);
        let p = d.page(1, PdfBox::Crop).expect("page");
        assert_eq!(p.bbox, [10.0, 10.0, 110.0, 90.0]);
        assert_eq!(p.size(), (100.0, 80.0));
        assert_eq!(p.matrix(), Some([1.0, 0.0, 0.0, 1.0, -10.0, -10.0]));
        assert_eq!(p.content, b"0 0 m 10 10 l S");
        let p = d.page(1, PdfBox::Media).expect("page");
        assert_eq!(p.bbox, [0.0, 0.0, 200.0, 100.0]);
        assert_eq!(p.matrix(), None);
        assert!(d.page(2, PdfBox::Crop).is_err());
        // the natural size is read without the content
        assert_eq!(d.page_size(1, PdfBox::Crop), Ok((100.0, 80.0)));
        assert!(d.page_size(2, PdfBox::Crop).is_err());
    }

    // SPEC §8: resources are copied with fresh object numbers.
    #[test]
    fn s8_pdf_copy_renumbers() {
        let d = PdfDoc::parse(tiny_pdf(b"q Q", "")).expect("parses");
        let p = d.page(1, PdfBox::Crop).expect("page");
        let mut next = 100;
        let mut alloc = || {
            next += 1;
            next
        };
        let mut c = Copier::new(&d);
        let r = c.ser(&p.resources, &mut alloc);
        assert_eq!(r, "<< /Font << /F1 101 0 R >> >>");
        let out: Vec<(i32, String, bool)> = c
            .flush(&mut alloc)
            .into_iter()
            .map(|(n, s, d)| (n, s, d.is_some()))
            .collect();
        assert_eq!(
            out,
            vec![(
                101,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Name <612862> >>".to_string(),
                false
            )]
        );
    }

    // SPEC §8: a damaged xref is rebuilt by scanning.
    #[test]
    fn s8_pdf_repair() {
        let mut f = tiny_pdf(b"q Q", "");
        let p = f
            .windows(9)
            .rposition(|w| w == b"startxref")
            .expect("has startxref");
        f.truncate(p);
        f.extend_from_slice(b"startxref\n999999\n%%EOF\n");
        let d = PdfDoc::parse(f).expect("repaired");
        assert_eq!(d.page_count(), 1);
    }

    // SPEC §8: filters and predictors.
    #[test]
    fn s8_pdf_filters() {
        assert_eq!(ascii_hex(b"48 65 6c6C6f>"), b"Hello");
        assert_eq!(ascii85(b"<~87cURDZ~>").expect("a85"), b"Hello");
        assert_eq!(
            run_length(&[2, b'a', b'b', b'c', 254, b'x', 128]),
            b"abcxxx"
        );
        // PNG Up predictor over two rows of 2 bytes
        let p: Dict = vec![
            (b"Predictor".to_vec(), Obj::Int(12)),
            (b"Columns".to_vec(), Obj::Int(2)),
        ];
        assert_eq!(
            predict(vec![2, 1, 2, 2, 1, 1], Some(&p)).expect("ok"),
            vec![1, 2, 2, 3]
        );
        let mut lx = Lexer {
            b: b"<< /A [1 -2.5 .5 (x\\051y) <41> /N#41me 3 0 R] >>",
            i: 0,
        };
        let o = lx.obj(0).expect("object");
        let mut s = String::new();
        write_obj(&o, &mut s, &mut |n, _| Some(n as i32 + 1));
        assert_eq!(s, "<< /A [1 -2.5 0.5 <782979> <41> /NAme 4 0 R] >>");
    }
}
