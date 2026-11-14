//! Font embedding (SPEC §8.2): Type 1 subsets with `/Widths` from the TFM metrics, font
//! descriptors, `/Encoding` differences and `ToUnicode` maps, and Type 3 fonts from PK
//! bitmaps, built on the font programs of `folio-fonts`.

use crate::objects::Objects;
use crate::PdfError;
use folio_fonts::enc::Encoding;
use folio_fonts::mapfile::{MapEntry, MapFile};
use folio_fonts::pk::PkFont;
use folio_fonts::tounicode::GlyphList;
use folio_fonts::type1::{FontProgram, Type1Font};
use folio_layout::{Font, FontId};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// The kinds of font-related files the writer looks up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Font map files (`pdftex.map`).
    FontMap,
    /// Encoding files (`.enc`).
    Enc,
    /// Type 1 font programs (`.pfb`, `.pfa`).
    Type1,
    /// TrueType font programs.
    TrueType,
    /// OpenType font programs.
    OpenType,
    /// A PK bitmap font at a resolution (dpi).
    Pk {
        /// The resolution.
        dpi: u32,
    },
}

/// File lookup for the font writer (map files, `.pfb`, `.enc`, PK fonts, ...).
pub trait FontFiles {
    /// Finds a font-related file.
    fn find_font_file(&self, name: &str, kind: FileKind) -> Option<PathBuf>;
    /// Finds a TeX input file (used for `glyphtounicode.tex`).
    fn find_tex(&self, name: &str) -> Option<PathBuf>;
    /// Further map files whose entries are added (pdfTeX's `\pdfmapfile{+..}`) when a
    /// font has no entry in the default map: the `pdftex.map` of the later data trees
    /// and of the system tree, whose fonts the first tree's map does not list
    /// (SPEC §8.1).
    fn fallback_map_files(&self, _map: &str) -> Vec<PathBuf> {
        Vec::new()
    }
    /// Does a folio data tree ship the PK font `tfm` at `dpi`? Such a font is a
    /// bitmap font: it has no map entry in any tree, so the further map files are not
    /// read for it (SPEC §8.1). An internal check, not a traced lookup.
    fn bitmap_in_data_tree(&self, _tfm: &str, _dpi: u32) -> bool {
        false
    }
}

impl FontFiles for folio_layout::KpseResolver {
    fn find_font_file(&self, name: &str, kind: FileKind) -> Option<PathBuf> {
        use folio_data::FileFormat as F;
        let k = self.search();
        match kind {
            FileKind::FontMap => k.find(name, F::FontMap),
            FileKind::Enc => k.find(name, F::Enc),
            FileKind::Type1 => k.find(name, F::Type1),
            FileKind::TrueType => k.find(name, F::TrueType),
            FileKind::OpenType => k.find(name, F::OpenType),
            // the resolution tolerance, and mktexpk only when opted in
            // (`KpseResolver::with_mktexpk`, ADR-0005)
            FileKind::Pk { dpi } => k.find_pk(name, dpi),
        }
    }
    fn find_tex(&self, name: &str) -> Option<PathBuf> {
        self.search().find(name, folio_data::FileFormat::Tex)
    }
    fn fallback_map_files(&self, map: &str) -> Vec<PathBuf> {
        // the first is the default map, read anyway
        self.search()
            .find_each(map, folio_data::FileFormat::FontMap)
            .into_iter()
            .skip(1)
            .map(|h| h.1)
            .collect()
    }
    fn bitmap_in_data_tree(&self, tfm: &str, dpi: u32) -> bool {
        self.search().data_tree_has_pk(tfm, dpi)
    }
}

/// How a TFM font is drawn.
#[derive(Clone, Debug)]
enum Kind {
    /// A map entry: a Type 1 font (embedded when the entry names a font file).
    Mapped(Rc<MapEntry>),
    /// No map entry: a Type 3 font from the PK bitmaps at this resolution.
    Bitmap(Rc<PkFont>),
    /// No map entry and no PK file.
    Missing,
}

/// One PDF font: its object number, the characters used, and how it is drawn.
pub(crate) struct PdfFont {
    pub objnum: i32,
    pub used: Vec<bool>,
    kind: Kind,
}

/// A font as the content writer sees it: the font carrying its PDF font object, a
/// mapped font's `ExtendFont` and `SlantFont`, a bitmap font's pixel size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TableFont {
    pub base: FontId,
    pub extend: f64,
    pub slant: f64,
    pub pixel: Option<f64>,
}

/// [`UsedFonts`] read-only, by font id, for writing pages on several threads: every
/// font of the pages is marked first, in page order, so that the PDF fonts get their
/// object numbers in the order of first use.
#[derive(Clone, Debug, Default)]
pub(crate) struct FontTable {
    fonts: Vec<Option<TableFont>>,
}

impl FontTable {
    /// Font `f` (marked before).
    pub fn get(&self, f: FontId) -> TableFont {
        self.fonts
            .get(usize::from(f.0))
            .copied()
            .flatten()
            .unwrap_or(TableFont {
                base: f,
                extend: 1.0,
                slant: 0.0,
                pixel: None,
            })
    }

    /// The advance of a bitmap font's character of TFM width `w` (sp): the width its
    /// Type 3 `/Widths` entry gives (pixels with two decimals).
    pub fn pk_char_width(f: &TableFont, w: i32) -> i32 {
        match f.pixel {
            Some(px) => (type3_width(w, px) * px).round() as i32,
            None => w,
        }
    }
}

/// The fonts used by a document and their PDF object numbers. The content writer asks
/// it which fonts are bitmap fonts (their text advances by the Type 3 widths) and how a
/// mapped font is slanted or extended.
pub(crate) struct UsedFonts<'a> {
    /// font id -> its PDF font
    pub fonts: BTreeMap<FontId, PdfFont>,
    /// TFM name (and size, for bitmap fonts) -> the font that carries the PDF font
    /// object. As in pdfTeX, the same TFM at several sizes is one PDF font, selected
    /// with different `Tf` sizes.
    base: BTreeMap<String, FontId>,
    /// font id -> the font that carries its PDF font object ([`UsedFonts::mark`]'s
    /// answer, memoised: it is asked for every glyph)
    owner: std::collections::HashMap<FontId, FontId>,
    /// TFM name -> map entry (or none)
    entries: BTreeMap<String, Option<Rc<MapEntry>>>,
    /// (TFM name, dpi) -> the PK font
    pks: BTreeMap<(String, u32), Option<Rc<PkFont>>>,
    files: &'a dyn FontFiles,
    map: MapFile,
    glyphs: Option<GlyphList>,
    err: Option<PdfError>,
    /// The name of the default map (`pdftex.map`); the further maps of the same name
    /// are looked up only when a font has no entry in it (SPEC §8.1), so a run whose
    /// fonts are all in the first tree's map never searches the later trees for theirs.
    map_name: String,
    /// Have the further maps been added?
    fallback_done: bool,
}

/// The map file at `p`, its index from the derived-data cache when it is there (SPEC
/// §8.1).
fn open_map(p: &Path) -> Option<MapFile> {
    folio_data::derived::get_or_build(
        "map2",
        p,
        |b| {
            let (img, base) = b.into_parts();
            MapFile::from_index_bytes(p, img, base)
        },
        |m| m.index_bytes().unwrap_or_default(),
        || MapFile::open(p).ok(),
    )
}

impl<'a> UsedFonts<'a> {
    pub fn new(files: &'a dyn FontFiles, opts: &crate::PdfOptions) -> UsedFonts<'a> {
        let mut err = None;
        let mut glyphs = None;
        if opts.tounicode {
            if let Some(p) = files.find_tex("glyphtounicode.tex") {
                glyphs = folio_data::derived::get_or_build(
                    "glyphs2",
                    &p,
                    |b| {
                        let (img, base) = b.into_parts();
                        GlyphList::from_image(img, base)
                    },
                    GlyphList::to_bytes,
                    || match std::fs::read(&p) {
                        Ok(s) => Some(GlyphList::parse(&String::from_utf8_lossy(&s))),
                        Err(e) => {
                            err = Some(PdfError::Font(format!("glyphtounicode.tex: {e}")));
                            None
                        }
                    },
                );
            }
        }
        let map = files
            .find_font_file(&opts.font_map, FileKind::FontMap)
            .and_then(|p| open_map(&p))
            .unwrap_or_default();
        UsedFonts {
            fonts: BTreeMap::new(),
            base: BTreeMap::new(),
            owner: std::collections::HashMap::new(),
            entries: BTreeMap::new(),
            pks: BTreeMap::new(),
            files,
            map,
            glyphs,
            err,
            map_name: opts.font_map.clone(),
            fallback_done: false,
        }
    }

    /// The map entry of `tfm` (drawn at `dpi` if it is a bitmap font).
    fn entry(&mut self, tfm: &str, dpi: u32) -> Option<Rc<MapEntry>> {
        if let Some(e) = self.entries.get(tfm) {
            return e.clone();
        }
        let mut e = self.map.get(tfm);
        if e.is_none() && !self.fallback_done && !self.files.bitmap_in_data_tree(tfm, dpi) {
            // the font may come from a later tree: add its maps (SPEC §8.1)
            self.fallback_done = true;
            let mut added = false;
            for p in self.files.fallback_map_files(&self.map_name) {
                if let Some(m) = open_map(&p) {
                    self.map.add(m);
                    added = true;
                }
            }
            if added {
                e = self.map.get(tfm);
            }
        }
        let e = e.map(Rc::new);
        self.entries.insert(tfm.to_string(), e.clone());
        e
    }

    fn pk(&mut self, tfm: &str, dpi: u32) -> Option<Rc<PkFont>> {
        let key = (tfm.to_string(), dpi);
        if let Some(p) = self.pks.get(&key) {
            return p.clone();
        }
        let pk = self
            .files
            .find_font_file(tfm, FileKind::Pk { dpi })
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| folio_fonts::pk::parse(&b).ok())
            .map(Rc::new);
        self.pks.insert(key, pk.clone());
        pk
    }

    /// Marks a character as used and returns the font that owns the PDF font object
    /// (the first font loaded from the same TFM).
    pub fn mark(
        &mut self,
        objs: &mut Objects,
        store: &folio_layout::FontStore,
        f: FontId,
        c: u16,
    ) -> FontId {
        let base = if let Some(&b) = self.owner.get(&f) {
            b
        } else {
            let b = self.owner_of(objs, store, f);
            self.owner.insert(f, b);
            b
        };
        if let Some(u) = self
            .fonts
            .get_mut(&base)
            .and_then(|e| e.used.get_mut(usize::from(c)))
        {
            *u = true;
        }
        base
    }

    /// The font that owns `f`'s PDF font object, which is created with the first.
    fn owner_of(
        &mut self,
        objs: &mut Objects,
        store: &folio_layout::FontStore,
        f: FontId,
    ) -> FontId {
        // an expanded font (SPEC §6.2) is its base font drawn with a scaled text matrix
        let f = store.get(f).expand_of.unwrap_or(f);
        let font = store.get(f);
        let name = font.name.clone();
        // pdfTeX's \pdfpkresolution (600) scaled by the font's magnification
        let dpi = pk_dpi(font);
        let kind = if let Some(e) = self.entry(&name, dpi) {
            Kind::Mapped(e)
        } else {
            match self.pk(&name, dpi) {
                Some(p) => Kind::Bitmap(p),
                None => Kind::Missing,
            }
        };
        // a bitmap font is one PDF font per size (each size is its own PK file)
        let key = if matches!(kind, Kind::Mapped(_)) {
            name
        } else {
            format!("{name} {}", font.size.0)
        };
        let base = *self.base.entry(key).or_insert(f);
        self.fonts.entry(base).or_insert_with(|| PdfFont {
            objnum: objs.alloc(),
            used: vec![false; 256],
            kind,
        });
        base
    }

    /// The pixel size (sp) of the bitmap font `base` (as returned by
    /// [`UsedFonts::mark`]), if it is one.
    fn pixel(&self, base: FontId) -> Option<f64> {
        match &self.fonts.get(&base)?.kind {
            Kind::Bitmap(pk) => Some(pixel_sp(pk)),
            _ => None,
        }
    }

    /// What the content writer needs of each font marked so far ([`FontTable`]).
    pub fn table(&self) -> FontTable {
        let mut t = FontTable::default();
        for (&f, &base) in &self.owner {
            let i = usize::from(f.0);
            if t.fonts.len() <= i {
                t.fonts.resize(i + 1, None);
            }
            let (extend, slant) = self.transform(base);
            t.fonts[i] = Some(TableFont {
                base,
                extend,
                slant,
                pixel: self.pixel(base),
            });
        }
        t
    }

    /// `ExtendFont` and `SlantFont` of a mapped font (`(1, 0)` otherwise).
    pub fn transform(&self, base: FontId) -> (f64, f64) {
        match self.fonts.get(&base).map(|f| &f.kind) {
            Some(Kind::Mapped(e)) => (e.extend, e.slant),
            _ => (1.0, 0.0),
        }
    }
}

/// The resolution of a PK font for `font`: 600 dpi at the design size.
fn pk_dpi(font: &Font) -> u32 {
    let d = f64::from(font.design_size.0.max(1));
    (600.0 * f64::from(font.size.0) / d).round().max(1.0) as u32
}

/// The size of a PK font's pixel in sp.
fn pixel_sp(pk: &PkFont) -> f64 {
    let dpi = pk.dpi();
    if dpi > 0.0 {
        72.27 * 65536.0 / dpi
    } else {
        65536.0
    }
}

/// A Type 3 width: `w` in pixels, rounded to two decimals.
fn type3_width(w: i32, px: f64) -> f64 {
    (f64::from(w) / px * 100.0).round() / 100.0
}

/// `/Widths` entries: thousandths of the font size with one decimal, i.e. integer
/// units of 1/10000 em (`w × 10^4 / size`, rounded half away from zero).
pub(crate) fn width_units(width: i32, size: i32) -> i64 {
    if size == 0 {
        return 0;
    }
    let (w, s) = (i128::from(width), i128::from(size).abs());
    let q = (w.abs() * 20_000 + s) / (2 * s);
    let q = if (w < 0) ^ (size < 0) { -q } else { q };
    q as i64
}

/// Prints units of 1/10 (`7778` → `777.8`).
fn tenths(u: i64) -> String {
    let (i, f) = (u / 10, (u % 10).abs());
    if f == 0 {
        i.to_string()
    } else if u < 0 && i == 0 {
        format!("-0.{f}")
    } else {
        format!("{i}.{f}")
    }
}

fn num(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        let s = format!("{r:.4}");
        s.trim_end_matches('0').to_string()
    }
}

/// Six capital letters naming a subset, from the font and its glyphs (deterministic).
fn subset_tag(ps: &str, glyphs: &BTreeSet<String>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in ps
        .bytes()
        .chain(glyphs.iter().flat_map(|g| g.bytes().chain([0])))
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (0..6)
        .map(|_| {
            let c = (b'A' + (h % 26) as u8) as char;
            h /= 26;
            c
        })
        .collect()
}

/// Glyph names of a font by code: from its map encoding, else its built-in encoding.
fn code_names(enc: Option<&Encoding>, t1: Option<&Type1Font>) -> Vec<Option<String>> {
    (0..=255u8)
        .map(|c| match (enc, t1) {
            (Some(e), _) => e.glyph(c).map(str::to_string),
            (None, Some(t)) => t.encoding.glyph(c).map(str::to_string),
            (None, None) => folio_fonts::type1::standard_glyph(c).map(str::to_string),
        })
        .collect()
}

/// The Type 1 programs of the fonts marked so far, in file-name order, being read and
/// parsed on worker threads while the pages are written (parsing is most of a font's
/// cost).
pub(crate) struct Programs {
    names: Vec<String>,
    /// The first program in name order that was not found.
    missing: Option<PdfError>,
    job: Option<std::thread::JoinHandle<Vec<Result<Type1Font, PdfError>>>>,
}

/// Starts reading and parsing the programs of the fonts `used` has marked.
pub(crate) fn start_programs(used: &UsedFonts<'_>) -> Programs {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for pf in used.fonts.values() {
        if let Kind::Mapped(e) = &pf.kind {
            if let Some(f) = e.font_file.as_ref().filter(|_| e.is_type1()) {
                names.insert(f.clone());
            }
        }
    }
    // (the first error in name order is the one reported, as when done one by one)
    let mut paths = Vec::with_capacity(names.len());
    let mut missing = None;
    for name in &names {
        let Some(path) = used.files.find_font_file(name, FileKind::Type1) else {
            missing = Some(PdfError::Font(format!("font file `{name}` not found")));
            break;
        };
        paths.push(path);
    }
    let job = (!paths.is_empty()).then(|| {
        std::thread::spawn(move || {
            crate::objects::par_map(&paths, |path| {
                let data = std::fs::read(path)
                    .map_err(|e| PdfError::Font(format!("{}: {e}", path.display())))?;
                Type1Font::parse(&data)
                    .map_err(|e| PdfError::Font(format!("{}: {e}", path.display())))
            })
        })
    });
    Programs {
        names: names.into_iter().collect(),
        missing,
        job,
    }
}

/// Writes all font objects.
#[allow(clippy::too_many_lines)]
pub(crate) fn write_fonts(
    objs: &mut Objects,
    used: &mut UsedFonts<'_>,
    fonts: &folio_layout::FontStore,
    programs: Programs,
) -> Result<(), PdfError> {
    if let Some(e) = used.err.take() {
        return Err(e);
    }
    // encodings, in font order
    let mut encs: BTreeMap<String, Option<Rc<Encoding>>> = BTreeMap::new();
    for pf in used.fonts.values() {
        if let Kind::Mapped(e) = &pf.kind {
            if let Some(n) = &e.encoding {
                if !encs.contains_key(n) {
                    let v = used
                        .files
                        .find_font_file(n, FileKind::Enc)
                        .and_then(|p| std::fs::read(p).ok())
                        .and_then(|b| folio_fonts::enc::parse(&String::from_utf8_lossy(&b)))
                        .map(Rc::new);
                    if v.is_none() {
                        return Err(PdfError::Font(format!("encoding file `{n}` not found")));
                    }
                    encs.insert(n.clone(), v);
                }
            }
        }
    }
    let Programs {
        names,
        missing,
        job,
    } = programs;
    let parsed = job
        .map(|j| j.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        .unwrap_or_default();
    let mut programs: BTreeMap<String, Option<Arc<Type1Font>>> = BTreeMap::new();
    for (name, t) in names.into_iter().zip(parsed) {
        programs.insert(name, Some(Arc::new(t?)));
    }
    if let Some(e) = missing {
        return Err(e);
    }
    // the /Differences of each encoding: every code any font using it uses
    let mut diffs: BTreeMap<String, BTreeSet<u8>> = BTreeMap::new();
    for (&fid, pf) in &used.fonts {
        if let Kind::Mapped(e) = &pf.kind {
            if let Some(n) = &e.encoding {
                let f = fonts.get(fid);
                let set = diffs.entry(n.clone()).or_default();
                set.extend(used_codes(pf, f));
            }
        }
    }
    let mut enc_objs: BTreeMap<String, i32> = BTreeMap::new();
    for (n, codes) in &diffs {
        let Some(Some(enc)) = encs.get(n) else {
            continue;
        };
        let o = objs.alloc();
        let mut d = String::from("<< /Type /Encoding /Differences [");
        let mut prev: Option<u8> = None;
        for &c in codes {
            let Some(g) = enc.glyph(c) else { continue };
            if prev.is_none_or(|p| u16::from(p) + 1 != u16::from(c)) {
                let _ = write!(d, " {c}");
            }
            let _ = write!(d, " /{g}");
            prev = Some(c);
        }
        d.push_str(" ] >>");
        objs.add(o, d);
        enc_objs.insert(n.clone(), o);
    }
    // font programs shared by several TFMs (the same `.pfb` under several encodings)
    // are embedded once, with the union of their glyphs; the descriptor's metrics come
    // from the first font
    let mut groups: BTreeMap<(String, String, bool), Group> = BTreeMap::new();
    for (&fid, pf) in &used.fonts {
        let Kind::Mapped(e) = &pf.kind else { continue };
        let Some(file) = e.font_file.as_ref() else {
            continue;
        };
        let Some(Some(t1)) = programs.get(file) else {
            continue;
        };
        let enc = e
            .encoding
            .as_ref()
            .and_then(|n| encs.get(n).cloned().flatten());
        let names = code_names(enc.as_deref(), Some(t1));
        let key = (file.clone(), e.ps_name.clone(), e.include_whole);
        let g = groups.entry(key).or_insert_with(|| Group {
            first: fid,
            entry: e.clone(),
            t1: t1.clone(),
            glyphs: BTreeSet::new(),
            codes: BTreeMap::new(),
            builtin: e.encoding.is_none(),
            fd: 0,
            name: String::new(),
        });
        for c in used_codes(pf, fonts.get(fid)) {
            if let Some(n) = &names[usize::from(c)] {
                g.glyphs.insert(n.clone());
                if e.encoding.is_none() {
                    g.codes.entry(c).or_insert_with(|| n.clone());
                }
            }
        }
    }
    // the subsets are cut on worker threads, then written in group order
    let jobs: Vec<_> = groups
        .values()
        .map(|g| {
            (
                &*g.t1,
                g.entry.include_whole,
                &g.glyphs,
                &g.codes,
                g.builtin,
            )
        })
        .collect();
    let progs = crate::objects::par_map(&jobs, |&(t1, whole, glyphs, codes, builtin)| {
        if whole {
            t1.whole()
        } else {
            t1.subset(glyphs, codes, builtin)
        }
    });
    for (g, prog) in groups.values_mut().zip(progs) {
        write_program(objs, g, fonts.get(g.first), &prog);
    }
    let mut cmaps: BTreeMap<String, i32> = BTreeMap::new();
    // the Unicode text of glyph names ([`GlyphList::unicode`]), as looked up
    let mut unicode: std::collections::HashMap<String, Option<Vec<u16>>> =
        std::collections::HashMap::new();
    for (&fid, pf) in &used.fonts {
        let f: &Font = fonts.get(fid);
        match &pf.kind {
            Kind::Mapped(e) => {
                let enc = e
                    .encoding
                    .as_ref()
                    .and_then(|n| encs.get(n).cloned().flatten());
                let t1 = e
                    .font_file
                    .as_ref()
                    .and_then(|n| programs.get(n).cloned().flatten());
                let names = code_names(enc.as_deref(), t1.as_deref());
                let codes = used_codes(pf, f);
                let (first, last) = match (codes.first(), codes.last()) {
                    (Some(&a), Some(&b)) => (a, b),
                    _ => (f.bc.min(255) as u8, f.bc.min(255) as u8),
                };
                // /Widths over the used range, in the base font's size
                let widths_obj = objs.alloc();
                let mut w = String::from("[");
                for c in first..=last {
                    let wd = f.char(u16::from(c)).map_or(0, |m| m.width.0);
                    let u = width_units(wd, f.size.0);
                    #[allow(clippy::cast_precision_loss)] // widths are far below 2^52
                    let u = if (e.extend - 1.0).abs() > 1e-9 {
                        (u as f64 / e.extend).round() as i64
                    } else {
                        u
                    };
                    let _ = write!(w, " {}", tenths(u));
                }
                w.push_str(" ]");
                objs.add(widths_obj, w);
                let mut dict = format!(
                    "<< /Type /Font /Subtype /Type1 /FirstChar {first} /LastChar {last} /Widths {widths_obj} 0 R"
                );
                if let Some(o) = e.encoding.as_ref().and_then(|n| enc_objs.get(n)) {
                    let _ = write!(dict, " /Encoding {o} 0 R");
                }
                // ToUnicode: every code of the encoding with a known glyph name
                if let Some(gl) = &used.glyphs {
                    let key = format!(
                        "{}-{}",
                        f.name,
                        e.encoding
                            .as_deref()
                            .map_or("builtin", |n| n.trim_end_matches(".enc"))
                    );
                    let o = if let Some(&o) = cmaps.get(&key) {
                        Some(o)
                    } else {
                        // a font without entries of its own reads the shared names,
                        // which most fonts use the same of
                        let own = gl.has_font_entries(&f.name);
                        let map: BTreeMap<u8, Vec<u16>> = names
                            .iter()
                            .enumerate()
                            .filter_map(|(c, n)| {
                                let name = n.as_deref()?;
                                let units = if own {
                                    gl.unicode_in(&f.name, name)
                                } else {
                                    unicode
                                        .entry(name.to_string())
                                        .or_insert_with(|| gl.unicode(name))
                                        .clone()
                                };
                                Some((c as u8, units?))
                            })
                            .collect();
                        if map.is_empty() {
                            None
                        } else {
                            let o = objs.alloc();
                            let text = folio_fonts::tounicode::cmap(&key, &map);
                            objs.add_stream(o, "", text.as_bytes());
                            cmaps.insert(key, o);
                            Some(o)
                        }
                    };
                    if let Some(o) = o {
                        let _ = write!(dict, " /ToUnicode {o} 0 R");
                    }
                }
                let group = e.font_file.as_ref().and_then(|file| {
                    groups.get(&(file.clone(), e.ps_name.clone(), e.include_whole))
                });
                match group {
                    Some(g) => {
                        let _ = write!(
                            dict,
                            " /BaseFont /{} /FontDescriptor {} 0 R >>",
                            g.name, g.fd
                        );
                    }
                    // no font file: a reference to an installed font
                    None => {
                        let _ = write!(dict, " /BaseFont /{} >>", e.ps_name);
                    }
                }
                objs.add(pf.objnum, dict);
            }
            Kind::Bitmap(pk) => write_type3(objs, pf, f, pk),
            Kind::Missing => {
                return Err(PdfError::Font(format!(
                    "font `{}` has no map entry and no PK file was found",
                    f.name
                )));
            }
        }
    }
    Ok(())
}

/// One embedded font program and the fonts that use it.
struct Group {
    /// The first font using it (its metrics fill the descriptor).
    first: FontId,
    entry: Rc<MapEntry>,
    t1: Arc<Type1Font>,
    /// The glyphs all its fonts use.
    glyphs: BTreeSet<String>,
    /// Code → glyph for the font's own encoding.
    codes: BTreeMap<u8, String>,
    builtin: bool,
    /// The descriptor object, once written.
    fd: i32,
    /// The `/BaseFont` (with the subset tag).
    name: String,
}

/// Writes a font program (subset unless the map entry says `<<`) and its descriptor.
fn write_program(objs: &mut Objects, g: &mut Group, f: &Font, prog: &FontProgram) {
    let e = &g.entry;
    let t1 = &g.t1;
    g.name = if e.include_whole {
        e.ps_name.clone()
    } else {
        format!("{}+{}", subset_tag(&e.ps_name, &g.glyphs), e.ps_name)
    };
    let ff = objs.alloc();
    objs.add_stream(
        ff,
        &format!(
            "/Length1 {} /Length2 {} /Length3 0",
            prog.length1, prog.length2
        ),
        &prog.data,
    );
    g.fd = objs.alloc();
    let per_mille = |v: i32| -> String {
        let s = f.size.0;
        if s == 0 {
            "0".into()
        } else {
            ((f64::from(v) * 1000.0 / f64::from(s)).round() as i64).to_string()
        }
    };
    let ht = |c: u8| f.char(u16::from(c)).map_or(0, |m| m.height.0);
    let dp = |c: u8| f.char(u16::from(c)).map_or(0, |m| m.depth.0);
    let bb = t1.bbox;
    let mut desc = format!(
        "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] /Ascent {} /CapHeight {} /Descent {} /ItalicAngle {} /StemV {} /XHeight {}",
        g.name,
        e.flags.unwrap_or(4),
        num(bb[0]),
        num(bb[1]),
        num(bb[2]),
        num(bb[3]),
        per_mille(ht(b'h')),
        per_mille(ht(b'H')),
        per_mille(-dp(b'y')),
        (t1.italic_angle + 0.5).floor() as i64,
        num(t1.std_vw.unwrap_or(0.0)),
        per_mille(f.x_height().0),
    );
    if !e.include_whole {
        desc.push_str(" /CharSet (");
        for name in &g.glyphs {
            let _ = write!(desc, "/{name}");
        }
        desc.push(')');
    }
    let _ = write!(desc, " /FontFile {ff} 0 R >>");
    objs.add(g.fd, desc);
}

/// The used codes of a PDF font that the TFM has.
fn used_codes(pf: &PdfFont, f: &Font) -> Vec<u8> {
    (0..=255u8)
        .filter(|&c| pf.used[usize::from(c)] && u16::from(c) >= f.bc && u16::from(c) <= f.ec)
        .collect()
}

/// A Type 3 font from PK bitmaps: one glyph procedure per character, an image mask in
/// pixel units; the font matrix scales pixels to the font size.
#[allow(clippy::many_single_char_names, clippy::similar_names)] // PK and PDF field names
fn write_type3(objs: &mut Objects, pf: &PdfFont, f: &Font, pk: &PkFont) {
    let px = pixel_sp(pk);
    let m = px / f64::from(f.size.0.max(1));
    let codes = used_codes(pf, f);
    let mut procs = Vec::new();
    let mut bbox = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    let mut widths = Vec::new();
    for &c in &codes {
        let tfm = f.char(u16::from(c)).map_or(0, |m| m.width.0);
        let wx = type3_width(tfm, px);
        widths.push((c, wx));
        let Some(ch) = pk.char(u32::from(c)) else {
            continue;
        };
        let (w, h) = (i64::from(ch.width), i64::from(ch.height));
        let llx = -i64::from(ch.hoff);
        let ury = i64::from(ch.voff) + 1;
        let lly = ury - h;
        let urx = llx + w;
        if w > 0 && h > 0 {
            bbox = [
                bbox[0].min(llx),
                bbox[1].min(lly),
                bbox[2].max(urx),
                bbox[3].max(ury),
            ];
        }
        let mut s = format!("{wx} 0 {llx} {lly} {urx} {ury} d1\n").into_bytes();
        if w > 0 && h > 0 {
            s.extend_from_slice(
                format!("q\n{w} 0 0 {h} {llx} {lly} cm\nBI\n/W {w}\n/H {h}\n/IM true\n/BPC 1\n/D [1 0]\nID ")
                    .as_bytes(),
            );
            s.extend_from_slice(&ch.rows);
            s.extend_from_slice(b"\nEI\nQ\n");
        }
        let o = objs.alloc();
        objs.add_stream(o, "", &s);
        procs.push((c, o));
    }
    if bbox[0] == i64::MAX {
        bbox = [0, 0, 0, 0];
    }
    let (first, last) = (
        codes.first().copied().unwrap_or(0),
        codes.last().copied().unwrap_or(0),
    );
    let wo = objs.alloc();
    let mut w = String::from("[");
    for c in first..=last {
        let v = widths.iter().find(|x| x.0 == c).map_or(0.0, |x| x.1);
        let _ = write!(w, " {}", num(v));
    }
    w.push_str(" ]");
    objs.add(wo, w);
    let eo = objs.alloc();
    let mut d = String::from("<< /Type /Encoding /Differences [");
    let mut prev: Option<u8> = None;
    for (c, _) in &procs {
        if prev.is_none_or(|p| u16::from(p) + 1 != u16::from(*c)) {
            let _ = write!(d, " {c}");
        }
        let _ = write!(d, " /a{c}");
        prev = Some(*c);
    }
    d.push_str(" ] >>");
    objs.add(eo, d);
    let co = objs.alloc();
    let mut cp = String::from("<<");
    for (c, o) in &procs {
        let _ = write!(cp, " /a{c} {o} 0 R");
    }
    cp.push_str(" >>");
    objs.add(co, cp);
    let ms = format!("{m:.8}");
    let ms = ms.trim_end_matches('0');
    objs.add(
        pf.objnum,
        format!(
            "<< /Type /Font /Subtype /Type3 /Name /F{} /FontMatrix [{ms} 0 0 {ms} 0 0] /FontBBox [{} {} {} {}] /Resources << /ProcSet [/PDF /ImageB] >> /FirstChar {first} /LastChar {last} /Widths {wo} 0 R /Encoding {eo} 0 R /CharProcs {co} 0 R >>",
            pf.objnum, bbox[0], bbox[1], bbox[2], bbox[3]
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.2: /Widths units.
    #[test]
    fn s8_2_width_units() {
        // cmr10 'A' at 10pt: 0.750002 em
        assert_eq!(width_units(491_521, 655_360), 7500);
        assert_eq!(tenths(7778), "777.8");
        assert_eq!(tenths(5000), "500");
        assert_eq!(tenths(-3), "-0.3");
        assert_eq!(width_units(-1, 655_360), 0);
        assert_eq!(subset_tag("X", &BTreeSet::new()).len(), 6);
    }
}
