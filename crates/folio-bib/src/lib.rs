//! # folio-bib
//!
//! Folio's in-process replacement for BibTeX (SPEC §7.1). Folio compiles a document in
//! one invocation and never reads a `.aux` file (D-005), so the bibliography is
//! computed here, from the cite keys the document layer collects:
//!
//! 1. [`BibFile::parse`] reads a `.bib` database into entries, `@string`s and
//!    `@preamble`s with source spans, recovering from syntax errors as BibTeX does.
//! 2. [`run`] interprets a `.bst` style on the citations and databases. The
//!    interpreter is a faithful port of BibTeX 0.99d (the stack language, all
//!    built-ins including `format.name$`, `purify$`, `change.case$`, `width$`, the
//!    sorting rules and the 79-column output line breaking), so every style
//!    produces the same `.bbl` text as `bibtex`, byte for byte.
//! 3. [`Bibliography::parse`] splits the resulting `.bbl` into `\bibitem`s for
//!    rendering.
//!
//! ```no_run
//! use folio_bib::{run, BibFile, Citations, Locator, Options};
//!
//! let loc = Locator::new();
//! let style = std::fs::read_to_string(loc.find_style("plain").unwrap()).unwrap();
//! let bib = BibFile::parse("refs.bib", &std::fs::read_to_string("refs.bib").unwrap());
//! let mut cites = Citations::new();
//! cites.cite("knuth1984");
//! cites.cite_all(); // \nocite{*}
//! let bbl = run(&style, &cites, &[bib], &Options::named("plain"));
//! print!("{}", bbl.text());
//! for m in &bbl.messages {
//!     eprintln!("{m}");
//! }
//! let items = bbl.parse().items;
//! # let _ = items;
//! ```
//!
//! All functions are pure: no global state, no printing, no file access except
//! through [`Locator`].

// keep: A literal port of bibtex.web: its buffer scans index byte slices directly (bounds
// are checked by the loop conditions), keep BibTeX's short pointer names, and its
// state has many flags.
#![allow(
    clippy::match_on_vec_items,
    clippy::many_single_char_names,
    clippy::struct_excessive_bools
)]

mod bbl;
mod bib;
mod builtins;
mod chars;
mod interp;
mod message;
mod names;
mod output;
mod scan;

pub use bbl::{BibItem, Bibliography, NatbibLabel};
pub use bib::{BibFile, Entry, Field, Item, Part, Preamble, StringDef, Value};
pub use message::{codes, Location, Message, Severity};

use std::borrow::Cow;
use std::path::PathBuf;

/// The cite keys of a document, in citation order (the `\citation` lines BibTeX
/// would read from the `.aux`).
///
/// Keys are compared case-insensitively: a key that differs from an earlier one only
/// in case is an error (`E0704`) and is ignored, as in BibTeX. The key `*`
/// (`\nocite{*}`) includes every database entry; keys cited after it take the
/// database's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Citations {
    keys: Vec<String>,
}

impl Citations {
    /// No citations.
    pub fn new() -> Citations {
        Citations::default()
    }

    /// Citations from keys in order (`*` means all entries).
    pub fn from_keys<I, S>(keys: I) -> Citations
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Citations {
            keys: keys.into_iter().map(Into::into).collect(),
        }
    }

    /// Records one cited key (`\cite`, `\citep`, `\nocite`, ...). Repeats are fine.
    pub fn cite(&mut self, key: &str) {
        self.keys.push(key.to_owned());
    }

    /// Records `\nocite{*}`.
    pub fn cite_all(&mut self) {
        self.keys.push("*".to_owned());
    }

    /// The recorded keys, in order (with repeats).
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Reads the `\citation{a,b}` lines of `.aux` text (for tests and tools; Folio
    /// itself never reads a `.aux`, D-005).
    pub fn from_aux(aux: &str) -> Citations {
        let mut c = Citations::new();
        for line in aux.lines() {
            if let Some(rest) = line.strip_prefix("\\citation{") {
                let inner = rest.strip_suffix('}').unwrap_or(rest);
                for k in inner.split(',') {
                    c.cite(k);
                }
            }
        }
        c
    }
}

/// Interpreter options. The defaults are TeX Live's `bibtex` settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// The style name used in messages (`plain` for `plain.bst`).
    pub style_name: String,
    /// Output line length (`max_print_line`, 79).
    pub max_print_line: usize,
    /// Maximum length of a string entry variable (`ent_str_size`, 500 in TeX Live).
    pub ent_str_size: usize,
    /// Maximum length of a global string variable (`glob_str_size`, 200000).
    pub glob_str_size: usize,
    /// An entry cited only through `crossref` is included when cross-referenced at
    /// least this many times (`min_crossrefs`, 2).
    pub min_crossrefs: i32,
    /// Maximum number of function executions before the run is stopped (a style
    /// that loops forever is cut off with `E0712`).
    pub step_limit: u64,
    /// BibTeX's string capacity (`max_strings`, 200000): a style that leaves this
    /// many literals on the stack is stopped (`E0712`), as BibTeX stops.
    pub max_strings: usize,
    /// Maximum nesting depth of function calls (`call.type$` inside an entry
    /// function can recurse).
    pub depth_limit: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            style_name: "style.bst".to_owned(),
            max_print_line: 79,
            ent_str_size: 500,
            glob_str_size: 200_000,
            min_crossrefs: 2,
            step_limit: 200_000_000,
            depth_limit: 400,
            max_strings: 200_000,
        }
    }
}

impl Options {
    /// The default options with the style named `name` in messages.
    pub fn named(name: &str) -> Options {
        Options {
            style_name: format!("{}.bst", name.trim_end_matches(".bst")),
            ..Options::default()
        }
    }
}

/// The result of a run: the `.bbl` text and the messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bbl {
    /// The `.bbl` contents, exactly as `bibtex` writes them. Bytes, not a `String`:
    /// styles may cut UTF-8 sequences (e.g. `substring$` on an accented name).
    pub bytes: Vec<u8>,
    /// Warnings and errors, in the order BibTeX reports them.
    pub messages: Vec<Message>,
}

impl Bbl {
    /// The `.bbl` text (invalid UTF-8 replaced).
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.bytes)
    }

    /// The highest severity among the messages (`None`: BibTeX's "spotless").
    pub fn worst(&self) -> Option<Severity> {
        self.messages
            .iter()
            .map(|m| m.severity)
            .filter(|s| *s > Severity::Info)
            .max()
    }

    /// Number of warnings, as in BibTeX's "(There were N warnings)".
    pub fn warning_count(&self) -> usize {
        self.messages
            .iter()
            .filter(|m| m.severity == Severity::Warning)
            .count()
    }

    /// The parsed bibliography.
    pub fn parse(&self) -> Bibliography {
        Bibliography::parse(&self.text())
    }
}

/// Runs style `bst` (the `.bst` source) on the citations and databases.
///
/// Never panics; problems are reported in [`Bbl::messages`]. Runaway styles are
/// stopped by [`Options::step_limit`] and [`Options::depth_limit`].
pub fn run(bst: &str, citations: &Citations, bibs: &[BibFile], options: &Options) -> Bbl {
    run_bytes(bst.as_bytes(), citations, bibs, options)
}

/// [`run`] on a style given as raw bytes (BibTeX is byte-oriented; some styles are
/// Latin-1).
pub fn run_bytes(bst: &[u8], citations: &Citations, bibs: &[BibFile], options: &Options) -> Bbl {
    let mut it = interp::Interp::new(options, bibs);
    it.citations(citations);
    it.run_bst(bst);
    Bbl {
        bytes: std::mem::take(&mut it.out.text),
        messages: std::mem::take(&mut it.messages),
    }
}

/// Finds styles and databases with kpathsea's rules (`BSTINPUTS`, `BIBINPUTS`), as
/// `bibtex` does, over the data trees of a [`folio_data::DataConfig`] (SPEC §8.1).
pub struct Locator {
    search: folio_data::Search,
}

impl std::fmt::Debug for Locator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Locator").finish_non_exhaustive()
    }
}

impl Default for Locator {
    fn default() -> Locator {
        Locator::new()
    }
}

impl Locator {
    /// A locator for program name `bibtex` over the system TeX installation.
    pub fn new() -> Locator {
        Locator::with_config(&folio_data::DataConfig::system_only(), None)
    }

    /// A locator over the trees of `config`, reporting every lookup to `trace`.
    pub fn with_config(
        config: &folio_data::DataConfig,
        trace: Option<folio_data::Trace>,
    ) -> Locator {
        Locator {
            search: folio_data::Search::new("bibtex", config).with_trace(trace),
        }
    }

    /// A locator over `search` (normally [`folio_data::Search::for_program`] with
    /// `bibtex`, sharing the `ls-R` databases already read).
    pub fn from_search(search: folio_data::Search) -> Locator {
        Locator { search }
    }

    /// The path of style `name` (`plain` or `plain.bst`).
    pub fn find_style(&self, name: &str) -> Option<PathBuf> {
        let n = if std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bst"))
        {
            name.to_owned()
        } else {
            format!("{name}.bst")
        };
        self.search.find(n, folio_data::FileFormat::Bst)
    }

    /// The path of database `name` (`refs` or `refs.bib`; relative names are found
    /// in the current directory first).
    pub fn find_database(&self, name: &str) -> Option<PathBuf> {
        let n = if std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bib"))
        {
            name.to_owned()
        } else {
            format!("{name}.bib")
        };
        self.search.find(n, folio_data::FileFormat::Bib)
    }
}
