//! Loaded fonts and the font store (SPEC §6.4).
//!
//! Licence: GPL-2.0-or-later, not folio's MIT OR Apache-2.0: its font-expansion
//! helpers follow pdftex.web (NOTICE.md, ADR-0003).

use crate::scaled::Scaled;
use crate::tfm::{parse_tfm, FontSize, TfmError};
use std::fmt;
use std::path::{Path, PathBuf};

/// Index of a font in a [`FontStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FontId(pub u16);

/// What follows a character in the TFM `char_info` tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// Nothing.
    None,
    /// Index of the start of the character's lig/kern program.
    LigKern(u16),
    /// Next larger character (math).
    List(u8),
    /// Extensible recipe index (math).
    Ext(u8),
}

/// Scaled metrics of one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharMetrics {
    /// Width.
    pub width: Scaled,
    /// Height.
    pub height: Scaled,
    /// Depth.
    pub depth: Scaled,
    /// Italic correction.
    pub italic: Scaled,
    /// Tag.
    pub tag: Tag,
}

/// One lig/kern instruction (TFM `lig_kern` word: skip, next, op, remainder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LigKern {
    /// `skip_byte`: >128 means "stop/restart", 128 means "stop after this".
    pub skip: u8,
    /// `next_char`: the right character this instruction applies to.
    pub next: u8,
    /// `op_byte`: ≥128 for a kern, else the ligature operation (0..=11).
    pub op: u8,
    /// `rem_byte`: ligature character, or low byte of the kern index.
    pub rem: u8,
}

/// TeX's `stop_flag`.
pub const STOP_FLAG: u8 = 128;
/// TeX's `kern_flag`.
pub const KERN_FLAG: u8 = 128;
/// TeX's `non_char`: no character / boundary.
pub const NON_CHAR: u16 = 256;

/// A font loaded at a given size: the TFM tables, scaled.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// TFM name, e.g. `cmr10`.
    pub name: String,
    /// The size the font was loaded at.
    pub size: Scaled,
    /// The design size from the TFM.
    pub design_size: Scaled,
    /// TFM checksum.
    pub checksum: u32,
    /// Smallest character code.
    pub bc: u16,
    /// Largest character code.
    pub ec: u16,
    /// Metrics, indexed by character code (256 entries, `None` = missing).
    pub chars: Vec<Option<CharMetrics>>,
    /// The lig/kern program.
    pub lig_kern: Vec<LigKern>,
    /// The kern table.
    pub kerns: Vec<Scaled>,
    /// Extensible recipes (top, mid, bot, rep).
    pub exten: Vec<[u8; 4]>,
    /// Parameters, 1-based (`params[0]` is unused): slant, space, stretch,
    /// shrink, x-height, quad, extra space, ...
    pub params: Vec<Scaled>,
    /// The right boundary character (`font_bchar`), or [`NON_CHAR`].
    pub bchar: u16,
    /// `font_false_bchar`: `bchar` if that character does not exist.
    pub false_bchar: u16,
    /// Start of the left boundary lig/kern program, if any.
    pub bchar_label: Option<usize>,
    /// `\hyphenchar` (negative or >255 disables hyphenation).
    pub hyphen_char: i32,
    /// `\skewchar` (math accents).
    pub skew_char: i32,
    /// The virtual font (SPEC §6.4), if a `.vf` file exists for this TFM.
    pub vf: Option<Box<crate::vf::VirtualFont>>,
    /// pdfTeX character protrusion and font expansion settings (SPEC §6.2), as
    /// microtype sets them; `None`: neither.
    pub mt: Option<Box<crate::microtype::FontMt>>,
    /// pdfTeX's `pdf_font_expand_ratio`: this font is `expand_of` expanded by `expand`
    /// thousandths (auto expansion: every width and kern scaled by `1000 + expand`).
    pub expand: i32,
    /// The unexpanded font an expanded one was made from.
    pub expand_of: Option<FontId>,
}

impl Font {
    /// Loads a font from TFM bytes.
    pub fn from_tfm(name: &str, data: &[u8], size: FontSize) -> Result<Font, TfmError> {
        parse_tfm(name, data, size)
    }

    /// Metrics of character `c`, if it exists.
    pub fn char(&self, c: u16) -> Option<&CharMetrics> {
        self.chars.get(usize::from(c)).and_then(Option::as_ref)
    }

    /// Does character `c` exist?
    pub fn has_char(&self, c: u16) -> bool {
        self.char(c).is_some()
    }

    /// Font parameter `n` (1-based), zero if absent.
    pub fn param(&self, n: usize) -> Scaled {
        self.params.get(n).copied().unwrap_or_default()
    }

    /// `\fontdimen1`: slant per point.
    pub fn slant(&self) -> Scaled {
        self.param(1)
    }
    /// `\fontdimen2`: interword space.
    pub fn space(&self) -> Scaled {
        self.param(2)
    }
    /// `\fontdimen3`: interword stretch.
    pub fn space_stretch(&self) -> Scaled {
        self.param(3)
    }
    /// `\fontdimen4`: interword shrink.
    pub fn space_shrink(&self) -> Scaled {
        self.param(4)
    }
    /// `\fontdimen5`: x-height (1ex).
    pub fn x_height(&self) -> Scaled {
        self.param(5)
    }
    /// `\fontdimen6`: quad (1em).
    pub fn quad(&self) -> Scaled {
        self.param(6)
    }
    /// `\fontdimen7`: extra space after sentences.
    pub fn extra_space(&self) -> Scaled {
        self.param(7)
    }

    /// Start of the lig/kern program for `left` ([`NON_CHAR`] for the left
    /// boundary), following a restart pointer if present.
    pub fn lig_kern_start(&self, left: u16) -> Option<usize> {
        if left == NON_CHAR {
            return self.bchar_label;
        }
        let Tag::LigKern(start) = self.char(left)?.tag else {
            return None;
        };
        let start = usize::from(start);
        let first = *self.lig_kern.get(start)?;
        if first.skip > STOP_FLAG {
            Some(256 * usize::from(first.op) + usize::from(first.rem))
        } else {
            Some(start)
        }
    }

    /// The kern amount of a kern instruction.
    pub fn kern_of(&self, i: LigKern) -> Scaled {
        let idx = 256 * usize::from(i.op.wrapping_sub(KERN_FLAG)) + usize::from(i.rem);
        self.kerns.get(idx).copied().unwrap_or_default()
    }

    /// Finds the lig/kern instruction between `left` and `right` (either may
    /// be [`NON_CHAR`] for a boundary), as TeX's main loop does.
    pub fn lig_kern_for(&self, left: u16, right: u16) -> Option<LigKern> {
        let mut k = self.lig_kern_start(left)?;
        loop {
            let i = *self.lig_kern.get(k)?;
            if u16::from(i.next) == right && i.skip <= STOP_FLAG {
                return Some(i);
            }
            if i.skip >= STOP_FLAG {
                return None;
            }
            k += usize::from(i.skip) + 1;
        }
    }

    /// Simple kern between two characters, if the font has one.
    pub fn kern_between(&self, left: u16, right: u16) -> Option<Scaled> {
        let i = self.lig_kern_for(left, right)?;
        (i.op >= KERN_FLAG).then(|| self.kern_of(i))
    }
}

/// Kinds of files the layout engine looks up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// TeX font metrics (`.tfm`).
    Tfm,
    /// TeX sources (hyphenation patterns, `.tex`).
    Tex,
    /// Virtual fonts (`.vf`).
    Vf,
}

/// File lookup used to find fonts and hyphenation patterns.
pub trait FileResolver {
    /// Finds a file by name.
    fn find(&self, name: &str, kind: FileKind) -> Option<PathBuf>;

    /// Finds `name`, a companion of the file `beside` that was found before (a font's
    /// VF beside its TFM): a resolver over several trees may search only the tree
    /// `beside` came from (SPEC §8.1). By default the same as [`FileResolver::find`].
    fn find_beside(&self, name: &str, kind: FileKind, beside: &Path) -> Option<PathBuf> {
        let _ = beside;
        self.find(name, kind)
    }

    /// Reads a file found by [`FileResolver::find`].
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }
}

/// A [`FileResolver`] backed by [`folio_data::Search`] (kpathsea-compatible search) over the
/// data trees of a [`folio_data::DataConfig`]: the folio data tree, then the system
/// TeX installation (SPEC §8.1).
pub struct KpseResolver {
    search: folio_data::Search,
}

impl fmt::Debug for KpseResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KpseResolver")
            .field("search", &self.search)
            .finish()
    }
}

impl KpseResolver {
    /// A resolver for program name `progname` (normally `pdflatex`) over the system
    /// TeX installation only.
    ///
    /// Hermetic (ADR-0005): it only finds existing files and never runs mktex scripts.
    /// A PK font that is not installed stays missing; see [`Self::with_mktexpk`].
    pub fn new(progname: &str) -> KpseResolver {
        KpseResolver::with_config(progname, &folio_data::DataConfig::system_only(), None)
    }

    /// A resolver over the trees of `config`, reporting every lookup to `trace`.
    pub fn with_config(
        progname: &str,
        config: &folio_data::DataConfig,
        trace: Option<folio_data::Trace>,
    ) -> KpseResolver {
        KpseResolver::from_search(folio_data::Search::new(progname, config).with_trace(trace))
    }

    /// A resolver over an existing search (sharing its trees, `ls-R` databases and
    /// caches with the clones of `search`).
    pub fn from_search(search: folio_data::Search) -> KpseResolver {
        // keep: as pdfTeX: `kpse_init_prog("PDFTEX", 600, <default mode>, NULL)` so that PK
        // fonts are found at \pdfpkresolution (SPEC §6.4)
        search.init_prog("PDFTEX", 600);
        KpseResolver { search }
    }

    /// Opt in to pdfTeX's behaviour of running `mktexpk` for a missing PK font (in
    /// the system tree; the folio data tree has no METAFONT).
    ///
    /// This spawns a subprocess that writes into the TeX tree (`$TEXMFVAR`), so
    /// libraries and tests never enable it (ADR-0005); the `folio` CLI does.
    #[must_use]
    pub fn with_mktexpk(self) -> KpseResolver {
        self.search.enable_mktexpk();
        self
    }

    /// The tree chain (every lookup through it is traced).
    pub fn search(&self) -> &folio_data::Search {
        &self.search
    }
}

impl FileResolver for KpseResolver {
    fn find(&self, name: &str, kind: FileKind) -> Option<PathBuf> {
        let fmt = match kind {
            FileKind::Tfm => folio_data::FileFormat::Tfm,
            FileKind::Tex => folio_data::FileFormat::Tex,
            FileKind::Vf => folio_data::FileFormat::Vf,
        };
        self.search.find(name, fmt)
    }

    fn find_beside(&self, name: &str, kind: FileKind, beside: &Path) -> Option<PathBuf> {
        let fmt = match kind {
            FileKind::Tfm => folio_data::FileFormat::Tfm,
            FileKind::Tex => folio_data::FileFormat::Tex,
            FileKind::Vf => folio_data::FileFormat::Vf,
        };
        self.search.find_beside(name, fmt, beside)
    }
}

/// Errors from loading fonts or patterns.
#[derive(Debug)]
pub enum LoadError {
    /// The file was not found.
    NotFound(String),
    /// The file could not be read.
    Io(String, std::io::Error),
    /// The TFM file is invalid.
    Tfm(String, TfmError),
    /// Too many fonts.
    TooManyFonts,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NotFound(n) => write!(f, "file `{n}` not found"),
            LoadError::Io(n, e) => write!(f, "cannot read `{n}`: {e}"),
            LoadError::Tfm(n, e) => write!(f, "font `{n}`: {e}"),
            LoadError::TooManyFonts => f.write_str("too many fonts"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A metric file found and read: its path and bytes.
type MetricFile = (PathBuf, std::sync::Arc<[u8]>);

/// All fonts of a document. Fonts are identified by [`FontId`].
#[derive(Clone, Debug, Default)]
pub struct FontStore {
    /// Shared with the store's clones (a layout's checkpoints, SPEC §7): a font is
    /// copied only when a clone changes it ([`FontStore::get_mut`]).
    fonts: Vec<std::sync::Arc<Font>>,
    vf_warnings: Vec<String>,
    /// Expanded fonts made so far: (base, expansion) → font.
    expanded: std::sync::Arc<std::collections::BTreeMap<(FontId, i32), FontId>>,
    /// The first font of each name and size (an expanded font shares its base's):
    /// [`FontStore::add`]'s reuse without a scan of all fonts.
    by_name: std::sync::Arc<std::collections::HashMap<(String, Scaled), FontId>>,
    /// The font each [`FontStore::load`] of a name and size gave: a font is looked up,
    /// read and parsed once, however often it is asked for (a book asks thousands of
    /// times for its few dozen fonts).
    loaded: std::sync::Arc<std::collections::HashMap<(String, FontSize), FontId>>,
    /// (These maps are shared with the store's clones until one of them adds to them.)
    /// The TFM and VF files found and read so far, by file name (`None`: not found): a
    /// font used at many sizes is looked up and read once.
    files: std::sync::Arc<std::collections::HashMap<String, Option<MetricFile>>>,
}

impl FontStore {
    /// An empty store.
    pub fn new() -> FontStore {
        FontStore::default()
    }

    /// Adds an already loaded font, reusing an identical one.
    pub fn add(&mut self, font: Font) -> Result<FontId, LoadError> {
        if let Some(&id) = self.by_name.get(&(font.name.clone(), font.size)) {
            return Ok(id);
        }
        let id = FontId(u16::try_from(self.fonts.len()).map_err(|_| LoadError::TooManyFonts)?);
        std::sync::Arc::make_mut(&mut self.by_name).insert((font.name.clone(), font.size), id);
        self.fonts.push(std::sync::Arc::new(font));
        Ok(id)
    }

    /// Loads TFM `name` at `size` through `resolver` (or reuses it). If `name.vf`
    /// exists the font is virtual (SPEC §6.4): its local fonts are loaded too and the
    /// packets are attached as [`Font::vf`]. A malformed VF or a missing local font
    /// leaves the font non-virtual (see [`FontStore::vf_warnings`]).
    pub fn load(
        &mut self,
        resolver: &dyn FileResolver,
        name: &str,
        size: FontSize,
    ) -> Result<FontId, LoadError> {
        self.load_depth(resolver, name, size, 0)
    }

    fn load_depth(
        &mut self,
        resolver: &dyn FileResolver,
        name: &str,
        size: FontSize,
        depth: u32,
    ) -> Result<FontId, LoadError> {
        let key = (name.to_string(), size);
        if let Some(&id) = self.loaded.get(&key) {
            return Ok(id);
        }
        let id = self.load_new(resolver, name, size, depth)?;
        std::sync::Arc::make_mut(&mut self.loaded).insert(key, id);
        Ok(id)
    }

    /// [`FontStore::load_depth`] of a name and size not loaded before.
    fn load_new(
        &mut self,
        resolver: &dyn FileResolver,
        name: &str,
        size: FontSize,
        depth: u32,
    ) -> Result<FontId, LoadError> {
        let file = format!("{name}.tfm");
        let (path, data) = match self.file(resolver, &file, FileKind::Tfm, None) {
            Ok(Some(f)) => f,
            Ok(None) => return Err(LoadError::NotFound(file)),
            Err(e) => return Err(LoadError::Io(file, e)),
        };
        let mut font =
            Font::from_tfm(name, &data, size).map_err(|e| LoadError::Tfm(name.to_string(), e))?;
        if let Some(&id) = self.by_name.get(&(font.name.clone(), font.size)) {
            return Ok(id);
        }
        if depth < 10 {
            let vf_file = format!("{name}.vf");
            // the VF of a data-tree font is in the data tree too (SPEC §8.1)
            match self.file(resolver, &vf_file, FileKind::Vf, Some(&path)) {
                Ok(Some((_, bytes))) => match self.load_vf(resolver, &bytes, font.size, depth) {
                    Ok(v) => font.vf = Some(Box::new(v)),
                    Err(e) => self.vf_warnings.push(format!("{vf_file}: {e}")),
                },
                Ok(None) => {}
                Err(e) => self.vf_warnings.push(format!("{vf_file}: {e}")),
            }
        }
        self.add(font)
    }

    /// The path and bytes of metric file `file` (`beside`: found as
    /// [`FileResolver::find_beside`] does), from [`FontStore::files`] after the first
    /// time; `None` if it is not found. A read error is not remembered.
    fn file(
        &mut self,
        resolver: &dyn FileResolver,
        file: &str,
        kind: FileKind,
        beside: Option<&Path>,
    ) -> std::io::Result<Option<MetricFile>> {
        if let Some(f) = self.files.get(file) {
            return Ok(f.clone());
        }
        let path = match beside {
            Some(b) => resolver.find_beside(file, kind, b),
            None => resolver.find(file, kind),
        };
        let f = match path {
            Some(p) => {
                let data = resolver.read(&p)?;
                Some((p, std::sync::Arc::from(data)))
            }
            None => None,
        };
        std::sync::Arc::make_mut(&mut self.files).insert(file.to_string(), f.clone());
        Ok(f)
    }

    fn load_vf(
        &mut self,
        resolver: &dyn FileResolver,
        bytes: &[u8],
        size: Scaled,
        depth: u32,
    ) -> Result<crate::vf::VirtualFont, String> {
        let raw = crate::vf::parse_vf(bytes).map_err(|e| e.to_string())?;
        let sizes = raw.font_sizes(size).map_err(|e| e.to_string())?;
        let mut ids = Vec::with_capacity(sizes.len());
        for (d, s) in raw.fonts.iter().zip(sizes) {
            if s.0 <= 0 {
                return Err(format!("local font `{}` has a bad size", d.name));
            }
            let id = self
                .load_depth(resolver, &d.name, FontSize::At(s), depth + 1)
                .map_err(|e| format!("local font: {e}"))?;
            ids.push(id);
        }
        raw.scale(size, ids).map_err(|e| e.to_string())
    }

    /// pdfTeX's `auto_expand_font`/`get_expand_font`: `base` expanded by `e`
    /// thousandths (widths, italic corrections and kerns scaled by `(1000 + e) / 1000`
    /// and rounded; the parameters are kept). A virtual font's local fonts are
    /// expanded by the same amount (`vf_expand_local_fonts`). `e == 0` is `base`.
    pub fn expanded(&mut self, base: FontId, e: i32) -> FontId {
        let base = self.get(base).expand_of.unwrap_or(base);
        if e == 0 {
            return base;
        }
        if let Some(&k) = self.expanded.get(&(base, e)) {
            return k;
        }
        let mut f = self.get(base).clone();
        let sc = |v: Scaled| Scaled(crate::microtype::round_xn_over_d(v.0, 1000 + e, 1000));
        for m in f.chars.iter_mut().flatten() {
            m.width = sc(m.width);
            m.italic = sc(m.italic);
        }
        for k in &mut f.kerns {
            *k = sc(*k);
        }
        if let Some(vf) = f.vf.as_mut() {
            let locals = vf.fonts.clone();
            vf.fonts = locals.into_iter().map(|l| self.expanded(l, e)).collect();
        }
        f.expand = e;
        f.expand_of = Some(base);
        let id = FontId(u16::try_from(self.fonts.len()).unwrap_or(u16::MAX));
        if self.fonts.len() < usize::from(u16::MAX) {
            self.fonts.push(std::sync::Arc::new(f));
            std::sync::Arc::make_mut(&mut self.expanded).insert((base, e), id);
            id
        } else {
            base
        }
    }

    /// Problems met while reading virtual fonts (the fonts stay non-virtual).
    pub fn vf_warnings(&self) -> &[String] {
        &self.vf_warnings
    }

    /// The font with id `id`.
    ///
    /// # Panics
    /// If `id` was not produced by this store.
    pub fn get(&self, id: FontId) -> &Font {
        &self.fonts[usize::from(id.0)]
    }

    /// Mutable access (e.g. to set `\hyphenchar`).
    pub fn get_mut(&mut self, id: FontId) -> &mut Font {
        std::sync::Arc::make_mut(&mut self.fonts[usize::from(id.0)])
    }

    /// All fonts with their ids.
    pub fn iter(&self) -> impl Iterator<Item = (FontId, &Font)> {
        self.fonts
            .iter()
            .enumerate()
            .map(|(i, f)| (FontId(i as u16), &**f))
    }

    /// Number of fonts.
    pub fn len(&self) -> usize {
        self.fonts.len()
    }

    /// Is the store empty?
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }
}
