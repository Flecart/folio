//! Loaded fonts and the font store (SPEC §6.4).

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
}

/// File lookup used to find fonts and hyphenation patterns.
pub trait FileResolver {
    /// Finds a file by name.
    fn find(&self, name: &str, kind: FileKind) -> Option<PathBuf>;

    /// Reads a file found by [`FileResolver::find`].
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }
}

/// A [`FileResolver`] backed by `slimtex-kpse` (kpathsea-compatible search).
pub struct KpseResolver {
    kpse: slimtex_kpse::Kpse,
}

impl fmt::Debug for KpseResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KpseResolver").finish_non_exhaustive()
    }
}

impl KpseResolver {
    /// A resolver for program name `progname` (normally `pdflatex`).
    pub fn new(progname: &str) -> KpseResolver {
        KpseResolver {
            kpse: slimtex_kpse::Kpse::new(progname),
        }
    }

    /// The underlying kpse instance.
    pub fn kpse(&self) -> &slimtex_kpse::Kpse {
        &self.kpse
    }
}

impl FileResolver for KpseResolver {
    fn find(&self, name: &str, kind: FileKind) -> Option<PathBuf> {
        let fmt = match kind {
            FileKind::Tfm => slimtex_kpse::FileFormat::Tfm,
            FileKind::Tex => slimtex_kpse::FileFormat::Tex,
        };
        self.kpse.find_file(name, fmt)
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

/// All fonts of a document. Fonts are identified by [`FontId`].
#[derive(Clone, Debug, Default)]
pub struct FontStore {
    fonts: Vec<Font>,
}

impl FontStore {
    /// An empty store.
    pub fn new() -> FontStore {
        FontStore::default()
    }

    /// Adds an already loaded font, reusing an identical one.
    pub fn add(&mut self, font: Font) -> Result<FontId, LoadError> {
        if let Some(i) = self
            .fonts
            .iter()
            .position(|f| f.name == font.name && f.size == font.size)
        {
            return Ok(FontId(i as u16));
        }
        let id = u16::try_from(self.fonts.len()).map_err(|_| LoadError::TooManyFonts)?;
        self.fonts.push(font);
        Ok(FontId(id))
    }

    /// Loads TFM `name` at `size` through `resolver` (or reuses it).
    pub fn load(
        &mut self,
        resolver: &dyn FileResolver,
        name: &str,
        size: FontSize,
    ) -> Result<FontId, LoadError> {
        let file = format!("{name}.tfm");
        let path = resolver
            .find(&file, FileKind::Tfm)
            .ok_or_else(|| LoadError::NotFound(file.clone()))?;
        let data = resolver
            .read(&path)
            .map_err(|e| LoadError::Io(file.clone(), e))?;
        let font =
            Font::from_tfm(name, &data, size).map_err(|e| LoadError::Tfm(name.to_string(), e))?;
        self.add(font)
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
        &mut self.fonts[usize::from(id.0)]
    }

    /// All fonts with their ids.
    pub fn iter(&self) -> impl Iterator<Item = (FontId, &Font)> {
        self.fonts
            .iter()
            .enumerate()
            .map(|(i, f)| (FontId(i as u16), f))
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
