//! Where a byte of the text folio parses came from (SPEC §9.4 `SyncTeX`).
//!
//! Before parsing, the CLI rewrites the main file up to three times: `\input`/`\include`
//! splicing, the §5.8 package splice and the bibliography's `.bbl`. Each rewrite is a
//! [`Stage`]: runs of its output that are verbatim copies of its input (or of a file),
//! with generated text in between. An [`OriginMap`] chains the stages, so an offset in
//! the final text resolves to a file and a line, or to nothing for generated text.

use std::path::{Path, PathBuf};

/// Where a run of a stage's output was copied from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    /// Byte `start` of document file `file` ([`OriginMap::files`]).
    File { file: u32, start: u32 },
    /// Byte `start` of the previous stage's output.
    Prev { start: u32 },
    /// Generated text that stands for byte `at` of the previous stage's output as a
    /// whole (the `.bbl` for its `\bibliography`).
    PrevAt { at: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seg {
    out_start: u32,
    len: u32,
    src: Src,
}

/// One rewrite of the source: copied runs, sorted by output offset, with generated
/// text in the gaps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stage {
    segs: Vec<Seg>,
}

impl Stage {
    /// Output `[out_start, out_start + len)` is file `file` from byte `start` on.
    pub fn copy_file(&mut self, out_start: usize, len: usize, file: u32, start: usize) {
        self.push(
            out_start,
            len,
            Src::File {
                file,
                start: to_u32(start),
            },
        );
    }

    /// Output `[out_start, out_start + len)` is the previous stage's text from `start`.
    pub fn copy_prev(&mut self, out_start: usize, len: usize, start: usize) {
        self.push(
            out_start,
            len,
            Src::Prev {
                start: to_u32(start),
            },
        );
    }

    /// The stage of replacing `range` of a text of length `len` by `new_len` bytes of
    /// generated text (the `.bbl` splice). The new text resolves to the start of the
    /// text it replaces.
    pub fn replace(len: usize, range: std::ops::Range<usize>, new_len: usize) -> Stage {
        let mut s = Stage::default();
        s.copy_prev(0, range.start, 0);
        s.push(
            range.start,
            new_len,
            Src::PrevAt {
                at: to_u32(range.start),
            },
        );
        s.copy_prev(
            range.start + new_len,
            len.saturating_sub(range.end),
            range.end,
        );
        s
    }

    fn push(&mut self, out_start: usize, len: usize, src: Src) {
        if len == 0 {
            return;
        }
        let seg = Seg {
            out_start: to_u32(out_start),
            len: to_u32(len),
            src,
        };
        debug_assert!(self
            .segs
            .last()
            .is_none_or(|l| l.out_start + l.len <= seg.out_start));
        self.segs.push(seg);
    }

    fn lookup(&self, off: u32) -> Option<Src> {
        let i = self
            .segs
            .partition_point(|s| s.out_start <= off)
            .checked_sub(1)?;
        let s = self.segs[i];
        let d = off - s.out_start;
        (d < s.len).then_some(match s.src {
            Src::File { file, start } => Src::File {
                file,
                start: start + d,
            },
            Src::Prev { start } => Src::Prev { start: start + d },
            Src::PrevAt { at } => Src::Prev { start: at },
        })
    }
}

/// A document file named in an [`OriginMap`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginFile {
    /// The path as folio opened it.
    pub path: PathBuf,
    line_starts: Vec<u32>,
}

/// Chained [`Stage`]s from the final text back to the document files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginMap {
    files: Vec<OriginFile>,
    /// In application order: `stages[0]` reads the files.
    stages: Vec<Stage>,
}

impl OriginMap {
    /// Registers a document file with its text and returns its index.
    pub fn add_file(&mut self, path: &Path, text: &str) -> u32 {
        if let Some(i) = self.files.iter().position(|f| f.path == path) {
            return to_u32(i);
        }
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, b)| b == b'\n')
                .map(|(i, _)| to_u32(i + 1)),
        );
        self.files.push(OriginFile {
            path: path.to_path_buf(),
            line_starts,
        });
        to_u32(self.files.len() - 1)
    }

    /// Appends a rewrite of the current text.
    pub fn push_stage(&mut self, stage: Stage) {
        self.stages.push(stage);
    }

    /// The registered files, by index.
    pub fn files(&self) -> &[OriginFile] {
        &self.files
    }

    /// The file and 1-based line of byte `off` of the final text; `None` for generated
    /// text.
    pub fn resolve(&self, off: u32) -> Option<(u32, u32)> {
        let mut off = off;
        for stage in self.stages.iter().rev() {
            match stage.lookup(off)? {
                Src::Prev { start } | Src::PrevAt { at: start } => off = start,
                Src::File { file, start } => {
                    let f = self.files.get(file as usize)?;
                    let line = f.line_starts.partition_point(|&s| s <= start);
                    return Some((file, to_u32(line)));
                }
            }
        }
        None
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
        let mut m = OriginMap::default();
        let main = m.add_file(Path::new("main.tex"), "a\n\\input{b}\nc\n");
        let b = m.add_file(Path::new("b.tex"), "x\ny\n");
        // stage 1: "a\n" + "x\ny\n" + "\nc\n"
        let mut s1 = Stage::default();
        s1.copy_file(0, 2, main, 0);
        s1.copy_file(2, 4, b, 0);
        s1.copy_file(6, 3, main, 11);
        m.push_stage(s1);
        // stage 2: 5 generated bytes replace "y\n" (bytes 4..6)
        m.push_stage(Stage::replace(9, 4..6, 5));
        assert_eq!(m.resolve(0), Some((main, 1)));
        assert_eq!(m.resolve(2), Some((b, 1)));
        assert_eq!(m.resolve(5), Some((b, 2)), "the replacement stands for `y`");
        assert_eq!(m.resolve(10), Some((main, 3)), "after the replacement");
        assert_eq!(m.resolve(99), None);
    }
}
