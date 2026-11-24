//! Where a byte of the text folio parses came from, as a document file and line (SPEC
//! §9.4 `SyncTeX`).
//!
//! Before parsing, the CLI rewrites the main file up to three times: the §5.8 document
//! file splice (`\input`, `\include`, ..., [`crate::inline_inputs_mapped`]), the §5.8
//! package splice and the §7.1 `.bbl`. Each rewrite has a [`SpliceMap`] from its output
//! to its input. An [`OriginMap`] chains them: an offset in the parsed text resolves
//! through the later stages to the spliced text, and through the first stage to the
//! main file or one of the document files it spliced. Package text resolves to nothing;
//! the `.bbl` to its `\bibliography`.

use folio_diag::{Origin, SpliceMap};
use std::path::{Path, PathBuf};

/// A document file named in an [`OriginMap`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginFile {
    /// The path as folio opened it.
    pub path: PathBuf,
    line_starts: Vec<u32>,
}

impl OriginFile {
    fn new(path: PathBuf, text: &str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, b)| b == b'\n')
                .map(|(i, _)| to_u32(i + 1)),
        );
        OriginFile { path, line_starts }
    }

    /// The 1-based line of byte `off`.
    fn line(&self, off: u32) -> u32 {
        to_u32(self.line_starts.partition_point(|&s| s <= off))
    }
}

/// A rewrite after the document file splice.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stage {
    map: SpliceMap,
    /// The input offset the files this stage inserted stand for (the `.bbl`'s
    /// `\bibliography`); `None`: they resolve to nothing (package text).
    inserted_at: Option<u32>,
}

/// Chained splice maps from the parsed text back to the document files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginMap {
    /// The main file, then the spliced document files, each once.
    files: Vec<OriginFile>,
    /// The document file splice: its parent is the main file, its inserted files are
    /// `files[file_ix[f]]`.
    input: SpliceMap,
    file_ix: Vec<u32>,
    /// The later rewrites, in application order.
    stages: Vec<Stage>,
}

impl OriginMap {
    /// The map of the main file `main` (text `text`) after the document file splice
    /// `input` ([`crate::inline_inputs_mapped`]; an empty map is the identity). The names
    /// of `input`'s files are the paths they were read from.
    pub fn new(main: &Path, text: &str, input: SpliceMap) -> Self {
        let mut files = vec![OriginFile::new(main.to_path_buf(), text)];
        let mut file_ix = Vec::with_capacity(input.files.len());
        for (name, text) in &input.files {
            let path = PathBuf::from(name);
            let i = files
                .iter()
                .position(|f| f.path == path)
                .unwrap_or_else(|| {
                    files.push(OriginFile::new(path, text));
                    files.len() - 1
                });
            file_ix.push(to_u32(i));
        }
        OriginMap {
            files,
            input,
            file_ix,
            stages: Vec::new(),
        }
    }

    /// Appends a rewrite of the current text with its map (an empty map is the
    /// identity). The text of the files it inserts resolves to its input offset
    /// `inserted_at`, or to nothing.
    pub fn push_stage(&mut self, map: SpliceMap, inserted_at: Option<usize>) {
        self.stages.push(Stage {
            map,
            inserted_at: inserted_at.map(to_u32),
        });
    }

    /// The document files, by index: the main file first.
    pub fn files(&self) -> &[OriginFile] {
        &self.files
    }

    /// The file index and 1-based line of byte `off` of the parsed text; `None` for
    /// text no document file holds.
    pub fn resolve(&self, off: u32) -> Option<(u32, u32)> {
        let mut off = off;
        for st in self.stages.iter().rev() {
            off = match through(&st.map, off)? {
                Origin::Parent(o) => o,
                Origin::File(..) => st.inserted_at?,
            };
        }
        let (file, off) = match through(&self.input, off)? {
            Origin::Parent(o) => (0, o),
            Origin::File(f, o) => (*self.file_ix.get(f as usize)?, o),
        };
        let f = self.files.get(file as usize)?;
        Some((file, f.line(off)))
    }
}

/// `map` at `off`; an empty map is the identity.
fn through(map: &SpliceMap, off: u32) -> Option<Origin> {
    if map.segments.is_empty() {
        Some(Origin::Parent(off))
    } else {
        map.map_offset(off)
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s9_4_chained_stages_resolve_to_file_lines() {
        let main = "a\n\\input{b}\nc\n";
        // stage 1 (inputs): "a\n" + "x\ny\n" + "\nc\n"
        let mut input = SpliceMap::default();
        input.copy(0, 2, 0);
        let b = input.add_file("./b.tex", "x\ny\n");
        input.nested(2, b, SpliceMap::identity(4));
        input.copy(6, 3, 11);
        let mut m = OriginMap::new(Path::new("main.tex"), main, input);
        // stage 2 (packages): 3 generated bytes of a package before byte 2
        let mut pkg = SpliceMap::default();
        pkg.copy(0, 2, 0);
        let p = pkg.add_file("x.sty", "PKG");
        pkg.nested(2, p, SpliceMap::identity(3));
        pkg.copy(5, 7, 2);
        m.push_stage(pkg, None);
        // stage 3 (.bbl): 5 bytes replace "y\n" (bytes 7..9 of stage 2's output)
        let mut bbl = SpliceMap::default();
        bbl.copy(0, 7, 0);
        let f = bbl.add_file("main.bbl", "BBBBB");
        bbl.nested(7, f, SpliceMap::identity(5));
        bbl.copy(12, 3, 9);
        m.push_stage(bbl, Some(7));
        assert_eq!(m.files().len(), 2);
        assert_eq!(m.resolve(0), Some((0, 1)));
        assert_eq!(m.resolve(3), None, "package text");
        assert_eq!(m.resolve(5), Some((1, 1)), "`x` of b.tex");
        assert_eq!(m.resolve(8), Some((1, 2)), "the .bbl stands for `y`");
        assert_eq!(m.resolve(13), Some((0, 3)), "after the replacement");
        assert_eq!(m.resolve(99), None);
    }

    #[test]
    fn s9_4_empty_maps_are_the_identity() {
        let m = OriginMap::new(Path::new("main.tex"), "a\nb\n", SpliceMap::default());
        assert_eq!(m.resolve(2), Some((0, 2)));
    }
}
