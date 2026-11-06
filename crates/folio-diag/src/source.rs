//! Source files, file ids, byte spans and line/column lookup (SPEC §2.6).

use std::fmt;

/// Identifies one file inside a [`SourceMap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// A half-open byte range `[start, end)` inside one source file (SPEC §2.6).
///
/// Offsets are `u32`: files larger than 4 GiB are rejected when they are added to the
/// [`SourceMap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    /// The file this span points into.
    pub file: FileId,
    /// Byte offset of the first byte.
    pub start: u32,
    /// Byte offset one past the last byte.
    pub end: u32,
}

impl Span {
    /// Creates a span. If `end < start` the span is normalised to be empty at `start`.
    pub fn new(file: FileId, start: u32, end: u32) -> Self {
        Span {
            file,
            start,
            end: end.max(start),
        }
    }

    /// An empty span at `offset`.
    pub fn empty(file: FileId, offset: u32) -> Self {
        Span {
            file,
            start: offset,
            end: offset,
        }
    }

    /// Length in bytes.
    pub fn len(self) -> u32 {
        self.end - self.start
    }

    /// `true` if the span covers no bytes.
    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// The smallest span covering both `self` and `other`. If the spans are in
    /// different files, `self` is returned unchanged.
    #[must_use]
    pub fn to(self, other: Span) -> Span {
        if self.file != other.file {
            return self;
        }
        Span {
            file: self.file,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// The byte range as `usize`s, for slicing.
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}..{}", self.file.0, self.start, self.end)
    }
}

/// A 1-based line and column. Columns count Unicode scalar values, not bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineCol {
    /// 1-based line number.
    pub line: u32,
    /// 1-based column, in characters.
    pub col: u32,
}

/// One loaded source file: its name, text, and an index of line starts.
#[derive(Clone, Debug)]
pub struct SourceFile {
    name: String,
    text: String,
    line_starts: Vec<u32>,
    /// Segment table of a spliced file (`crate::SpliceMap::install`): output range,
    /// origin file and offset, point flag; sorted by start.
    segments: Vec<(u32, u32, FileId, u32, bool)>,
}

impl SourceFile {
    fn new(name: String, text: String) -> Self {
        let mut line_starts = vec![0u32];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push((i + 1) as u32);
            }
        }
        SourceFile {
            name,
            text,
            line_starts,
            segments: Vec::new(),
        }
    }

    /// The segment table (empty unless the file is a splice of others).
    pub fn segments(&self) -> &[(u32, u32, FileId, u32, bool)] {
        &self.segments
    }

    /// The name the file was registered under (usually its path).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The full text of the file.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The file extension, lower-cased, without the dot (`"sty"`, `"tex"`, ...).
    pub fn extension(&self) -> Option<String> {
        let base = self.name.rsplit(['/', '\\']).next().unwrap_or(&self.name);
        base.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
    }

    /// Number of lines (a trailing newline starts a final, empty line).
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// 0-based line index containing byte `offset` (clamped to the file).
    pub fn line_index(&self, offset: u32) -> usize {
        let offset = offset.min(self.text.len() as u32);
        match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The text of 0-based line `idx`, without its line terminator.
    pub fn line_text(&self, idx: usize) -> &str {
        let Some(&start) = self.line_starts.get(idx) else {
            return "";
        };
        let end = self
            .line_starts
            .get(idx + 1)
            .map_or(self.text.len(), |&e| e as usize);
        let line = &self.text[start as usize..end];
        line.trim_end_matches(['\n', '\r'])
    }

    /// Byte offset where 0-based line `idx` starts.
    pub fn line_start(&self, idx: usize) -> u32 {
        self.line_starts
            .get(idx)
            .copied()
            .unwrap_or(self.text.len() as u32)
    }

    /// 1-based line/column of byte `offset`. Offsets inside a multi-byte character are
    /// rounded down to the character start; offsets past the end are clamped.
    pub fn line_col(&self, offset: u32) -> LineCol {
        let idx = self.line_index(offset);
        let start = self.line_start(idx) as usize;
        let mut off = (offset as usize).min(self.text.len());
        while off > start && !self.text.is_char_boundary(off) {
            off -= 1;
        }
        let col = self.text[start..off].chars().count() as u32 + 1;
        LineCol {
            line: idx as u32 + 1,
            col,
        }
    }
}

/// Error returned by [`SourceMap::add_file`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddFileError {
    /// The file is larger than `u32::MAX` bytes.
    TooLarge {
        /// Size of the rejected file in bytes.
        len: usize,
    },
}

impl fmt::Display for AddFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddFileError::TooLarge { len } => {
                write!(f, "file of {len} bytes exceeds the 4 GiB limit")
            }
        }
    }
}

impl std::error::Error for AddFileError {}

/// Owns every source file of a compilation and hands out [`FileId`]s.
#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    /// An empty source map.
    pub fn new() -> Self {
        SourceMap::default()
    }

    /// Registers a file and returns its id.
    pub fn add_file(
        &mut self,
        name: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<FileId, AddFileError> {
        let text = text.into();
        if u32::try_from(text.len()).is_err() {
            return Err(AddFileError::TooLarge { len: text.len() });
        }
        let id = FileId(self.files.len() as u32);
        self.files.push(SourceFile::new(name.into(), text));
        Ok(id)
    }

    /// Attaches a segment table to `id` (see `crate::SpliceMap::install`).
    pub fn set_segments(&mut self, id: FileId, mut segs: Vec<(u32, u32, FileId, u32, bool)>) {
        segs.sort_by_key(|s| s.0);
        if let Some(f) = self.files.get_mut(id.0 as usize) {
            f.segments = segs;
        }
    }

    /// The file with the given id, if it exists.
    pub fn get(&self, id: FileId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }

    /// The file with the given id.
    ///
    /// # Panics
    /// Panics if `id` was not produced by this map (a programming error, not user input).
    pub fn file(&self, id: FileId) -> &SourceFile {
        &self.files[id.0 as usize]
    }

    /// The source text covered by `span` (empty if the span is out of bounds or not on
    /// character boundaries).
    pub fn slice(&self, span: Span) -> &str {
        self.get(span.file)
            .and_then(|f| f.text.get(span.range()))
            .unwrap_or("")
    }

    /// Number of registered files.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// `true` if no file has been registered.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Iterates over `(id, file)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (FileId, &SourceFile)> {
        self.files
            .iter()
            .enumerate()
            .map(|(i, f)| (FileId(i as u32), f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_lookup() {
        let mut sm = SourceMap::new();
        let id = sm.add_file("a.tex", "ab\ncé\n\nx").expect("small file");
        let f = sm.file(id);
        assert_eq!(f.line_col(0), LineCol { line: 1, col: 1 });
        assert_eq!(f.line_col(2), LineCol { line: 1, col: 3 });
        assert_eq!(f.line_col(3), LineCol { line: 2, col: 1 });
        // 'é' is two bytes; offset 6 is after it.
        assert_eq!(f.line_col(6), LineCol { line: 2, col: 3 });
        // inside the multi-byte char rounds down
        assert_eq!(f.line_col(5), LineCol { line: 2, col: 2 });
        assert_eq!(f.line_col(7), LineCol { line: 3, col: 1 });
        assert_eq!(f.line_col(8), LineCol { line: 4, col: 1 });
        assert_eq!(f.line_col(999), LineCol { line: 4, col: 2 });
        assert_eq!(f.line_text(1), "cé");
        assert_eq!(f.line_count(), 4);
    }

    #[test]
    fn extension_and_slice() {
        let mut sm = SourceMap::new();
        let id = sm.add_file("dir.x/pkg.STY", "hello").expect("small file");
        assert_eq!(sm.file(id).extension().as_deref(), Some("sty"));
        assert_eq!(sm.slice(Span::new(id, 1, 3)), "el");
        assert_eq!(sm.slice(Span::new(id, 1, 30)), "");
    }

    #[test]
    fn span_join() {
        let f = FileId(0);
        assert_eq!(
            Span::new(f, 5, 7).to(Span::new(f, 1, 3)),
            Span::new(f, 1, 7)
        );
        assert_eq!(Span::new(f, 5, 2), Span::new(f, 5, 5));
    }
}
