//! Font embedding through `slimtex-fonts` (Type 1 subsets, `/Widths`,
//! `ToUnicode` maps), driven by the TFM metrics of `folio-layout`.

use crate::objects::Objects;
use crate::PdfError;
use folio_layout::{Font, FontId};
use slimtex_fonts::{Config, FileKind, FontBackend, Host, TexFont};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// File lookup for the font backend (map files, `.pfb`, `.enc`, ...).
pub trait FontFiles {
    /// Finds a font-related file.
    fn find_font_file(&self, name: &[u8], kind: FileKind) -> Option<PathBuf>;
    /// Finds a TeX input file (used for `glyphtounicode.tex`).
    fn find_tex(&self, name: &str) -> Option<PathBuf>;
}

impl FontFiles for folio_layout::KpseResolver {
    fn find_font_file(&self, name: &[u8], kind: FileKind) -> Option<PathBuf> {
        use slimtex_kpse::FileFormat as F;
        let k = self.kpse();
        match kind {
            FileKind::FontMap => k.find_file(name, F::FontMap),
            FileKind::Enc => k.find_file(name, F::Enc),
            FileKind::Type1 => k.find_file(name, F::Type1),
            FileKind::TrueType => k.find_file(name, F::TrueType),
            FileKind::OpenType => k.find_file(name, F::OpenType),
            FileKind::Sfd => k.find_file(name, F::Sfd),
            FileKind::MiscFonts => k.find_file(name, F::MiscFonts),
            FileKind::Pk { dpi } => {
                let mut n = name.to_vec();
                n.extend_from_slice(format!(".{dpi}pk").as_bytes());
                k.find_file(&n, F::Pk)
            }
        }
    }
    fn find_tex(&self, name: &str) -> Option<PathBuf> {
        self.kpse().find_file(name, slimtex_kpse::FileFormat::Tex)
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

/// The fonts used by a document and their PDF object numbers.
pub(crate) struct UsedFonts {
    /// font id -> (object number, used characters)
    pub fonts: BTreeMap<FontId, (i32, Vec<bool>)>,
    /// TFM name -> the font that carries the PDF font object. As in pdfTeX, the same
    /// TFM at several sizes is one PDF font, selected with different `Tf` sizes.
    base: BTreeMap<String, FontId>,
}

impl UsedFonts {
    pub fn new() -> UsedFonts {
        UsedFonts {
            fonts: BTreeMap::new(),
            base: BTreeMap::new(),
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
        let name = &store.get(f).name;
        let base = *self.base.entry(name.clone()).or_insert(f);
        let e = self
            .fonts
            .entry(base)
            .or_insert_with(|| (objs.alloc(), vec![false; 256]));
        if let Some(u) = e.1.get_mut(usize::from(c)) {
            *u = true;
        }
        base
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
    used: &UsedFonts,
    fonts: &folio_layout::FontStore,
    files: &dyn FontFiles,
    opts: &crate::PdfOptions,
) -> Result<(), PdfError> {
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
    if opts.tounicode {
        if let Some(p) = files.find_tex("glyphtounicode.tex") {
            let s = std::fs::read(&p)
                .map_err(|e| PdfError::Font(format!("glyphtounicode.tex: {e}")))?;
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
                be.def_tounicode(&mut host, g, &r2[..b]);
            }
        }
    }
    let err = |e: slimtex_fonts::FontError| PdfError::Font(e.to_string());
    for (&fid, (objnum, chars)) in &used.fonts {
        let f: &Font = fonts.get(fid);
        let fm = be.fm_lookup(&mut host, f.name.as_bytes()).map_err(err)?;
        if fm.is_none() {
            return Err(PdfError::Font(format!(
                "no map entry for font `{}` (bitmap fonts are not supported)",
                f.name
            )));
        }
        let mut tf = TexFont::new(i32::from(fid.0) + 1, f.name.as_bytes(), f.size.0);
        tf.fm = fm;
        tf.dsize = f.design_size.0;
        tf.bc = i32::from(f.bc);
        tf.ec = i32::from(f.ec);
        for c in 0..256u16 {
            if let Some(m) = f.char(c) {
                tf.widths[usize::from(c)] = m.width.0;
                tf.heights[usize::from(c)] = m.height.0;
                tf.depths[usize::from(c)] = m.depth.0;
            }
            tf.used[usize::from(c)] = chars[usize::from(c)] && c >= f.bc && c <= f.ec;
        }
        tf.slant = f.slant().0;
        tf.x_height = f.x_height().0;
        tf.quad = f.quad().0;
        be.do_pdf_font(&mut host, objs, *objnum, &tf).map_err(err)?;
    }
    be.write_font_stuff(&mut host, objs).map_err(err)?;
    Ok(())
}
