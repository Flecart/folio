//! `tests/corpus-sets/<set>.toml`: one corpus set, one `[[doc]]` table per document
//! (`[[paper]]` is accepted as a synonym; the arXiv set uses it).
//!
//! ```toml
//! [[doc]]
//! id = "hott-book"                  # unique in the set; the cache key
//! source = "git"                    # arxiv | git | tarball
//! url = "https://github.com/HoTT/book"
//! rev = "578b85cc8d586b1677ec4335148adeb443057d24"   # git: full commit
//! # sha256 = "…"                    # tarball: the archive's hash (verified)
//! # version = 3                     # arxiv: the pinned e-print version
//! subdir = "doc/latex/memoir"       # optional: the document root inside the tree
//! main = "main.tex"                 # relative to the root (detected when absent)
//! engine = "pdflatex"               # the engine the document needs
//! licence = "CC-BY-SA-3.0"          # SPDX-ish, verified from the source
//! licence_source = "README.md"
//! class = "book"
//! tags = ["makeidx", "twoside"]
//! ```
//!
//! Only a TOML subset is read (that is all the manifest uses): `[[paper]]` headers,
//! `key = value` with a basic string (`"…"`, with `\"` and `\\` escapes), an integer,
//! a boolean or a one-line array of strings, and `#` comments.

use std::collections::BTreeMap;

use crate::util::Result;

/// Where a document's source comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// An arXiv e-print, `https://arxiv.org/e-print/<id>v<version>`.
    Arxiv { version: u32 },
    /// A git repository, cloned shallowly at the pinned commit `rev` (a full SHA-1).
    Git { url: String, rev: String },
    /// An archive (`.tar.gz`, `.tar.xz`, `.tar.bz2`, `.tar`, `.zip`) checked against `sha256`.
    Tarball { url: String, sha256: String },
}

impl Source {
    pub fn kind(&self) -> &'static str {
        match self {
            Source::Arxiv { .. } => "arxiv",
            Source::Git { .. } => "git",
            Source::Tarball { .. } => "tarball",
        }
    }

    /// The pinned revision as written in the report: `v3`, a short commit, a short hash.
    pub fn pin(&self) -> String {
        match self {
            Source::Arxiv { version } => format!("v{version}"),
            Source::Git { rev, .. } => rev.chars().take(12).collect(),
            Source::Tarball { sha256, .. } => format!("sha256:{}", &sha256[..12.min(sha256.len())]),
        }
    }
}

/// One document of a corpus set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paper {
    /// The set the document belongs to (`arxiv`, `books`, `beamer`).
    pub set: String,
    /// Identifier, unique in the set: the arXiv id without version (`2601.21092`), or a
    /// short slug (`hott-book`).
    pub id: String,
    pub source: Source,
    /// Sub-directory of the fetched tree that is the document's root (git, tarball).
    pub subdir: Option<String>,
    /// SPDX-style licence (`CC-BY-4.0`, `LPPL-1.3c`, `GPL-2.0-or-later`), verified
    /// against the source itself.
    pub licence: String,
    /// Where the licence was verified (`LICENSE.md`, `README`, TeX Live catalogue).
    pub licence_source: Option<String>,
    /// The engine the document requires (`pdflatex`, `xelatex`, `lualatex`); anything
    /// but pdflatex is skipped with that reason. Detected when absent.
    pub engine: Option<String>,
    /// Primary category (arXiv: `cs.LG`; others: `book`, `talk`, …).
    pub category: String,
    /// All categories of the listing.
    pub categories: Vec<String>,
    /// Venue or style family (arXiv comments), or the document's title.
    pub venue: Option<String>,
    /// Main file, relative to the document root; detected when absent.
    pub main: Option<String>,
    /// Expected document class (checked by `fetch`).
    pub class: Option<String>,
    /// Expected column count (1 or 2).
    pub columns: Option<u32>,
    /// Packages/features of interest the document exercises (`tikz`, `biblatex`, …).
    pub tags: Vec<String>,
    /// Extra `TEXINPUTS` entries, relative to the document root (`sty//`), for both
    /// engines and the index/bibliography tools.
    pub texinputs: Vec<String>,
    /// Files the source's build system would generate, written before the builds:
    /// `path=content` (content is written with a final newline), or `path` for an
    /// empty file. Paths are relative to the root.
    pub files: Vec<String>,
    /// TeX code put before the main file: both engines then compile a wrapper
    /// `<stem>-folio-wrap.tex` holding `<wrap>\input{<main>}` (e.g.
    /// `\PassOptionsToClass{handout}{beamer}` for a handout build).
    pub wrap: Option<String>,
    /// A reason to skip the document (e.g. it needs xelatex), set after inspection.
    pub skip: Option<String>,
}

impl Paper {
    /// The cache key: `<id>v<version>` for arXiv (the e-print name), else the id.
    pub fn key(&self) -> String {
        match &self.source {
            Source::Arxiv { version } => format!("{}v{version}", self.id),
            _ => self.id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
}

fn parse_string(s: &str) -> Result<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    if chars.next().map(|c| c.1) != Some('"') {
        return Err(format!("expected a string at `{s}`"));
    }
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &s[i + 1..])),
            '\\' => match chars.next().map(|c| c.1) {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                other => return Err(format!("unsupported escape `\\{other:?}`")),
            },
            c => out.push(c),
        }
    }
    Err("unterminated string".into())
}

/// Strip a trailing `# comment` (outside strings) and whitespace.
fn strip_comment(rest: &str) -> Result<&str> {
    let t = rest.trim_start();
    if t.is_empty() || t.starts_with('#') {
        Ok("")
    } else {
        Err(format!("trailing characters `{t}`"))
    }
}

fn parse_value(s: &str) -> Result<Val> {
    let s = s.trim();
    if s.starts_with('"') {
        let (v, rest) = parse_string(s)?;
        strip_comment(rest)?;
        return Ok(Val::Str(v));
    }
    if let Some(mut rest) = s.strip_prefix('[') {
        let mut items = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix(']') {
                strip_comment(r)?;
                return Ok(Val::List(items));
            }
            let (v, r) = parse_string(rest)?;
            items.push(v);
            rest = r.trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest);
        }
    }
    let word = s.split('#').next().unwrap_or("").trim();
    match word {
        "true" => Ok(Val::Bool(true)),
        "false" => Ok(Val::Bool(false)),
        w => w
            .parse()
            .map(Val::Int)
            .map_err(|_| format!("bad value `{w}`")),
    }
}

/// Parse the manifest text.
pub fn parse(set: &str, text: &str) -> Result<Vec<Paper>> {
    let mut tables: Vec<BTreeMap<String, Val>> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let l = line.trim();
        let err = |e: String| format!("{set}.toml:{}: {e}", n + 1);
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l.starts_with("[[") {
            if !matches!(
                l.split('#').next().map(str::trim),
                Some("[[paper]]" | "[[doc]]")
            ) {
                return Err(err(format!("unknown table `{l}`")));
            }
            tables.push(BTreeMap::new());
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            return Err(err(format!("expected `key = value`, got `{l}`")));
        };
        let Some(t) = tables.last_mut() else {
            return Err(err("key outside a [[doc]] table".into()));
        };
        t.insert(k.trim().to_string(), parse_value(v).map_err(err)?);
    }
    let mut out = Vec::new();
    for (i, t) in tables.into_iter().enumerate() {
        let s = |k: &str| match t.get(k) {
            Some(Val::Str(s)) => Some(s.clone()),
            _ => None,
        };
        let list = |k: &str| match t.get(k) {
            Some(Val::List(v)) => v.clone(),
            _ => Vec::new(),
        };
        let int = |k: &str| match t.get(k) {
            Some(Val::Int(v)) => u32::try_from(*v).ok(),
            _ => None,
        };
        let id = s("id").ok_or_else(|| format!("doc #{}: missing id", i + 1))?;
        let need = |k: &str| s(k).ok_or_else(|| format!("doc {id}: missing `{k}`"));
        let kind = s("source").unwrap_or_else(|| {
            if t.contains_key("version") || set == "arxiv" {
                "arxiv".into()
            } else {
                String::new()
            }
        });
        let source = match kind.as_str() {
            "arxiv" => Source::Arxiv {
                version: int("version").ok_or_else(|| format!("doc {id}: missing version"))?,
            },
            "git" => {
                let rev = need("rev")?;
                if rev.len() != 40 || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("doc {id}: `rev` must be a full 40-hex commit"));
                }
                Source::Git {
                    url: need("url")?,
                    rev,
                }
            }
            "tarball" => {
                let sha256 = need("sha256")?.to_ascii_lowercase();
                if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("doc {id}: `sha256` must be 64 hex digits"));
                }
                Source::Tarball {
                    url: need("url")?,
                    sha256,
                }
            }
            "" => return Err(format!("doc {id}: missing `source` (arxiv, git, tarball)")),
            o => return Err(format!("doc {id}: unknown source `{o}`")),
        };
        if !matches!(source, Source::Arxiv { .. }) && s("licence").is_none() {
            return Err(format!("doc {id}: missing `licence`"));
        }
        let p = Paper {
            set: set.to_string(),
            id,
            source,
            subdir: s("subdir"),
            licence: s("licence").unwrap_or_default(),
            licence_source: s("licence_source"),
            engine: s("engine"),
            category: s("category").unwrap_or_default(),
            categories: list("categories"),
            venue: s("venue").or_else(|| s("title")),
            main: s("main"),
            class: s("class"),
            columns: int("columns"),
            tags: list("tags"),
            texinputs: list("texinputs"),
            files: list("files"),
            wrap: s("wrap"),
            skip: s("skip"),
        };
        let file_paths: Vec<String> = p
            .files
            .iter()
            .map(|f| f.split_once('=').map_or(f.as_str(), |x| x.0).to_string())
            .collect();
        for rel in p
            .texinputs
            .iter()
            .chain(&file_paths)
            .chain(p.subdir.iter())
            .chain(p.main.iter())
        {
            if rel.starts_with('/') || rel.split('/').any(|c| c == "..") {
                return Err(format!(
                    "doc {}: path `{rel}` must stay inside the source",
                    p.id
                ));
            }
        }
        if out.iter().any(|q: &Paper| q.id == p.id) {
            return Err(format!("doc {} listed twice", p.id));
        }
        out.push(p);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_subset() {
        let m = parse(
            "arxiv",
            r#"
# corpus
[[paper]]
id = "2601.21092"   # a comment
version = 4
licence = "CC-BY-4.0"
categories = ["cs.LG", "stat.ML"]
tags = []
venue = "NeurIPS \"26\""

[[paper]]
id = "2602.1"
version = 1
skip = "needs xelatex (fontspec)"
"#,
        )
        .expect("parse");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].key(), "2601.21092v4");
        assert_eq!(m[0].categories, ["cs.LG", "stat.ML"]);
        assert_eq!(m[0].venue.as_deref(), Some("NeurIPS \"26\""));
        assert!(m[0].tags.is_empty());
        assert_eq!(m[1].skip.as_deref(), Some("needs xelatex (fontspec)"));
        assert!(parse("arxiv", "[[paper]]\nid = \"x\"\n").is_err());
        assert!(parse(
            "arxiv",
            "[[paper]]\nid = \"x\"\nversion = 1\n[[paper]]\nid = \"x\"\nversion = 2\n"
        )
        .is_err());
        assert!(parse("arxiv", "id = \"x\"\n").is_err());
        assert!(parse("arxiv", "[[paper]]\nid = \"x\" junk\n").is_err());
    }

    #[test]
    fn parses_git_and_tarball_sources() {
        let m = parse(
            "books",
            r#"
[[doc]]
id = "b"
source = "git"
url = "https://example.org/b.git"
rev = "578b85cc8d586b1677ec4335148adeb443057d24"
licence = "CC-BY-SA-3.0"
texinputs = ["sty//"]

[[doc]]
id = "t"
source = "tarball"
url = "https://example.org/t.tar.xz"
sha256 = "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
subdir = "doc/latex/t"
main = "t.tex"
licence = "LPPL-1.3c"
"#,
        )
        .expect("parse");
        assert_eq!(m[0].key(), "b");
        assert_eq!(m[0].source.kind(), "git");
        assert_eq!(m[0].texinputs, ["sty//"]);
        assert!(
            matches!(&m[1].source, Source::Tarball { sha256, .. } if sha256.starts_with("abcdef"))
        );
        assert_eq!(m[1].subdir.as_deref(), Some("doc/latex/t"));
        // a short rev, a missing licence, an escaping path, an unknown source
        let bad = |body: &str| parse("books", &format!("[[doc]]\nid = \"x\"\n{body}")).is_err();
        assert!(bad(
            "source = \"git\"\nurl = \"u\"\nrev = \"abc\"\nlicence = \"MIT\"\n"
        ));
        assert!(bad(
            "source = \"tarball\"\nurl = \"u\"\nsha256 = \"00\"\nlicence = \"MIT\"\n"
        ));
        assert!(bad(
            "source = \"git\"\nurl = \"u\"\nrev = \"578b85cc8d586b1677ec4335148adeb443057d24\"\n"
        ));
        assert!(bad("source = \"git\"\nurl = \"u\"\nrev = \"578b85cc8d586b1677ec4335148adeb443057d24\"\nlicence = \"MIT\"\nmain = \"../x.tex\"\n"));
        assert!(bad("source = \"svn\"\nlicence = \"MIT\"\n"));
        assert!(bad("licence = \"MIT\"\n"));
    }
}
