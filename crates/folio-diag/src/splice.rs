//! Segment tables for spliced sources (MAINTAINABILITY A2, SPEC §10).
//!
//! folio splices `\input` files, package files (§5.8) and the `.bbl` (§7.1) into the main
//! file's text before parsing, so every span points into that one spliced text. A
//! [`SpliceMap`] records, for each byte range of a splice's output, where it came from:
//! its input text (the *parent*) or one of the files it inserted. Maps of successive
//! splices [`compose`](SpliceMap::compose); [`SpliceMap::install`] registers the original
//! files in a [`SourceMap`], whose [`SourceMap::origin`] then maps a span back to the file
//! and line the text was written in. The renderer applies it to every label.

use crate::{FileId, SourceMap, Span};

/// Where one range of a splice's output came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The splice's input text, at this offset.
    Parent(u32),
    /// The inserted file `files[index]` of the map, at this offset.
    File(u32, u32),
}

/// One range `[start, end)` of a splice's output. A *point* segment is text the splice
/// wrote itself (a rewritten `\usepackage`, a region marker): all of it maps to the one
/// origin offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Start offset in the output.
    pub start: u32,
    /// End offset in the output.
    pub end: u32,
    /// Where `start` came from.
    pub origin: Origin,
    /// Synthetic text: every offset maps to `origin`.
    pub point: bool,
}

/// The segment table of one splice (or of several composed): sorted, non-overlapping
/// segments covering the output, and the inserted files (display name, text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpliceMap {
    /// The segments, by output offset.
    pub segments: Vec<Segment>,
    /// The inserted files: name (as shown in diagnostics) and text.
    pub files: Vec<(String, String)>,
}

impl SpliceMap {
    /// The identity map of a text of `len` bytes copied unchanged.
    #[must_use]
    pub fn identity(len: usize) -> Self {
        let mut m = SpliceMap::default();
        m.copy(0, len, 0);
        m
    }

    /// Output `[start, start + len)` is a copy of the parent at `from`.
    pub fn copy(&mut self, start: usize, len: usize, from: usize) {
        self.push(start, len, Origin::Parent(from as u32), false);
    }

    /// Output `[start, start + len)` was written by the splice at parent offset `at`.
    pub fn synthetic(&mut self, start: usize, len: usize, at: usize) {
        self.push(start, len, Origin::Parent(at as u32), true);
    }

    /// Output from `start` on is the output of a nested splice of the inserted file `file`
    /// (an index of [`SpliceMap::files`], already added): its parent offsets refer to that
    /// file, its own inserted files are appended.
    pub fn nested(&mut self, start: usize, file: u32, inner: SpliceMap) {
        let base = self.files.len() as u32;
        self.files.extend(inner.files);
        for s in inner.segments {
            let origin = match s.origin {
                Origin::Parent(o) => Origin::File(file, o),
                Origin::File(f, o) => Origin::File(base + f, o),
            };
            self.push(
                start + s.start as usize,
                (s.end - s.start) as usize,
                origin,
                s.point,
            );
        }
    }

    /// Adds an inserted file; returns its index.
    pub fn add_file(&mut self, name: impl Into<String>, text: impl Into<String>) -> u32 {
        self.files.push((name.into(), text.into()));
        (self.files.len() - 1) as u32
    }

    fn push(&mut self, start: usize, len: usize, origin: Origin, point: bool) {
        if len == 0 {
            return;
        }
        let (start, end) = (start as u32, (start + len) as u32);
        if let Some(last) = self.segments.last_mut() {
            // merge a copy that continues the previous one
            let contiguous = match (last.origin, origin) {
                (Origin::Parent(a), Origin::Parent(b)) => a + (last.end - last.start) == b,
                (Origin::File(f, a), Origin::File(g, b)) => {
                    f == g && a + (last.end - last.start) == b
                }
                _ => false,
            };
            if last.end == start && !last.point && !point && contiguous {
                last.end = end;
                return;
            }
        }
        self.segments.push(Segment {
            start,
            end,
            origin,
            point,
        });
    }

    fn find(&self, off: u32) -> Option<&Segment> {
        let i = self.segments.partition_point(|s| s.end <= off);
        self.segments.get(i).filter(|s| s.start <= off)
    }

    /// `self` applied after `inner`: `self`'s parent is `inner`'s output. The result maps
    /// `self`'s output to `inner`'s parent and both maps' files (`inner`'s first).
    #[must_use]
    pub fn compose(&self, inner: &SpliceMap) -> SpliceMap {
        let mut out = SpliceMap {
            segments: Vec::new(),
            files: inner.files.clone(),
        };
        let shift = inner.files.len() as u32;
        out.files.extend(self.files.iter().cloned());
        for s in &self.segments {
            let (start, len) = (s.start as usize, (s.end - s.start) as usize);
            match s.origin {
                Origin::File(f, o) => out.push(start, len, Origin::File(shift + f, o), s.point),
                Origin::Parent(o) if s.point => {
                    let origin = inner.map_offset(o).unwrap_or(Origin::Parent(o));
                    out.push(start, len, origin, true);
                }
                Origin::Parent(o) => {
                    // split along `inner`'s segments
                    let mut pos = o;
                    let end = o + len as u32;
                    while pos < end {
                        let Some(is) = inner.find(pos) else {
                            out.push(
                                start + (pos - o) as usize,
                                (end - pos) as usize,
                                Origin::Parent(pos),
                                false,
                            );
                            break;
                        };
                        let stop = is.end.min(end);
                        let origin = if is.point {
                            is.origin
                        } else {
                            shift_origin(is.origin, pos - is.start)
                        };
                        out.push(
                            start + (pos - o) as usize,
                            (stop - pos) as usize,
                            origin,
                            is.point,
                        );
                        pos = stop;
                    }
                }
            }
        }
        out
    }

    /// Where output offset `off` came from.
    pub fn map_offset(&self, off: u32) -> Option<Origin> {
        let s = self.find(off)?;
        Some(if s.point {
            s.origin
        } else {
            shift_origin(s.origin, off - s.start)
        })
    }

    /// Registers the parent text (`parent`: name and text) and the inserted files in
    /// `sources` and attaches the segments to the spliced file `spliced`, so that
    /// [`SourceMap::origin`] maps its spans back. Nothing happens for an empty map.
    pub fn install(&self, sources: &mut SourceMap, spliced: FileId, parent: (&str, &str)) {
        if self.segments.is_empty() {
            return;
        }
        let Ok(p) = sources.add_file(parent.0, parent.1) else {
            return;
        };
        let mut ids = Vec::with_capacity(self.files.len());
        for (name, text) in &self.files {
            ids.push(sources.add_file(name.clone(), text.clone()).ok());
        }
        let segs: Vec<(u32, u32, FileId, u32, bool)> = self
            .segments
            .iter()
            .filter_map(|s| {
                let (file, off) = match s.origin {
                    Origin::Parent(o) => (p, o),
                    Origin::File(f, o) => ((*ids.get(f as usize)?)?, o),
                };
                Some((s.start, s.end, file, off, s.point))
            })
            .collect();
        sources.set_segments(spliced, segs);
    }
}

fn shift_origin(o: Origin, by: u32) -> Origin {
    match o {
        Origin::Parent(a) => Origin::Parent(a + by),
        Origin::File(f, a) => Origin::File(f, a + by),
    }
}

impl SourceMap {
    /// The span in the file the text was written in (see [`SpliceMap`]); `span` itself
    /// if its file has no segment table or no segment covers it.
    pub fn origin(&self, span: Span) -> Span {
        let Some(f) = self.get(span.file) else {
            return span;
        };
        let segs = f.segments();
        if segs.is_empty() {
            return span;
        }
        let i = segs.partition_point(|s| s.1 <= span.start);
        let Some(&(start, end, file, off, point)) = segs.get(i).filter(|s| s.0 <= span.start)
        else {
            return span;
        };
        if point {
            return Span::empty(file, off);
        }
        let a = off + (span.start - start);
        let b = off + (span.end.min(end).max(span.start) - start);
        Span::new(file, a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s10_spans_map_back_through_composed_splices() {
        // main "ab\input{x}cd" -> "ab" + X + "cd"; then a package marker is inserted
        let main = "ab\\input{x}cd";
        let x = "XYZ";
        let mut m1 = SpliceMap::default();
        m1.copy(0, 2, 0);
        let fx = m1.add_file("x.tex", x);
        m1.nested(2, fx, SpliceMap::identity(3));
        m1.copy(5, 2, 11);
        let t1 = "abXYZcd";
        // second splice: insert "[P]" (synthetic) at offset 3 of t1
        let mut m2 = SpliceMap::default();
        m2.copy(0, 3, 0);
        m2.synthetic(3, 3, 3);
        m2.copy(6, 4, 3);
        let t2 = "abX[P]YZcd";
        let m = m2.compose(&m1);
        let mut sm = SourceMap::new();
        let f = sm.add_file("main.tex", t2).expect("small");
        m.install(&mut sm, f, ("main.tex", main));
        let o = |a: u32, b: u32| {
            let s = sm.origin(Span::new(f, a, b));
            (sm.file(s.file).name().to_owned(), sm.slice(s).to_owned())
        };
        assert_eq!(o(0, 2), ("main.tex".into(), "ab".into()));
        assert_eq!(o(6, 8), ("x.tex".into(), "YZ".into()));
        assert_eq!(o(8, 10), ("main.tex".into(), "cd".into()));
        assert_eq!(o(2, 3), ("x.tex".into(), "X".into()));
        assert_eq!(&t1[2..5], x);
    }
}
