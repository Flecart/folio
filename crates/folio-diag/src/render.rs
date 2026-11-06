//! rustc-style rendering of diagnostics with source snippets (SPEC §10).
//!
//! The renderer returns a `String`; it never prints. Colour is plain ANSI SGR escape
//! codes, enabled explicitly or by [`ColorChoice::Auto`] when stderr is a terminal and
//! `NO_COLOR` is unset.
//!
//! Columns count characters, with tabs expanded to four spaces. Wide (East Asian)
//! characters are counted as one column, so underlines below them may be misaligned.

use crate::diagnostic::{Diagnostic, Label, Severity};
use crate::source::{SourceFile, SourceMap};
use std::fmt::Write as _;
use std::io::IsTerminal as _;

/// Whether to emit ANSI colour codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorChoice {
    /// Colour if stderr is a terminal and `NO_COLOR` is not set.
    #[default]
    Auto,
    /// Always colour.
    Always,
    /// Never colour.
    Never,
}

impl ColorChoice {
    /// Resolves [`ColorChoice::Auto`] against the current stderr and environment.
    pub fn resolve_for_stderr(self) -> bool {
        match self {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
            }
        }
    }
}

/// Renders diagnostics as text snippets.
#[derive(Clone, Copy, Debug)]
pub struct Renderer {
    color: bool,
}

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const BLUE: &str = "\x1b[1;34m";

impl Renderer {
    /// A renderer that never colours (for logs, tests and snapshots).
    pub fn plain() -> Self {
        Renderer { color: false }
    }

    /// A renderer with colour forced on or off.
    pub fn with_color(color: bool) -> Self {
        Renderer { color }
    }

    /// A renderer for stderr, honouring `choice` (see [`ColorChoice::resolve_for_stderr`]).
    pub fn for_stderr(choice: ColorChoice) -> Self {
        Renderer {
            color: choice.resolve_for_stderr(),
        }
    }

    fn paint(self, out: &mut String, style: &str, text: &str) {
        if self.color && !text.is_empty() {
            out.push_str(style);
            out.push_str(text);
            out.push_str(RESET);
        } else {
            out.push_str(text);
        }
    }

    fn severity_style(sev: Severity) -> &'static str {
        match sev {
            Severity::Fatal | Severity::Error => "\x1b[1;31m",
            Severity::Warning => "\x1b[1;33m",
            Severity::Note => "\x1b[1;36m",
        }
    }

    /// Renders all diagnostics, separated by blank lines.
    pub fn render_all<'a>(
        self,
        diags: impl IntoIterator<Item = &'a Diagnostic>,
        sources: &SourceMap,
    ) -> String {
        let mut out = String::new();
        for d in diags {
            out.push_str(&self.render(d, sources));
            out.push('\n');
        }
        out
    }

    /// Renders one diagnostic.
    pub fn render(self, diag: &Diagnostic, sources: &SourceMap) -> String {
        // spans into a spliced text are shown where the text was written (A2)
        let remapped;
        let diag = if diag.labels.iter().any(|l| {
            sources
                .get(l.span.file)
                .is_some_and(|f| !f.segments().is_empty())
        }) {
            let mut d = diag.clone();
            for l in &mut d.labels {
                l.span = sources.origin(l.span);
            }
            for s in &mut d.suggestions {
                s.span = sources.origin(s.span);
            }
            remapped = d;
            &remapped
        } else {
            diag
        };
        let mut out = String::new();
        let sev_style = Self::severity_style(diag.severity);
        let head = format!("{}[{}]", diag.severity.label(), diag.code.id);
        self.paint(&mut out, sev_style, &head);
        if self.color {
            let _ = write!(out, "{BOLD}: {}{RESET}", diag.message);
        } else {
            let _ = write!(out, ": {}", diag.message);
        }
        out.push('\n');

        // Group labels by file, keeping the file of the primary label first.
        let mut files: Vec<crate::FileId> = Vec::new();
        if let Some(p) = diag.primary_span() {
            files.push(p.file);
        }
        for l in &diag.labels {
            if !files.contains(&l.span.file) {
                files.push(l.span.file);
            }
        }
        let gutter = diag
            .labels
            .iter()
            .filter_map(|l| {
                sources
                    .get(l.span.file)
                    .map(|f| f.line_index(l.span.start) + 1)
            })
            .max()
            .unwrap_or(1)
            .to_string()
            .len();
        let pad = " ".repeat(gutter);

        for (fi, file_id) in files.iter().enumerate() {
            let Some(file) = sources.get(*file_id) else {
                continue;
            };
            let labels: Vec<&Label> = diag
                .labels
                .iter()
                .filter(|l| l.span.file == *file_id)
                .collect();
            let anchor = labels.iter().find(|l| l.primary).unwrap_or(&labels[0]);
            let lc = file.line_col(anchor.span.start);
            let arrow = if fi == 0 { "-->" } else { ":::" };
            out.push_str(&pad);
            self.paint(&mut out, BLUE, arrow);
            let _ = writeln!(out, " {}:{}:{}", file.name(), lc.line, lc.col);
            self.gutter_line(&mut out, &pad, "");
            self.render_file_labels(&mut out, file, &labels, gutter, diag.severity);
        }

        let has_footer = !diag.notes.is_empty() || !diag.suggestions.is_empty();
        if has_footer && !diag.labels.is_empty() {
            self.gutter_line(&mut out, &pad, "");
        }
        for n in &diag.notes {
            out.push_str(&pad);
            self.paint(&mut out, BLUE, " =");
            out.push(' ');
            self.paint(&mut out, BOLD, "note");
            let _ = writeln!(out, ": {n}");
        }
        for s in &diag.suggestions {
            out.push_str(&pad);
            self.paint(&mut out, BLUE, " =");
            out.push(' ');
            self.paint(&mut out, BOLD, "help");
            if s.span.is_empty() {
                let _ = writeln!(out, ": {}: insert `{}`", s.message, s.replacement);
            } else if s.replacement.is_empty() {
                let _ = writeln!(out, ": {}: remove `{}`", s.message, sources.slice(s.span));
            } else {
                let _ = writeln!(
                    out,
                    ": {}: replace `{}` with `{}`",
                    s.message,
                    sources.slice(s.span),
                    s.replacement
                );
            }
        }
        out
    }

    fn gutter_line(self, out: &mut String, pad: &str, line_no: &str) {
        if line_no.is_empty() {
            out.push_str(pad);
            out.push(' ');
        } else {
            let p = " ".repeat(pad.len().saturating_sub(line_no.len()));
            out.push_str(&p);
            self.paint(out, BLUE, line_no);
            out.push(' ');
        }
        self.paint(out, BLUE, "|");
        out.push('\n');
    }

    fn gutter_prefix(self, out: &mut String, pad: &str) {
        out.push_str(pad);
        out.push(' ');
        self.paint(out, BLUE, "|");
    }

    #[allow(clippy::too_many_lines)] // one linear layout routine; splitting it obscures it
    fn render_file_labels(
        self,
        out: &mut String,
        file: &SourceFile,
        labels: &[&Label],
        gutter: usize,
        sev: Severity,
    ) {
        let pad = " ".repeat(gutter);
        let mut lines: Vec<usize> = labels
            .iter()
            .map(|l| file.line_index(l.span.start))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        let mut prev: Option<usize> = None;
        for &line in &lines {
            if let Some(p) = prev {
                if line > p + 1 {
                    self.paint(out, BLUE, "...");
                    out.push('\n');
                }
            }
            prev = Some(line);
            let text = file.line_text(line);
            let line_start = file.line_start(line);
            let (shown, colmap) = expand_tabs(text);
            // gutter + source
            let no = (line + 1).to_string();
            let p = " ".repeat(gutter.saturating_sub(no.len()));
            out.push_str(&p);
            self.paint(out, BLUE, &no);
            out.push(' ');
            self.paint(out, BLUE, "|");
            if !shown.is_empty() {
                out.push(' ');
                out.push_str(&shown);
            }
            out.push('\n');

            // labels on this line, as display columns
            let mut on_line: Vec<(usize, usize, &Label)> = labels
                .iter()
                .filter(|l| file.line_index(l.span.start) == line)
                .map(|l| {
                    let s = (l.span.start - line_start) as usize;
                    let e_abs = l.span.end.min(line_start + text.len() as u32);
                    let e = e_abs.saturating_sub(line_start) as usize;
                    let sc = col_of(&colmap, text, s);
                    let ec = col_of(&colmap, text, e.max(s)).max(sc + 1);
                    (sc, ec, *l)
                })
                .collect();
            on_line.sort_by_key(|(s, e, _)| (*s, *e));

            // underline row
            let width = on_line.iter().map(|x| x.1).max().unwrap_or(0);
            let mut marks: Vec<Option<bool>> = vec![None; width];
            for (s, e, l) in &on_line {
                for m in marks.iter_mut().take(*e).skip(*s) {
                    // primary wins over secondary where they overlap
                    if *m != Some(true) {
                        *m = Some(l.primary);
                    }
                }
            }
            self.gutter_prefix(out, &pad);
            out.push(' ');
            let mut run = String::new();
            let mut run_kind: Option<Option<bool>> = None;
            for m in &marks {
                if run_kind != Some(*m) {
                    self.flush_run(out, &run, run_kind.flatten(), sev);
                    run.clear();
                    run_kind = Some(*m);
                }
                run.push(match m {
                    Some(true) => '^',
                    Some(false) => '-',
                    None => ' ',
                });
            }
            self.flush_run(out, &run, run_kind.flatten(), sev);
            let last = on_line.last().map(|x| x.2);
            if let Some(l) = last {
                if !l.message.is_empty() {
                    out.push(' ');
                    let style = if l.primary {
                        Self::severity_style(sev)
                    } else {
                        BLUE
                    };
                    self.paint(out, style, &l.message);
                }
            }
            out.push('\n');

            // messages of the other labels, hanging below their start columns
            let pending: Vec<(usize, &Label)> = on_line[..on_line.len().saturating_sub(1)]
                .iter()
                .filter(|(_, _, l)| !l.message.is_empty())
                .map(|(s, _, l)| (*s, *l))
                .collect();
            for i in (0..pending.len()).rev() {
                // connector line
                self.gutter_prefix(out, &pad);
                out.push(' ');
                let mut col = 0;
                for (s, _) in &pending[..=i] {
                    out.push_str(&" ".repeat(s - col.min(*s)));
                    self.paint(out, BLUE, "|");
                    col = s + 1;
                }
                out.push('\n');
                // message line
                self.gutter_prefix(out, &pad);
                out.push(' ');
                let mut col = 0;
                for (s, _) in &pending[..i] {
                    out.push_str(&" ".repeat(s - col.min(*s)));
                    self.paint(out, BLUE, "|");
                    col = s + 1;
                }
                let (s, l) = pending[i];
                out.push_str(&" ".repeat(s - col.min(s)));
                let style = if l.primary {
                    Self::severity_style(sev)
                } else {
                    BLUE
                };
                self.paint(out, style, &l.message);
                out.push('\n');
            }
        }
    }

    fn flush_run(self, out: &mut String, run: &str, primary: Option<bool>, sev: Severity) {
        match primary {
            Some(true) => self.paint(out, Self::severity_style(sev), run),
            Some(false) => self.paint(out, BLUE, run),
            None => out.push_str(run),
        }
    }
}

/// Expands tabs to 4 spaces. Returns the display string and, for each byte offset that
/// starts a character, its display column (indexed by byte offset; other entries unused).
fn expand_tabs(text: &str) -> (String, Vec<usize>) {
    let mut shown = String::with_capacity(text.len());
    let mut map = vec![0usize; text.len() + 1];
    let mut col = 0;
    for (i, ch) in text.char_indices() {
        map[i] = col;
        if ch == '\t' {
            shown.push_str("    ");
            col += 4;
        } else if ch.is_control() {
            shown.push('\u{FFFD}');
            col += 1;
        } else {
            shown.push(ch);
            col += 1;
        }
    }
    map[text.len()] = col;
    (shown, map)
}

fn col_of(map: &[usize], text: &str, mut byte: usize) -> usize {
    byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    map[byte]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{codes, Diagnostic, Span};

    fn sm(text: &str) -> (SourceMap, crate::FileId) {
        let mut sm = SourceMap::new();
        let id = sm.add_file("doc.tex", text).expect("small file");
        (sm, id)
    }

    #[test]
    fn s10_renders_two_labels_on_one_line() {
        let (sm, f) = sm("\\begin{itemize}\\item ok\\end{enumerate}\n");
        let d = Diagnostic::new(
            codes::MISMATCHED_END,
            "`\\end{enumerate}` closes `\\begin{itemize}`",
        )
        .with_primary(Span::new(f, 23, 38), "expected `\\end{itemize}`")
        .with_secondary(Span::new(f, 0, 15), "environment opened here")
        .with_suggestion(
            "close the open environment",
            Span::new(f, 23, 38),
            "\\end{itemize}",
        );
        insta::assert_snapshot!(Renderer::plain().render(&d, &sm));
    }

    #[test]
    fn s10_renders_labels_on_separate_lines_and_notes() {
        let (sm, f) = sm("a\n\tb {c\nd\ne\nf }\n");
        let d = Diagnostic::new(codes::UNCLOSED_GROUP, "unclosed `{`")
            .with_primary(Span::new(f, 5, 6), "opened here")
            .with_secondary(Span::new(f, 14, 15), "")
            .with_note("braces must balance within a file");
        insta::assert_snapshot!(Renderer::plain().render(&d, &sm));
    }

    #[test]
    fn color_output_contains_escapes() {
        let (sm, f) = sm("x}\n");
        let d = Diagnostic::new(codes::UNMATCHED_CLOSE_BRACE, "unmatched")
            .with_primary(Span::new(f, 1, 2), "here");
        let s = Renderer::with_color(true).render(&d, &sm);
        assert!(s.contains("\x1b[1;31m"));
        let p = Renderer::plain().render(&d, &sm);
        assert!(!p.contains('\x1b'));
    }

    #[test]
    fn no_labels_and_out_of_range_spans_do_not_panic() {
        let (sm, f) = sm("");
        let d = Diagnostic::new(codes::INVALID_UTF8, "bad");
        let _ = Renderer::plain().render(&d, &sm);
        let d = Diagnostic::new(codes::INVALID_UTF8, "bad").with_primary(Span::new(f, 50, 90), "x");
        let _ = Renderer::plain().render(&d, &sm);
        let d = Diagnostic::new(codes::INVALID_UTF8, "bad")
            .with_primary(Span::new(crate::FileId(7), 0, 1), "x");
        let _ = Renderer::plain().render(&d, &sm);
    }
}
