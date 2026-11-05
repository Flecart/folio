//! # folio-pdf
//!
//! The PDF writer of Folio (SPEC §8). [`write_pdf`] takes laid-out pages
//! ([`folio_layout::PageBox`]) and produces a PDF 1.5 file with object
//! streams and a cross-reference stream, Flate compression (the
//! zlib-identical deflate of `slimtex-images`), Type 1 font subsets with
//! `/Widths` and `ToUnicode` maps (through `slimtex-fonts`), images (through
//! `slimtex-images`) and the document info dictionary.
//!
//! Output is deterministic: no timestamp is written unless
//! [`PdfOptions::creation_date`] is set (see [`PdfOptions::from_env`] for
//! `SOURCE_DATE_EPOCH`), and the file `/ID` is a digest of the content.

mod color;
mod content;
mod fonts;
mod images;
mod md5;
mod objects;
pub mod synctex;

pub use fonts::FontFiles;

use content::PageWriter;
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
    /// Use `slimtex-fonts`' persistent parsed-map cache (`$SLIMTEX_FONTS_CACHE`, else
    /// `$XDG_CACHE_HOME/slimtex`, else `~/.cache/slimtex`). Off by default: it writes
    /// outside the build (ADR-0005). The `folio` CLI turns it on; tests never do.
    pub font_map_cache: bool,
    /// Write `ToUnicode` maps (from `glyphtounicode.tex`).
    pub tounicode: bool,
    /// Bookmarks.
    pub outlines: Vec<Outline>,
    /// Draw hyperref's link borders (`/Border [0 0 1]`, red for internal links,
    /// green for citations (`#cite.` targets), cyan for URIs); `false` is
    /// `hidelinks`/`colorlinks`.
    pub link_borders: bool,
}

impl Default for PdfOptions {
    fn default() -> Self {
        PdfOptions {
            compress_level: 9,
            object_streams: true,
            creation_date: None,
            info: DocInfo::default(),
            font_map: "pdftex.map".to_string(),
            font_map_cache: false,
            tounicode: true,
            outlines: Vec::new(),
            link_borders: false,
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

/// Images referenced by `Node::Image` (by [`ImageId`]).
#[derive(Clone, Debug, Default)]
pub struct ImageStore {
    paths: Vec<PathBuf>,
    /// Canonical path → index and size, so that a file referenced under
    /// several names is included once.
    seen: std::collections::HashMap<PathBuf, (ImageId, ImageInfo)>,
    infos: Vec<ImageInfo>,
}

/// Natural size of an image: pixels and resolution (0 = unknown, 72 dpi
/// is assumed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// Width in pixels (or bp for PDF).
    pub width: i32,
    /// Height in pixels (or bp for PDF).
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

struct ImgHost {
    log: Vec<u8>,
    page_group: i32,
}

impl slimtex_images::ImageHost for ImgHost {
    fn find_input_file(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let p = Path::new(std::str::from_utf8(name).ok()?);
        p.exists().then(|| name.to_vec())
    }
    fn tex_print(&mut self, s: &[u8]) {
        self.log.extend_from_slice(s);
    }
    fn warn(&mut self, msg: &[u8]) {
        self.log.extend_from_slice(msg);
    }
    fn page_group_val(&self) -> i32 {
        self.page_group
    }
    fn set_page_group_val(&mut self, v: i32) {
        self.page_group = v;
    }
}

impl ImageStore {
    /// An empty store.
    pub fn new() -> ImageStore {
        ImageStore::default()
    }

    /// Registers an image file (PNG, JPEG, JBIG2 or PDF) and returns the
    /// id to use in `Node::Image`, with its natural size.
    pub fn add(&mut self, path: impl Into<PathBuf>) -> Result<(ImageId, ImageInfo), PdfError> {
        let path = path.into();
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if let Some(&r) = self.seen.get(&key) {
            return Ok(r);
        }
        let info = probe(&path)?;
        self.paths.push(path);
        let r = (ImageId(self.paths.len() - 1), info);
        self.infos.push(info);
        self.seen.insert(key, r);
        Ok(r)
    }
}

fn read(
    images: &mut slimtex_images::Images,
    host: &mut ImgHost,
    out: &mut dyn slimtex_images::PdfOut,
    path: &Path,
) -> Result<i32, PdfError> {
    let cfg = slimtex_images::ImageConfig::default();
    let name = path.to_string_lossy().into_owned();
    images
        .read_image(host, &cfg, out, name.as_bytes(), 1, None, 0, 1, 1, 5, 0)
        .map_err(|e| PdfError::Image(e.0))
}

fn probe(path: &Path) -> Result<ImageInfo, PdfError> {
    let mut images = slimtex_images::Images::new();
    let mut host = ImgHost {
        log: Vec::new(),
        page_group: 0,
    };
    let mut sink = slimtex_images::testsink::TestSink::new(0, 1);
    let i = read(&mut images, &mut host, &mut sink, path)?;
    Ok(ImageInfo {
        width: images.image_width(i),
        height: images.image_height(i),
        x_res: images.image_x_res(i),
        y_res: images.image_y_res(i),
        form: images.is_pdf_image(i),
    })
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
    write_pdf_synced(pages, fonts, images, files, opts).map(|(pdf, _)| pdf)
}

/// [`write_pdf`], also returning the `SyncTeX` boxes of every page (SPEC §9.4).
#[allow(clippy::similar_names, clippy::too_many_lines)]
pub fn write_pdf_synced(
    pages: &[PageBox],
    fonts: &FontStore,
    images: &ImageStore,
    files: &dyn FontFiles,
    opts: &PdfOptions,
) -> Result<(Vec<u8>, Vec<synctex::SyncPage>), PdfError> {
    let mut sync_pages = Vec::with_capacity(pages.len());
    let mut sync_last = None;
    let mut objs = Objects::new(opts.compress_level.clamp(0, 9), opts.object_streams);
    let catalog = objs.alloc();
    let pages_obj = objs.alloc();
    let info = objs.alloc();
    let mut used = UsedFonts::new(files, opts);
    let mut image_objs: Vec<Option<i32>> = vec![None; images.paths.len()];
    let mut page_objs = Vec::with_capacity(pages.len());
    let mut page_annots: Vec<Vec<content::LinkRect>> = Vec::new();
    let mut page_res: Vec<(Vec<folio_layout::FontId>, Vec<usize>)> = Vec::new();
    let mut colors = color::ColorStack::default();
    let mut dests: std::collections::HashMap<String, (usize, i64, i64)> =
        std::collections::HashMap::new();
    for page in pages {
        let page_obj = objs.alloc();
        let content_obj = objs.alloc();
        let mut w = PageWriter::new(fonts, &mut used, &mut objs, page.height);
        // the colour stack lives across pages (SPEC §6.6)
        colors.begin_page();
        w.colors = std::mem::take(&mut colors);
        w.sync_last = sync_last;
        w.forms = images
            .infos
            .iter()
            .map(|i| i.form.then(|| (i64::from(i.width), i64::from(i.height))))
            .collect();
        w.vlist(&page.content, i64::from(page.x.0), i64::from(page.y.0));
        colors = std::mem::take(&mut w.colors);
        sync_last = w.sync_last;
        sync_pages.push(synctex::SyncPage {
            width: i64::from(page.width.0),
            height: i64::from(page.height.0),
            boxes: std::mem::take(&mut w.sync),
        });
        let imgs: Vec<usize> = w
            .images
            .iter()
            .map(|i| i.0)
            .filter(|&i| i < image_objs.len())
            .collect();
        let links = std::mem::take(&mut w.links);
        for (name, h, v) in std::mem::take(&mut w.dests) {
            dests.entry(name).or_insert((page_objs.len(), h, v));
        }
        let text = w.finish();
        objs.add_stream(content_obj, "", text.as_bytes());
        page_objs.push((page_obj, content_obj));
        page_annots.push(links);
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
    // images: PNGs are encoded natively on worker threads (SPEC §8), the
    // rest through slimtex-images
    let used_imgs: Vec<bool> = (0..images.paths.len())
        .map(|i| page_res.iter().any(|(_, im)| im.contains(&i)))
        .collect();
    let jobs: Vec<Option<Vec<u8>>> = images
        .paths
        .iter()
        .zip(&used_imgs)
        .map(|(p, &u)| {
            let png = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
            if u && png {
                std::fs::read(p).ok()
            } else {
                None
            }
        })
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let encoded = images::encode_all(&jobs, threads);
    drop(jobs);
    let mut img_lib = slimtex_images::Images::new();
    let mut ihost = ImgHost {
        log: Vec::new(),
        page_group: 0,
    };
    let cfg = slimtex_images::ImageConfig::default();
    for (i, (slot, enc)) in image_objs.iter_mut().zip(encoded).enumerate() {
        if !used_imgs[i] {
            continue;
        }
        let n = objs.alloc();
        if let Some(e) = enc {
            let mut dict = e.dict;
            if let Some((sd, sdata)) = e.smask {
                let m = objs.alloc();
                objs.add_encoded_stream(m, &sd, &sdata, true);
                let _ = write!(dict, " /SMask {m} 0 R");
            }
            objs.add_encoded_stream(n, &dict, &e.data, e.flate);
        } else {
            let idx = read(&mut img_lib, &mut ihost, &mut objs, &images.paths[i])?;
            slimtex_images::PdfOut::begin_dict(&mut objs, n, 0);
            img_lib
                .write_image(idx, &mut ihost, &cfg, &mut objs)
                .map_err(|e| PdfError::Image(e.0))?;
        }
        *slot = Some(n);
    }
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
                if let Some(a) = link_annot(l, opts.link_borders, &dests, &page_objs, pages) {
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
    fonts::write_fonts(&mut objs, &mut used, fonts)?;
    // outlines
    let mut cat = format!("<< /Type /Catalog /Pages {pages_obj} 0 R");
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
    let id = objs.digest();
    Ok((objs.assemble(catalog, info, id), sync_pages))
}

/// One link annotation (SPEC §8): `#name` targets go to the named anchor (a
/// `/GoTo` with an explicit `/XYZ` destination), others are URIs. The
/// rectangle grows by pdfTeX's `\pdflinkmargin` (1pt).
#[allow(clippy::many_single_char_names)]
fn link_annot(
    l: &content::LinkRect,
    borders: bool,
    dests: &std::collections::HashMap<String, (usize, i64, i64)>,
    page_objs: &[(i32, i32)],
    pages: &[PageBox],
) -> Option<String> {
    let margin = 65_536;
    let r = [
        l.rect[0] - margin,
        l.rect[1] - margin,
        l.rect[2] + margin,
        l.rect[3] + margin,
    ];
    let r: Vec<String> = r.iter().map(|&v| bp_round(Scaled(v as i32))).collect();
    let (action, color) = if let LinkTarget::Dest(name) = &l.target {
        let &(p, h, v) = dests.get(name)?;
        let (pobj, _) = page_objs.get(p)?;
        let y = i64::from(pages[p].height.0) - v;
        let a = format!(
            "/A << /S /GoTo /D [{pobj} 0 R /XYZ {} {} null] >>",
            bp_round(Scaled(h as i32)),
            bp_round(Scaled(y as i32))
        );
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

    #[test]
    fn s8_strings_are_escaped() {
        assert_eq!(pdf_string("a(b)"), "(a\\(b\\))");
        assert_eq!(pdf_string("é"), "<FEFF00E9>");
    }
}
