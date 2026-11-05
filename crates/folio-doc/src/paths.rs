//! Where the document's own files are looked up (SPEC §5.8 "Document files").
//!
//! A relative name in `\input`, `\include`, `\usepackage` (a local `.sty`), `\bibliography`,
//! `\bibliographystyle`, `\includegraphics` and `\IfFileExists` is tried in each search
//! directory in order. The CLI searches the *project root* (the working directory, as
//! pdflatex and Overleaf do) first and then the main file's directory, so that a main
//! file in a subfolder can use both root-relative paths and files next to it.

use std::path::{Path, PathBuf};

/// An ordered, duplicate-free list of directories. The default is the working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDirs {
    dirs: Vec<PathBuf>,
}

impl Default for SearchDirs {
    fn default() -> Self {
        Self::single(".")
    }
}

impl SearchDirs {
    /// The directories in `dirs`, in order, without repeats (an empty path is `.`).
    /// An empty list is the working directory.
    pub fn new(dirs: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        for d in dirs {
            let d = if d.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                d
            };
            let key = std::fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
            if !seen.contains(&key) {
                seen.push(key);
                out.push(d);
            }
        }
        if out.is_empty() {
            return Self::default();
        }
        Self { dirs: out }
    }

    /// Just `dir`.
    pub fn single(dir: impl Into<PathBuf>) -> Self {
        Self::new([dir.into()])
    }

    /// The CLI's search path for `main`: the working directory (project root), then
    /// the directory of `main`.
    pub fn for_main_file(main: &Path) -> Self {
        let parent = main.parent().map(Path::to_path_buf).unwrap_or_default();
        Self::new([PathBuf::from("."), parent])
    }

    /// The directories, in search order.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// The first existing file among `names`, trying every name in a directory before
    /// moving on to the next directory.
    pub fn find<S: AsRef<Path>>(&self, names: &[S]) -> Option<PathBuf> {
        self.dirs
            .iter()
            .flat_map(|d| names.iter().map(move |n| d.join(n)))
            .find(|p| p.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_first_then_main_dir() {
        let t = tempdir();
        std::fs::create_dir_all(t.join("sub")).expect("tmp file");
        std::fs::write(t.join("a.tex"), "root").expect("tmp file");
        std::fs::write(t.join("sub/a.tex"), "sub").expect("tmp file");
        std::fs::write(t.join("sub/only.tex"), "").expect("tmp file");
        let d = SearchDirs::new([t.clone(), t.join("sub")]);
        assert_eq!(d.find(&["a.tex"]), Some(t.join("a.tex")));
        assert_eq!(d.find(&["only", "only.tex"]), Some(t.join("sub/only.tex")));
        assert_eq!(d.find(&["missing.tex"]), None);
    }

    #[test]
    fn duplicates_and_empty_paths_collapse() {
        assert_eq!(
            SearchDirs::for_main_file(Path::new("main.tex")).dirs(),
            [PathBuf::from(".")]
        );
        assert_eq!(
            SearchDirs::for_main_file(Path::new("paper/main.tex")).dirs(),
            [PathBuf::from("."), PathBuf::from("paper")]
        );
        assert_eq!(SearchDirs::new([]), SearchDirs::default());
    }

    fn tempdir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("folio-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("tmp file");
        p
    }
}
