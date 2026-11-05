//! [`DiagSink`]: collects diagnostics. Library code never prints (ENGINEERING.md).

use crate::diagnostic::{Diagnostic, Severity};

/// Collects diagnostics emitted by the pipeline stages, in emission order.
#[derive(Clone, Debug, Default)]
pub struct DiagSink {
    diags: Vec<Diagnostic>,
}

impl DiagSink {
    /// An empty sink.
    pub fn new() -> Self {
        DiagSink::default()
    }

    /// Records a diagnostic.
    pub fn emit(&mut self, diag: Diagnostic) {
        self.diags.push(diag);
    }

    /// All diagnostics so far, in emission order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diags
    }

    /// Number of diagnostics.
    pub fn len(&self) -> usize {
        self.diags.len()
    }

    /// `true` if nothing was emitted.
    pub fn is_empty(&self) -> bool {
        self.diags.is_empty()
    }

    /// Number of diagnostics with the given severity.
    pub fn count(&self, severity: Severity) -> usize {
        self.diags.iter().filter(|d| d.severity == severity).count()
    }

    /// `true` if any error or fatal diagnostic was emitted.
    pub fn has_errors(&self) -> bool {
        self.diags.iter().any(Diagnostic::is_error)
    }

    /// `true` if a fatal diagnostic was emitted.
    pub fn has_fatal(&self) -> bool {
        self.diags.iter().any(|d| d.severity == Severity::Fatal)
    }

    /// The process exit status of SPEC §10: 0 (ok), 1 (errors), 2 (fatal).
    pub fn exit_status(&self) -> i32 {
        match (self.has_fatal(), self.has_errors()) {
            (true, _) => 2,
            (false, true) => 1,
            (false, false) => 0,
        }
    }

    /// Appends all diagnostics of `other`.
    pub fn extend(&mut self, other: impl IntoIterator<Item = Diagnostic>) {
        self.diags.extend(other);
    }

    /// Diagnostics sorted by location (file, start offset), stable for equal positions.
    /// Diagnostics without a span come first.
    pub fn sorted(&self) -> Vec<&Diagnostic> {
        let mut v: Vec<&Diagnostic> = self.diags.iter().collect();
        v.sort_by_key(|d| d.primary_span().map(|s| (s.file, s.start)));
        v
    }

    /// Consumes the sink and returns the diagnostics.
    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.diags
    }
}

impl IntoIterator for DiagSink {
    type Item = Diagnostic;
    type IntoIter = std::vec::IntoIter<Diagnostic>;
    fn into_iter(self) -> Self::IntoIter {
        self.diags.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes;

    #[test]
    fn s10_exit_status() {
        let mut s = DiagSink::new();
        assert_eq!(s.exit_status(), 0);
        s.emit(Diagnostic::new(codes::UNKNOWN_COMMAND, "w"));
        assert_eq!(s.exit_status(), 0);
        s.emit(Diagnostic::new(codes::UNMATCHED_CLOSE_BRACE, "e"));
        assert_eq!(s.exit_status(), 1);
        s.emit(Diagnostic::new(codes::FILE_TOO_LARGE, "f"));
        assert_eq!(s.exit_status(), 2);
        assert_eq!(s.count(Severity::Warning), 1);
    }
}
