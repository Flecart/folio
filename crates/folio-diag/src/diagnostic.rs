//! The [`Diagnostic`] type (SPEC §10).

use crate::codes::Code;
use crate::source::Span;
use std::fmt;

/// How serious a diagnostic is (SPEC §10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// Compilation cannot continue (exit status 2).
    Fatal,
    /// The output is likely wrong (exit status 1); compilation continues.
    Error,
    /// Something is suspicious or unsupported; the output is best effort.
    Warning,
    /// Informational.
    Note,
}

impl Severity {
    /// The lower-case label used when rendering (`error`, `warning`, ...).
    pub fn label(self) -> &'static str {
        match self {
            Severity::Fatal => "fatal",
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A span with an optional message, attached to a diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// The labelled source range.
    pub span: Span,
    /// The text printed next to the underline (may be empty).
    pub message: String,
    /// Primary labels are underlined with `^`, secondary ones with `-`.
    pub primary: bool,
}

/// A machine-applicable fix: replace `span` with `replacement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What the fix does, e.g. "close the environment".
    pub message: String,
    /// The range to replace (empty for an insertion).
    pub span: Span,
    /// The replacement text.
    pub replacement: String,
}

/// One diagnostic message: severity, code, message, labelled spans, notes and fix-its.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Severity; defaults to the code's severity.
    pub severity: Severity,
    /// The registered code (see [`crate::codes`]).
    pub code: Code,
    /// The one-line headline.
    pub message: String,
    /// Labelled spans. The first primary label is the diagnostic's location.
    pub labels: Vec<Label>,
    /// Free-form notes printed after the snippet (`= note: ...`).
    pub notes: Vec<String>,
    /// Fix-it suggestions (`= help: ...`).
    pub suggestions: Vec<Suggestion>,
}

impl Diagnostic {
    /// A diagnostic with the code's default severity and no labels.
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Diagnostic {
            severity: code.severity,
            code,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            suggestions: Vec::new(),
        }
    }

    /// Adds a primary label.
    #[must_use]
    pub fn with_primary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: true,
        });
        self
    }

    /// Adds a secondary label.
    #[must_use]
    pub fn with_secondary(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
        self
    }

    /// Adds a note.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds a fix-it suggestion.
    #[must_use]
    pub fn with_suggestion(
        mut self,
        message: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        self.suggestions.push(Suggestion {
            message: message.into(),
            span,
            replacement: replacement.into(),
        });
        self
    }

    /// Overrides the severity.
    #[must_use]
    pub fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// The span of the first primary label, if any (else of the first label).
    pub fn primary_span(&self) -> Option<Span> {
        self.labels
            .iter()
            .find(|l| l.primary)
            .or(self.labels.first())
            .map(|l| l.span)
    }

    /// `true` for [`Severity::Error`] and [`Severity::Fatal`].
    pub fn is_error(&self) -> bool {
        matches!(self.severity, Severity::Error | Severity::Fatal)
    }
}
