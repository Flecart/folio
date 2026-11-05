//! Diagnostics of the bibliography stage.
//!
//! The crate does not depend on `folio-diag`; it reports [`Message`]s with codes from
//! the `E07xx`/`W07xx` range (see [`codes`]), which the document layer converts into
//! its own diagnostics. The texts follow BibTeX's `.blg` messages.

use std::fmt;
use std::ops::Range;

/// Severity of a [`Message`], in BibTeX's terms (`mark_warning`, `mark_error`,
/// `mark_fatal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Informational output (`top$`, `stack$`).
    Info,
    /// A warning (BibTeX: "Warning--...").
    Warning,
    /// An error; BibTeX recovers and continues.
    Error,
    /// Processing stopped (step or depth limit, missing style commands).
    Fatal,
}

/// Where a message points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The file name (`.bib` or `.bst`).
    pub file: String,
    /// 1-based line number.
    pub line: usize,
    /// Byte range in the file, when known.
    pub span: Option<Range<usize>>,
}

/// One diagnostic of the bibliography stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Severity.
    pub severity: Severity,
    /// Code from [`codes`].
    pub code: &'static str,
    /// The message text (BibTeX's wording where there is one).
    pub text: String,
    /// The source location, if any.
    pub location: Option<Location>,
}

impl Message {
    pub(crate) fn new(severity: Severity, code: &'static str, text: impl Into<String>) -> Message {
        Message {
            severity,
            code,
            text: text.into(),
            location: None,
        }
    }

    pub(crate) fn at(mut self, file: &str, line: usize, span: Option<Range<usize>>) -> Message {
        self.location = Some(Location {
            file: file.to_owned(),
            line,
            span,
        });
        self
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::Fatal => "fatal",
        };
        write!(f, "{sev}[{}]: {}", self.code, self.text)?;
        if let Some(l) = &self.location {
            write!(f, " (--line {} of file {})", l.line, l.file)?;
        }
        Ok(())
    }
}

/// Diagnostic codes of the bibliography stage (`E07xx` errors, `W07xx` warnings).
///
/// These are local to `folio-bib`; each one is also registered in `folio-diag`'s code
/// table (checked by `tests/codes.rs`). The document layer reports an unregistered code
/// as internal error `E0901` instead of dropping it.
pub mod codes {
    /// `.bib` syntax error; the rest of the entry or command is skipped.
    pub const BIB_SYNTAX: &str = "E0701";
    /// A database entry repeats an earlier key (compared case-insensitively).
    pub const REPEATED_ENTRY: &str = "E0702";
    /// A `crossref` names an entry that does not exist.
    pub const BAD_CROSSREF: &str = "E0703";
    /// Two cite keys differ only in case, or `\nocite{*}` appears twice.
    pub const CITATION: &str = "E0704";
    /// `.bst` syntax error; BibTeX skips to the next blank line.
    pub const BST_SYNTAX: &str = "E0710";
    /// Error while executing a `.bst` function (wrong literal types, empty stack, ...).
    pub const BST_EXEC: &str = "E0711";
    /// The step or nesting limit was exceeded; execution stopped.
    pub const LIMIT: &str = "E0712";
    /// The style has no `read` command or another structural problem.
    pub const BST_STRUCTURE: &str = "E0713";
    /// An undefined `@string` macro (it expands to nothing).
    pub const UNDEFINED_STRING: &str = "W0701";
    /// An entry type that the style does not define (`default.type` is used).
    pub const UNKNOWN_ENTRY_TYPE: &str = "W0702";
    /// A repeated field in an entry (the first one wins).
    pub const EXTRA_FIELD: &str = "W0703";
    /// A cite key without a database entry.
    pub const MISSING_ENTRY: &str = "W0704";
    /// Nested cross references.
    pub const NESTED_CROSSREF: &str = "W0705";
    /// A `@string` macro used in its own definition.
    pub const RECURSIVE_STRING: &str = "W0706";
    /// A warning from the style (`warning$`) or a harmless `.bst` problem.
    pub const BST_WARNING: &str = "W0710";
    /// An entry or global string variable was truncated to its maximum size.
    pub const STRING_SIZE: &str = "W0711";
}
