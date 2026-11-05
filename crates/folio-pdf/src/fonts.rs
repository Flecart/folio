//! Font embedding through `slimtex-fonts` (Type 1 subsets, `/Widths`,
//! `ToUnicode` maps), driven by the TFM metrics of `folio-layout`.

use crate::objects::Objects;
use crate::PdfError;
use folio_layout::{Font, FontId};
use slimtex_fonts::{Config, FileKind, FmId, FontBackend, Host, TexFont};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// File lookup for the font backend (map files, `.pfb`, `.enc`, ...).
pub trait FontFiles {
    /// Finds a font-related file.
    fn find_font_file(&self, name: &[u8], kind: FileKind) -> Option<PathBuf>;
    /// Finds a TeX input file (used for `glyphtounicode.tex`).
    fn find_tex(&self, name: &str) -> Option<PathBuf>;
    /// Further map files whose entries are added (pdfTeX's `\pdfmapfile{+..}`) when a
    /// font has no entry in the default map: the `pdftex.map` of the later data trees
    /// and of the system tree, whose fonts the first tree's map does not list
    /// (SPEC §8.1).
    fn fallback_map_files(&self, _map: &str) -> Vec<PathBuf> {
        Vec::new()
    }
}

impl FontFiles for folio_layout::KpseResolver {
    fn find_font_file(&self, name: &[u8], kind: FileKind) -> Option<PathBuf> {
        use slimtex_kpse::FileFormat as F;
        let k = self.search();
        match kind {
            FileKind::FontMap => k.find(name, F::FontMap),
            FileKind::Enc => k.find(name, F::Enc),
            FileKind::Type1 => k.find(name, F::Type1),
            FileKind::TrueType => k.find(name, F::TrueType),
            FileKind::OpenType => k.find(name, F::OpenType),
            FileKind::Sfd => k.find(name, F::Sfd),
            FileKind::MiscFonts => k.find(name, F::MiscFonts),
            // kpathsea's glyph lookup: tolerance, fallback resolutions, and mktexpk
            // only when opted in (`KpseResolver::with_mktexpk`, ADR-0005)
            FileKind::Pk { dpi } => k.find_pk(name, dpi),
        }
    }
    fn find_tex(&self, name: &str) -> Option<PathBuf> {
        self.search().find(name, slimtex_kpse::FileFormat::Tex)
    }
    fn fallback_map_files(&self, map: &str) -> Vec<PathBuf> {
        // the first is the default map, read anyway
        self.search()
            .find_each(map, slimtex_kpse::FileFormat::FontMap)
            .into_iter()
            .skip(1)
            .map(|h| h.1)
            .collect()
    }
}

/// Adapts [`FontFiles`] to the backend's [`Host`]; collects warnings.
struct HostAdapter<'a> {
    files: &'a dyn FontFiles,
    log: Vec<u8>,
}

impl Host for HostAdapter<'_> {
    fn find_file(&mut self, name: &[u8], kind: FileKind) -> Option<PathBuf> {
        self.files.find_font_file(name, kind)
    }
    fn print(&mut self, s: &[u8]) {
        self.log.extend_from_slice(s);
    }
    fn print_ln(&mut self) {
        self.log.push(b'\n');
    }
    fn invocation_name(&self) -> &[u8] {
        b"folio"
    }
}

/// One PDF font: its object number, the characters used, and its map entry.
pub(crate) struct PdfFont {
    pub objnum: i32,
    pub used: Vec<bool>,
    fm: Option<FmId>,
    /// No scalable map entry: a bitmap (PK) font, written as Type 3 (SPEC §6.4).
    pub bitmap: bool,
}

/// The fonts used by a document and their PDF object numbers. Owns the font backend
/// (with the map file loaded), because the content writer needs to know which fonts are
/// bitmap fonts: their text advances by the PK widths (pdfTeX's `adv_char_width`).
pub(crate) struct UsedFonts<'a> {
    /// font id -> its PDF font
    pub fonts: BTreeMap<FontId, PdfFont>,
    /// TFM name -> the font that carries the PDF font object. As in pdfTeX, the same
    /// TFM at several sizes is one PDF font, selected with different `Tf` sizes.
    base: BTreeMap<String, FontId>,
    /// TFM name -> (map entry, is a bitmap font)
    kinds: BTreeMap<String, (Option<FmId>, bool)>,
    be: FontBackend,
    host: HostAdapter<'a>,
    err: Option<PdfError>,
    /// Map files not read yet, read when a font has no map entry.
    fallback_maps: Vec<PathBuf>,
}

impl<'a> UsedFonts<'a> {
    pub fn new(files: &'a dyn FontFiles, opts: &crate::PdfOptions) -> UsedFonts<'a> {
        let mut be = FontBackend::new(Config {
            gen_tounicode: i32::from(opts.tounicode),
            ..Config::default()
        });
        if !opts.font_map_cache {
            be.set_map_cache_dir(None);
        }
        be.init_map_file(opts.font_map.as_bytes());
        let mut host = HostAdapter {
            files,
            log: Vec::new(),
        };
        let mut err = None;
        if opts.tounicode {
            if let Some(p) = files.find_tex("glyphtounicode.tex") {
                match std::fs::read(&p) {
                    Ok(s) => load_glyph_to_unicode(&mut be, &mut host, &s),
                    Err(e) => err = Some(PdfError::Font(format!("glyphtounicode.tex: {e}"))),
                }
            }
        }
        UsedFonts {
            fonts: BTreeMap::new(),
            base: BTreeMap::new(),
            kinds: BTreeMap::new(),
            be,
            host,
            err,
            fallback_maps: files.fallback_map_files(&opts.font_map),
        }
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
        // an expanded font (SPEC §6.2) is its base font drawn with a scaled text matrix
        let f = store.get(f).expand_of.unwrap_or(f);
        let font = store.get(f);
        let name = &font.name;
        let (fm, bitmap) = if let Some(&k) = self.kinds.get(name) {
            k
        } else {
            let mut fm = match self.be.fm_lookup(&mut self.host, name.as_bytes()) {
                Ok(fm) => fm,
                Err(e) => {
                    self.err.get_or_insert(PdfError::Font(e.to_string()));
                    None
                }
            };
            if fm.is_none() && !self.fallback_maps.is_empty() {
                // the font comes from the fallback tree: add its map (SPEC §8.1)
                for p in std::mem::take(&mut self.fallback_maps) {
                    let mut item = b"+".to_vec();
                    item.extend_from_slice(p.as_os_str().as_encoded_bytes());
                    if let Err(e) = self.be.pdf_map_file(&mut self.host, &item) {
                        self.err.get_or_insert(PdfError::Font(e.to_string()));
                    }
                }
                fm = self
                    .be
                    .fm_lookup(&mut self.host, name.as_bytes())
                    .unwrap_or(None);
            }
            let k = (fm, !self.be.is_scalable(fm));
            self.kinds.insert(name.clone(), k);
            k
        };
        // a bitmap font is one PDF font per size (each size is its own PK file)
        let key = if bitmap {
            format!("{name} {}", font.size.0)
        } else {
            name.clone()
        };
        let base = *self.base.entry(key).or_insert(f);
        let e = self.fonts.entry(base).or_insert_with(|| PdfFont {
            objnum: objs.alloc(),
            used: vec![false; 256],
            fm,
            bitmap,
        });
        if let Some(u) = e.used.get_mut(usize::from(c)) {
            *u = true;
        }
        base
    }

    /// Is the PDF font `base` (as returned by [`UsedFonts::mark`]) a bitmap font?
    pub fn is_bitmap(&self, base: FontId) -> bool {
        self.fonts.get(&base).is_some_and(|f| f.bitmap)
    }

    /// The advance of a bitmap font's character of TFM width `w` (pdfTeX's
    /// `getpkcharwidth`), in sp.
    pub fn pk_char_width(&self, size: i32, w: i32) -> i32 {
        self.be.get_pk_char_width(size, w)
    }
}

fn load_glyph_to_unicode(be: &mut FontBackend, host: &mut HostAdapter<'_>, s: &[u8]) {
    for line in s.split(|&c| c == b'\n') {
        let Some(rest) = line.strip_prefix(b"\\pdfglyphtounicode{") else {
            continue;
        };
        let Some(a) = rest.iter().position(|&c| c == b'}') else {
            continue;
        };
        let g = &rest[..a];
        let Some(r2) = rest.get(a + 2..) else {
            continue;
        };
        let Some(b) = r2.iter().position(|&c| c == b'}') else {
            continue;
        };
        be.def_tounicode(host, g, &r2[..b]);
    }
}

/// `/Widths` entries as the backend writes them: thousandths of the font
/// size with one decimal, i.e. integer units of 1/10000 em.
pub(crate) fn width_units(width: i32, size: i32) -> i64 {
    i64::from(slimtex_fonts::divide_scaled(width, size, 4).0)
}

/// Writes all font objects.
pub(crate) fn write_fonts(
    objs: &mut Objects,
    used: &mut UsedFonts<'_>,
    fonts: &folio_layout::FontStore,
) -> Result<(), PdfError> {
    if let Some(e) = used.err.take() {
        return Err(e);
    }
    let err = |e: slimtex_fonts::FontError| PdfError::Font(e.to_string());
    let UsedFonts {
        fonts: pdf_fonts,
        be,
        host,
        ..
    } = used;
    for (&fid, pf) in pdf_fonts.iter() {
        let f: &Font = fonts.get(fid);
        let mut tf = TexFont::new(i32::from(fid.0) + 1, f.name.as_bytes(), f.size.0);
        tf.fm = pf.fm;
        tf.dsize = f.design_size.0;
        tf.bc = i32::from(f.bc);
        tf.ec = i32::from(f.ec);
        for c in 0..256u16 {
            if let Some(m) = f.char(c) {
                tf.widths[usize::from(c)] = m.width.0;
                tf.heights[usize::from(c)] = m.height.0;
                tf.depths[usize::from(c)] = m.depth.0;
            }
            tf.used[usize::from(c)] = pf.used[usize::from(c)] && c >= f.bc && c <= f.ec;
        }
        tf.slant = f.slant().0;
        tf.x_height = f.x_height().0;
        tf.quad = f.quad().0;
        let before = host.log.len();
        be.do_pdf_font(host, objs, pf.objnum, &tf).map_err(err)?;
        if pf.bitmap && pf.fm.is_none() {
            // writet3 reports a missing PK file only as a warning; make it an error
            let log = String::from_utf8_lossy(&host.log[before..]);
            if log.contains("not found") {
                return Err(PdfError::Font(format!(
                    "font `{}` has no map entry and no PK file was found",
                    f.name
                )));
            }
        }
    }
    be.write_font_stuff(host, objs).map_err(err)?;
    Ok(())
}
