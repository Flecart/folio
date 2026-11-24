//! # folio-pdf
//!
//! The PDF writer of Folio (SPEC §8). [`write_pdf`] takes laid-out pages
//! ([`folio_layout::PageBox`]) and produces a PDF 1.5 file with object
//! streams and a cross-reference stream, Flate compression (`miniz_oxide`), Type 1
//! font subsets with `/Widths` and `ToUnicode` maps and Type 3 PK fonts (through
//! `folio-fonts`), PNG and JPEG images, included PDF pages as Form `XObject`s, and the
//! document info dictionary.
//!
//! Output is deterministic: no timestamp is written unless
//! [`PdfOptions::creation_date`] is set (see [`PdfOptions::from_env`] for
//! `SOURCE_DATE_EPOCH`), and the file `/ID` is a digest of the content.

mod color;
mod content;
mod fonts;
mod images;
mod jpeg;
mod md5;
mod objects;
mod pdfread;
pub mod synctex;

pub use fonts::{FileKind, FontFiles};
pub use pdfread::PdfBox;

use folio_layout::{FontStore, ImageId, LinkTarget, PageBox, Scaled};
use fonts::UsedFonts;
use objects::Objects;
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};

/// Errors from writing a PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    /// A font could not be embedded.
    Font(String),
    /// An image could not be read or written.
    Image(String),
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PdfError::Font(m) => write!(f, "font embedding failed: {m}"),
            PdfError::Image(m) => write!(f, "image inclusion failed: {m}"),
        }
    }
}

impl std::error::Error for PdfError {}

/// A bookmark (outline entry). P5 stub: titles and page targets only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    /// The title shown in the viewer.
    pub title: String,
    /// Target page (0-based).
    pub page: usize,
    /// Nested entries.
    pub children: Vec<Outline>,
}

/// Document information (`/Info`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocInfo {
    /// `/Title`.
    pub title: Option<String>,
    /// `/Author`.
    pub author: Option<String>,
    /// `/Subject`.
    pub subject: Option<String>,
    /// `/Keywords`.
    pub keywords: Option<String>,
}

/// Options of the writer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent switches
pub struct PdfOptions {
    /// zlib compression level 0–9 (0 disables compression and object
    /// streams).
    pub compress_level: i32,
    /// Put non-stream objects into object streams.
    pub object_streams: bool,
    /// `/CreationDate` and `/ModDate` as seconds since the epoch; `None`
    /// writes no dates.
    pub creation_date: Option<i64>,
    /// Document info.
    pub info: DocInfo,
    /// The font map file (`pdftex.map`).
    pub font_map: String,
    /// Write `ToUnicode` maps (from `glyphtounicode.tex`).
    pub tounicode: bool,
    /// Bookmarks.
    pub outlines: Vec<Outline>,
    /// Draw hyperref's link borders (`/Border [0 0 1]`, red for internal links,
    /// green for citations (`#cite.` targets), cyan for URIs); `false` is
    /// `hidelinks`/`colorlinks`.
    pub link_borders: bool,
    /// The names under which anchors are written as named destinations (hyperref's
    /// `section.2`, ...); an anchor not in the map keeps its own name.
    pub dest_names: std::collections::HashMap<String, String>,
    /// Link targets chosen after layout: a link whose target is a key of the map goes
    /// to its value (the anchor's own name, before [`PdfOptions::dest_names`]).
    pub link_dests: std::collections::HashMap<String, String>,
}

impl Default for PdfOptions {
    fn default() -> Self {
        PdfOptions {
            compress_level: 9,
            object_streams: true,
            creation_date: None,
            info: DocInfo::default(),
            font_map: "pdftex.map".to_string(),
            tounicode: true,
            outlines: Vec::new(),
            link_borders: false,
            dest_names: std::collections::HashMap::new(),
            link_dests: std::collections::HashMap::new(),
        }
    }
}

impl PdfOptions {
    /// Defaults, with the creation date taken from `SOURCE_DATE_EPOCH` if
    /// it is set (the only place the writer looks at the environment).
    pub fn from_env() -> PdfOptions {
        let creation_date = std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|s| s.trim().parse().ok());
        PdfOptions {
            creation_date,
            ..PdfOptions::default()
        }
    }
}

/// What kind of file an image is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageKind {
    Png,
    Jpeg,
    /// A page of a PDF file, and its box.
    Pdf(u32, PdfBox),
}

/// One registered image.
#[derive(Clone)]
struct Entry {
    path: PathBuf,
    kind: ImageKind,
    /// A PDF file's bytes, as the size was read from them: the writer reads them again
    /// from here.
    data: Option<FileBytes>,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("path", &self.path)
            .field("kind", &self.kind)
            .field("bytes", &self.data.as_ref().map(|d| d.len()))
            .finish()
    }
}

/// The bytes of a file read once and shared.
type FileBytes = std::sync::Arc<Vec<u8>>;

/// (canonical path, page, box) → index and size.
type Seen = std::collections::HashMap<(PathBuf, u32, PdfBox), (ImageId, ImageInfo)>;

/// Images referenced by `Node::Image` (by [`ImageId`]).
#[derive(Clone, Debug, Default)]
pub struct ImageStore {
    /// (The tables are shared with the store's clones until one of them adds an image.)
    entries: std::sync::Arc<Vec<Entry>>,
    /// (canonical path, page, box) → index and size, so that a file referenced
    /// under several names is included once.
    seen: std::sync::Arc<Seen>,
    infos: std::sync::Arc<Vec<ImageInfo>>,
}

/// Natural size of an image: pixels and resolution (0 = unknown, 72 dpi
/// is assumed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// Width in pixels (or sp for a PDF page).
    pub width: i32,
    /// Height in pixels (or sp for a PDF page).
    pub height: i32,
    /// Horizontal resolution (dpi).
    pub x_res: i32,
    /// Vertical resolution (dpi).
    pub y_res: i32,
    /// A PDF page, written as a Form `XObject`; `width` and `height` are then
    /// its size in sp.
    pub form: bool,
}

impl ImageInfo {
    /// The natural size as TeX dimensions (72 dpi if the resolution is
    /// unknown).
    pub fn natural_size(&self) -> (Scaled, Scaled) {
        if self.form {
            return (Scaled(self.width), Scaled(self.height));
        }
        let conv = |px: i32, res: i32| {
            let res = if res <= 0 { 72 } else { res };
            Scaled((f64::from(px) * 72.27 / f64::from(res) * 65536.0).round() as i32)
        };
        (conv(self.width, self.x_res), conv(self.height, self.y_res))
    }
}

/// bp to sp.
fn bp_to_sp(v: f64) -> i32 {
    (v * 65_781.76).round() as i32
}

/// Recognises an image file and reads its size (SPEC §8): PNG, JPEG or a page of a
/// PDF file. JBIG2 is not supported.
#[allow(clippy::many_single_char_names)] // w, h, j, p as in the formats
fn probe(
    path: &Path,
    page: u32,
    pbox: PdfBox,
) -> Result<(ImageKind, ImageInfo, Option<FileBytes>), PdfError> {
    let err = |m: String| PdfError::Image(format!("{}: {m}", path.display()));
    let data = std::fs::read(path).map_err(|e| err(e.to_string()))?;
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (w, h, xr, yr) =
            images::png_info(&data).ok_or_else(|| err("invalid PNG file".into()))?;
        return Ok((
            ImageKind::Png,
            ImageInfo {
                width: w as i32,
                height: h as i32,
                x_res: xr,
                y_res: yr,
                form: false,
            },
            None,
        ));
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        let j = jpeg::probe(&data).map_err(err)?;
        return Ok((
            ImageKind::Jpeg,
            ImageInfo {
                width: j.width as i32,
                height: j.height as i32,
                x_res: j.x_res,
                y_res: j.y_res,
                form: false,
            },
            None,
        ));
    }
    if data.starts_with(b"\x97JB2\r\n\x1a\n") {
        return Err(err(
            "JBIG2 images are not supported; convert the image to PNG or PDF".into(),
        ));
    }
    if data[..data.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
    {
        let data = std::sync::Arc::new(data);
        let doc = pdfread::PdfDoc::parse(data.clone()).map_err(err)?;
        let (w, h) = doc.page_size(page.max(1) as usize, pbox).map_err(err)?;
        return Ok((
            ImageKind::Pdf(page.max(1), pbox),
            ImageInfo {
                width: bp_to_sp(w),
                height: bp_to_sp(h),
                x_res: 0,
                y_res: 0,
                form: true,
            },
            Some(data),
        ));
    }
    Err(err(
        "unknown image format (PNG, JPEG and PDF are supported)".into(),
    ))
}

impl ImageStore {
    /// An empty store.
    pub fn new() -> ImageStore {
        ImageStore::default()
    }

    /// The number of images registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Has no image been registered?
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The file of image `id`.
    pub fn path(&self, id: ImageId) -> Option<&Path> {
        self.entries.get(id.0).map(|e| e.path.as_path())
    }

    /// Registers an image file (PNG, JPEG or the first page of a PDF, its crop box)
    /// and returns the id to use in `Node::Image`, with its natural size.
    pub fn add(&mut self, path: impl Into<PathBuf>) -> Result<(ImageId, ImageInfo), PdfError> {
        self.add_page(path, 1, PdfBox::Crop)
    }

    /// Registers page `page` (1-based) of a PDF file, cut to `pbox` (graphicx's `page`
    /// and `pagebox` keys); for other formats the page and box are ignored.
    pub fn add_page(
        &mut self,
        path: impl Into<PathBuf>,
        page: u32,
        pbox: PdfBox,
    ) -> Result<(ImageId, ImageInfo), PdfError> {
        let path = path.into();
        let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let key = (canon, page, pbox);
        if let Some(&r) = self.seen.get(&key) {
            return Ok(r);
        }
        let (kind, info, data) = probe(&path, page, pbox)?;
        std::sync::Arc::make_mut(&mut self.entries).push(Entry { path, kind, data });
        let r = (ImageId(self.entries.len() - 1), info);
        std::sync::Arc::make_mut(&mut self.infos).push(info);
        std::sync::Arc::make_mut(&mut self.seen).insert(key, r);
        Ok(r)
    }
}

/// Writes the used images: PNGs encoded natively on worker threads, JPEGs copied, PDF
/// pages as Form `XObject`s with their resources copied (one copy per file).
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one case per format
fn write_images(
    objs: &mut Objects,
    images: &ImageStore,
    used: &[bool],
) -> Result<Vec<Option<i32>>, PdfError> {
    let mut nums: Vec<Option<i32>> = vec![None; images.entries.len()];
    let jobs: Vec<Option<Vec<u8>>> = images
        .entries
        .iter()
        .zip(used)
        .map(|(e, &u)| {
            if u && e.kind == ImageKind::Png {
                std::fs::read(&e.path).ok()
            } else {
                None
            }
        })
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let encoded = images::encode_all(&jobs, threads);
    drop(jobs);
    let mut docs = read_pdf_pages(images, used, objs.compress_level);
    let mut copied: std::collections::HashMap<PathBuf, std::collections::HashMap<(u32, u16), i32>> =
        std::collections::HashMap::new();
    for (i, (slot, enc)) in nums.iter_mut().zip(encoded).enumerate() {
        if !used[i] {
            continue;
        }
        let e = &images.entries[i];
        let err = |m: String| PdfError::Image(format!("{}: {m}", e.path.display()));
        let n = objs.alloc();
        match e.kind {
            ImageKind::Png => {
                let enc = enc.ok_or_else(|| err("the PNG file could not be decoded".into()))?;
                let mut dict = enc.dict;
                if let Some((sd, sdata)) = enc.smask {
                    let m = objs.alloc();
                    objs.add_encoded_stream(m, &sd, &sdata, true);
                    let _ = write!(dict, " /SMask {m} 0 R");
                }
                objs.add_encoded_stream(n, &dict, &enc.data, enc.flate);
            }
            ImageKind::Jpeg => {
                let data = std::fs::read(&e.path).map_err(|x| err(x.to_string()))?;
                let j = jpeg::probe(&data).map_err(err)?;
                objs.add_encoded_stream(n, &jpeg::dict(&j), &data, false);
            }
            ImageKind::Pdf(..) => {
                let Some(Ok(file)) = docs.get_mut(&e.path) else {
                    let m = match docs.remove(&e.path) {
                        Some(Err(m)) => m,
                        _ => "the file could not be read".into(),
                    };
                    return Err(err(m));
                };
                let (p, deflated) = file
                    .pages
                    .remove(&i)
                    .unwrap_or_else(|| Err(String::new()))
                    .map_err(err)?;
                let doc = &file.doc;
                let mut c =
                    pdfread::Copier::with_map(doc, copied.remove(&e.path).unwrap_or_default());
                let mut alloc = || objs.alloc();
                let mut d = String::from("/Type /XObject /Subtype /Form /FormType 1 /BBox [");
                for (k, v) in p.bbox.iter().enumerate() {
                    if k > 0 {
                        d.push(' ');
                    }
                    d.push_str(&real(*v));
                }
                d.push(']');
                if let Some(m) = p.matrix() {
                    d.push_str(" /Matrix [");
                    for (k, v) in m.iter().enumerate() {
                        if k > 0 {
                            d.push(' ');
                        }
                        d.push_str(&real(*v));
                    }
                    d.push(']');
                }
                let res = doc.resolve(&p.resources);
                let _ = write!(d, " /Resources {}", c.ser(&res, &mut alloc));
                if let Some(g) = &p.group {
                    let g = doc.resolve(g);
                    let _ = write!(d, " /Group {}", c.ser(&g, &mut alloc));
                }
                let flate = if let Some((f, parms)) = &p.filter {
                    let _ = write!(d, " /Filter {}", c.ser(f, &mut alloc));
                    if let Some(pm) = parms {
                        let _ = write!(d, " /DecodeParms {}", c.ser(pm, &mut alloc));
                    }
                    None
                } else {
                    Some(())
                };
                let pending = c.flush(&mut alloc);
                copied.insert(e.path.clone(), c.into_map());
                match (flate, deflated) {
                    (Some(()), Some(z)) => objs.add_encoded_stream(n, &d, &z, true),
                    _ => objs.add_encoded_stream(n, &d, &p.content, false),
                }
                for (m, s, data) in pending {
                    match data {
                        Some(data) => {
                            let inner = s
                                .strip_prefix("<<")
                                .and_then(|x| x.strip_suffix(">>"))
                                .unwrap_or(&s)
                                .trim();
                            objs.add_encoded_stream(m, inner, &data, false);
                        }
                        None => objs.add(m, s),
                    }
                }
            }
        }
        *slot = Some(n);
    }
    Ok(nums)
}

/// The zlib level of the content of an included PDF page that is written deflated
/// (several streams joined, or one without a filter): figures from plotting programs
/// are hundreds of kilobytes of path operators, which level 9 compresses no better (at
/// most a few per cent) and many times more slowly.
const FORM_LEVEL: i32 = 4;

/// A used page of an included PDF file, with its content deflated at [`FORM_LEVEL`]
/// when it is written so.
type FormPage = Result<(pdfread::Page, Option<Vec<u8>>), String>;

/// An included PDF file and the pages used from it, by image index.
struct PdfFile {
    doc: pdfread::PdfDoc,
    pages: std::collections::HashMap<usize, FormPage>,
}

/// A PDF file, its bytes if the store has them, and its used pages: (image index, page,
/// box).
type FileUse<'a> = (&'a Path, Option<&'a FileBytes>, Vec<(usize, u32, PdfBox)>);

/// Reads and parses the used PDF files and their used pages, deflating the contents
/// written so, one file per worker thread (SPEC §8); the errors are reported as the
/// images are written, in image order.
fn read_pdf_pages(
    images: &ImageStore,
    used: &[bool],
    level: i32,
) -> std::collections::HashMap<PathBuf, Result<PdfFile, String>> {
    let mut files: Vec<FileUse<'_>> = Vec::new();
    for (i, e) in images.entries.iter().enumerate() {
        let ImageKind::Pdf(page, pbox) = e.kind else {
            continue;
        };
        if !used[i] {
            continue;
        }
        match files.iter_mut().find(|(p, ..)| *p == e.path.as_path()) {
            Some((_, _, v)) => v.push((i, page, pbox)),
            None => files.push((&e.path, e.data.as_ref(), vec![(i, page, pbox)])),
        }
    }
    let read = objects::par_map(&files, |(path, data, pages)| {
        // the bytes the size was read from, else the file again
        let data = match data {
            Some(d) => std::sync::Arc::clone(d),
            None => std::sync::Arc::new(std::fs::read(path).map_err(|x| x.to_string())?),
        };
        let doc = pdfread::PdfDoc::parse(data)?;
        let pages = pages
            .iter()
            .map(|&(i, page, pbox)| {
                let p = doc.page(page as usize, pbox).map(|p| {
                    let z = (p.filter.is_none() && level > 0)
                        .then(|| objects::zlib_compress(&p.content, level.min(FORM_LEVEL)));
                    (p, z)
                });
                (i, p)
            })
            .collect();
        Ok(PdfFile { doc, pages })
    });
    files
        .into_iter()
        .zip(read)
        .map(|((p, ..), r)| (p.to_path_buf(), r))
        .collect()
}

/// A number with at most four decimals.
fn real(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r:.4}").trim_end_matches('0').to_string()
    }
}

fn pdf_string(s: &str) -> String {
    let mut o = String::from("(");
    if s.is_ascii() {
        for c in s.chars() {
            if matches!(c, '(' | ')' | '\\') {
                o.push('\\');
            }
            o.push(c);
        }
        o.push(')');
        return o;
    }
    // UTF-16BE with BOM, as a hex string
    let mut h = String::from("<FEFF");
    for u in s.encode_utf16() {
        let _ = write!(h, "{u:04X}");
    }
    h.push('>');
    h
}

#[allow(clippy::many_single_char_names, clippy::similar_names)] // the published algorithm's names
fn pdf_date(epoch: i64) -> String {
    // civil-from-days (Howard Hinnant), UTC
    let days = epoch.div_euclid(86_400);
    let secs = epoch.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "(D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z)",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// Writes `pages` as a PDF file and returns its bytes.
pub fn write_pdf(
    pages: &[PageBox],
    fonts: &FontStore,
    images: &ImageStore,
    files: &dyn FontFiles,
    opts: &PdfOptions,
) -> Result<Vec<u8>, PdfError> {
    write_pdf_inner(pages, fonts, images, files, opts, false).map(|(pdf, _)| pdf)
}

/// [`write_pdf`], also returning the `SyncTeX` boxes of every page (SPEC §9.4). The PDF
/// is the same byte for byte.
pub fn write_pdf_synced(
    pages: &[PageBox],
    fonts: &FontStore,
    images: &ImageStore,
    files: &dyn FontFiles,
    opts: &PdfOptions,
) -> Result<(Vec<u8>, Vec<synctex::SyncPage>), PdfError> {
    write_pdf_inner(pages, fonts, images, files, opts, true)
}

#[allow(clippy::similar_names, clippy::too_many_lines)]
fn write_pdf_inner(
    pages: &[PageBox],
    fonts: &FontStore,
    images: &ImageStore,
    files: &dyn FontFiles,
    opts: &PdfOptions,
    sync: bool,
) -> Result<(Vec<u8>, Vec<synctex::SyncPage>), PdfError> {
    let mut objs = Objects::new(opts.compress_level.clamp(0, 9), opts.object_streams);
    let catalog = objs.alloc();
    let pages_obj = objs.alloc();
    let info = objs.alloc();
    let mut used = UsedFonts::new(files, opts);
    let mut image_objs: Vec<Option<i32>> = vec![None; images.entries.len()];
    let mut page_objs = Vec::with_capacity(pages.len());
    let mut page_annots: Vec<Vec<content::LinkRect>> = Vec::new();
    let mut page_res: Vec<(Vec<folio_layout::FontId>, Vec<usize>)> = Vec::new();
    let mut colors = color::ColorStack::default();
    let mut dests: std::collections::HashMap<String, (usize, i64, i64)> =
        std::collections::HashMap::new();
    // the fonts are marked in page order first (their object numbers are allocated at
    // their first use) and the colour stack is carried through the pages; then the
    // pages are written on several threads (SPEC §8)
    let mut starts = Vec::with_capacity(pages.len());
    for page in pages {
        let page_obj = objs.alloc();
        let content_obj = objs.alloc();
        page_objs.push((page_obj, content_obj));
        colors.begin_page();
        starts.push(colors.clone());
        content::mark_page(&page.content, fonts, &mut used, &mut objs, &mut colors);
    }
    let programs = fonts::start_programs(&used);
    let table = used.table();
    let forms: Vec<Option<(i64, i64)>> = images
        .infos
        .iter()
        .map(|i| i.form.then(|| (i64::from(i.width), i64::from(i.height))))
        .collect();
    let written = content::write_pages(pages, starts, fonts, &table, &forms, sync);
    let mut sync_pages = Vec::with_capacity(if sync { pages.len() } else { 0 });
    for (k, mut w) in written.into_iter().enumerate() {
        if let Some(s) = w.sync.take() {
            let p = &pages[k];
            sync_pages.push((s, i64::from(p.width.0), i64::from(p.height.0)));
        }
        let imgs: Vec<usize> = w
            .images
            .iter()
            .map(|i| i.0)
            .filter(|&i| i < image_objs.len())
            .collect();
        for (name, h, v) in w.dests {
            dests.entry(name).or_insert((k, h, v));
        }
        objs.add_stream(page_objs[k].1, "", w.text.as_bytes());
        page_annots.push(w.links);
        page_res.push((Vec::new(), imgs));
    }
    // which fonts each page uses: scan again cheaply via the used table
    // (all pages share one /Font resource dictionary, like pdfTeX's
    // per-page dictionaries contain only used fonts; sharing is valid PDF)
    let font_res_obj = objs.alloc();
    let mut fd = String::from("<<");
    for (fid, pf) in &used.fonts {
        let _ = write!(fd, " /F{} {} 0 R", fid.0 + 1, pf.objnum);
    }
    fd.push_str(" >>");
    objs.add(font_res_obj, fd);
    // images (SPEC §8)
    let used_imgs: Vec<bool> = (0..images.entries.len())
        .map(|i| page_res.iter().any(|(_, im)| im.contains(&i)))
        .collect();
    image_objs = write_images(&mut objs, images, &used_imgs)?;
    for (k, (page_obj, content_obj)) in page_objs.iter().enumerate() {
        let page = &pages[k];
        let mut d = format!(
            "<< /Type /Page /Parent {pages_obj} 0 R /MediaBox [0 0 {} {}] /Contents {content_obj} 0 R /Resources << /ProcSet [/PDF /Text /ImageC /ImageB /ImageI] /Font {font_res_obj} 0 R",
            bp_round(page.width),
            bp_round(page.height)
        );
        let imgs = &page_res[k].1;
        if !imgs.is_empty() {
            d.push_str(" /XObject <<");
            for &i in imgs {
                if let Some(n) = image_objs[i] {
                    let _ = write!(d, " /Im{} {n} 0 R", i + 1);
                }
            }
            d.push_str(" >>");
        }
        d.push_str(" >>");
        if !page_annots[k].is_empty() {
            d.push_str(" /Annots [");
            for l in &page_annots[k] {
                if let Some(a) = link_annot(l, opts, &dests) {
                    d.push_str(&a);
                }
            }
            d.push_str(" ]");
        }
        d.push_str(" >>");
        objs.add(*page_obj, d);
    }
    let kids: Vec<String> = page_objs.iter().map(|(p, _)| format!("{p} 0 R")).collect();
    objs.add(
        pages_obj,
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            pages.len(),
            kids.join(" ")
        ),
    );
    fonts::write_fonts(&mut objs, &mut used, fonts, programs)?;
    // outlines
    let mut cat = format!("<< /Type /Catalog /Pages {pages_obj} 0 R");
    // named destinations (SPEC §8): a one-node name tree, keys sorted by their bytes
    if !dests.is_empty() {
        let mut names: Vec<(String, &(usize, i64, i64))> = dests
            .iter()
            .map(|(n, d)| (pdf_string(opts.dest_names.get(n).unwrap_or(n)), d))
            .collect();
        names.sort_by(|a, b| dest_key(&a.0).cmp(&dest_key(&b.0)));
        let tree = objs.alloc();
        let mut t = String::from("<< /Names [");
        for (key, &(p, h, v)) in &names {
            let Some((pobj, _)) = page_objs.get(p) else {
                continue;
            };
            let y = i64::from(pages[p].height.0) - v;
            let _ = write!(
                t,
                " {key} [{pobj} 0 R /XYZ {} {} null]",
                bp_round(Scaled(h as i32)),
                bp_round(Scaled(y as i32))
            );
        }
        t.push_str(" ] >>");
        objs.add(tree, t);
        let _ = write!(cat, " /Names << /Dests {tree} 0 R >>");
    }
    if !opts.outlines.is_empty() {
        let root = objs.alloc();
        let (first, last, count) = write_outlines(&mut objs, &opts.outlines, root, &page_objs);
        objs.add(
            root,
            format!("<< /Type /Outlines /First {first} 0 R /Last {last} 0 R /Count {count} >>"),
        );
        let _ = write!(cat, " /Outlines {root} 0 R /PageMode /UseOutlines");
    }
    cat.push_str(" >>");
    objs.add(catalog, cat);
    // info
    let mut inf = String::from("<< /Producer (folio)");
    for (k, v) in [
        ("Title", &opts.info.title),
        ("Author", &opts.info.author),
        ("Subject", &opts.info.subject),
        ("Keywords", &opts.info.keywords),
    ] {
        if let Some(v) = v {
            let _ = write!(inf, " /{k} {}", pdf_string(v));
        }
    }
    if let Some(t) = opts.creation_date {
        let d = pdf_date(t);
        let _ = write!(inf, " /CreationDate {d} /ModDate {d}");
    }
    inf.push_str(" >>");
    objs.add(info, inf);
    Ok((
        objs.assemble(catalog, info),
        synctex::resolve_pages(sync_pages),
    ))
}

/// One link annotation (SPEC §8): `#name` targets go to the named destination (a
/// `/GoTo` to the name, which the catalog's `/Dests` name tree maps to an `/XYZ`
/// destination), others are URIs. The rectangle grows by pdfTeX's `\pdflinkmargin`
/// (1pt).
fn link_annot(
    l: &content::LinkRect,
    opts: &PdfOptions,
    dests: &std::collections::HashMap<String, (usize, i64, i64)>,
) -> Option<String> {
    let (borders, names) = (opts.link_borders, &opts.dest_names);
    let margin = 65_536;
    let r = [
        l.rect[0] - margin,
        l.rect[1] - margin,
        l.rect[2] + margin,
        l.rect[3] + margin,
    ];
    let r: Vec<String> = r.iter().map(|&v| bp_round(Scaled(v as i32))).collect();
    let (action, color) = if let LinkTarget::Dest(name) = &l.target {
        let name = opts.link_dests.get(name).unwrap_or(name);
        dests.get(name)?;
        let shown = names.get(name).unwrap_or(name);
        let a = format!("/A << /S /GoTo /D {} >>", pdf_string(shown));
        let c = if name.starts_with("cite.") {
            "0 1 0"
        } else {
            "1 0 0"
        };
        (a, c)
    } else {
        let LinkTarget::Uri(u) = &l.target else {
            return None;
        };
        (format!("/A << /S /URI /URI {} >>", pdf_string(u)), "0 1 1")
    };
    let border = if borders {
        format!("/Border [0 0 1] /H /I /C [{color}]")
    } else {
        "/Border [0 0 0]".to_string()
    };
    Some(format!(
        " << /Type /Annot /Subtype /Link {border} /Rect [{}] {action} >>",
        r.join(" ")
    ))
}

/// The bytes a PDF string literal written by [`pdf_string`] stands for (name-tree
/// keys are sorted by them).
fn dest_key(lit: &str) -> Vec<u8> {
    if let Some(h) = lit.strip_prefix('<').and_then(|x| x.strip_suffix('>')) {
        return (0..h.len() / 2)
            .filter_map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok())
            .collect();
    }
    let inner = lit
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(lit);
    let mut out = Vec::new();
    let mut esc = false;
    for b in inner.bytes() {
        if esc {
            out.push(b);
            esc = false;
        } else if b == b'\\' {
            esc = true;
        } else {
            out.push(b);
        }
    }
    out
}

fn bp_round(s: Scaled) -> String {
    let u = (f64::from(s.0) / 65_781.76 * 1000.0).round() as i64;
    let (i, f) = (u.div_euclid(1000), u.rem_euclid(1000));
    if f == 0 {
        i.to_string()
    } else {
        format!("{i}.{}", format!("{f:03}").trim_end_matches('0'))
    }
}

fn write_outlines(
    objs: &mut Objects,
    items: &[Outline],
    parent: i32,
    pages: &[(i32, i32)],
) -> (i32, i32, usize) {
    let nums: Vec<i32> = items.iter().map(|_| objs.alloc()).collect();
    let mut count = items.len();
    for (k, it) in items.iter().enumerate() {
        let mut d = format!("<< /Title {} /Parent {parent} 0 R", pdf_string(&it.title));
        if k > 0 {
            let _ = write!(d, " /Prev {} 0 R", nums[k - 1]);
        }
        if k + 1 < nums.len() {
            let _ = write!(d, " /Next {} 0 R", nums[k + 1]);
        }
        if let Some((p, _)) = pages.get(it.page) {
            let _ = write!(d, " /Dest [{p} 0 R /XYZ null null null]");
        }
        if !it.children.is_empty() {
            let (f, l, c) = write_outlines(objs, &it.children, nums[k], pages);
            count += c;
            let _ = write!(d, " /First {f} 0 R /Last {l} 0 R /Count {c}");
        }
        d.push_str(" >>");
        objs.add(nums[k], d);
    }
    (nums[0], nums[nums.len() - 1], count)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8: deterministic dates from SOURCE_DATE_EPOCH.
    #[test]
    fn s8_pdf_date_is_utc() {
        assert_eq!(pdf_date(0), "(D:19700101000000Z)");
        assert_eq!(pdf_date(1_700_000_000), "(D:20231114221320Z)");
    }

    // SPEC §8: an included page's unfiltered content is deflated (at FORM_LEVEL) as its
    // file is read on a worker thread, and decodes to the content
    #[test]
    fn s8_pdf_form_content_deflated_when_read() {
        let dir = std::env::temp_dir().join(format!("folio-form-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("fig.pdf");
        let content = b"0 0 m 10 10 l S\n".repeat(64);
        std::fs::write(&path, pdfread::tests::tiny_pdf(&content, "")).expect("written");
        let mut images = ImageStore::new();
        let (id, info) = images.add(&path).expect("a PDF page");
        assert!(info.form);
        let mut files = read_pdf_pages(&images, &[true], 9);
        let file = files.remove(&path).expect("read").expect("parsed");
        let (page, z) = file.pages[&id.0].as_ref().expect("the page");
        assert!(page.filter.is_none());
        let z = z.as_ref().expect("deflated");
        assert!(z.len() < content.len());
        let back = miniz_oxide::inflate::decompress_to_vec_zlib(z).expect("inflates");
        assert_eq!(back, content);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn s8_strings_are_escaped() {
        assert_eq!(pdf_string("a(b)"), "(a\\(b\\))");
        assert_eq!(pdf_string("é"), "<FEFF00E9>");
    }
}
