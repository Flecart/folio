//! The bibliography stage (SPEC §7.1): runs `folio-bib` on the document's citations,
//! style and databases, and returns the `.bbl` source that replaces `\bibliography`.
//!
//! LaTeX reads the `.bbl` written by an earlier BibTeX run in place of
//! `\bibliography{..}`. Folio does the same in one invocation (D-005): the document is
//! built once to collect the request ([`crate::tree::BibRequest`]), the style is run in
//! process, and the source is built again with the `.bbl` text spliced in.

use crate::tree::Document;
use folio_diag::{codes, Diagnostic, Severity};
use std::path::{Path, PathBuf};

/// The `.bbl` to splice into the source.
#[derive(Debug)]
pub struct BblSplice {
    /// Byte range of the `\bibliography` command it replaces.
    pub span: (u32, u32),
    /// The replacement text (a `thebibliography` environment).
    pub text: String,
    /// Diagnostics of the bibliography stage.
    pub diags: Vec<Diagnostic>,
}

fn find(
    base: &Path,
    name: &str,
    ext: &str,
    kpse: impl Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let file = if Path::new(name).extension().is_some_and(|e| e == ext) {
        name.to_string()
    } else {
        format!("{name}.{ext}")
    };
    let local = base.join(&file);
    if local.is_file() {
        return Some(local);
    }
    kpse(name)
}

/// Runs the bibliography stage for `doc` (files are looked up next to the main file,
/// then through kpathsea). `None` if the document has no `\bibliography`.
pub fn prepare(doc: &Document, base_dir: &Path) -> Option<BblSplice> {
    prepare_with(doc, base_dir, &folio_bib::Locator::new())
}

/// [`prepare`] with styles and databases found by `loc` (e.g. in the folio data
/// tree, SPEC §8.1).
pub fn prepare_with(
    doc: &Document,
    base_dir: &Path,
    loc: &folio_bib::Locator,
) -> Option<BblSplice> {
    let req = &doc.settings.bib;
    let span = req.span?;
    let mut diags = Vec::new();
    let Some(style) = req.style.clone() else {
        diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            "no \\bibliographystyle; the bibliography is left out",
        ));
        return Some(BblSplice {
            span,
            text: String::new(),
            diags,
        });
    };
    let Some(bst_path) = find(base_dir, &style, "bst", |n| loc.find_style(n)) else {
        diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            format!("bibliography style `{style}` not found; the bibliography is left out"),
        ));
        return Some(BblSplice {
            span,
            text: String::new(),
            diags,
        });
    };
    let bst = std::fs::read(&bst_path).unwrap_or_default();
    let mut bibs = Vec::new();
    for f in &req.files {
        match find(base_dir, f, "bib", |n| loc.find_database(n)) {
            Some(p) => {
                let bytes = std::fs::read(&p).unwrap_or_default();
                bibs.push(folio_bib::BibFile::parse_bytes(&format!("{f}.bib"), &bytes));
            }
            None => diags.push(Diagnostic::new(
                codes::BIB_NO_STYLE,
                format!("bibliography database `{f}` not found"),
            )),
        }
    }
    let cites = folio_bib::Citations::from_keys(req.cites.iter().cloned());
    let bbl = folio_bib::run_bytes(&bst, &cites, &bibs, &folio_bib::Options::named(&style));
    for m in &bbl.messages {
        if m.severity == folio_bib::Severity::Info {
            continue;
        }
        // Every folio-bib code is registered in folio-diag (tested in folio-bib's
        // tests/codes.rs); an unknown one is a folio bug, reported rather than dropped.
        let mut d = match codes::lookup(m.code) {
            Some(code) => Diagnostic::new(code, m.text.clone()),
            None => Diagnostic::new(
                codes::INTERNAL,
                format!("unregistered bibliography code {}: {}", m.code, m.text),
            ),
        };
        if m.severity == folio_bib::Severity::Fatal {
            d = d.with_severity(Severity::Error);
        }
        if let Some(l) = &m.location {
            d = d.with_note(format!("line {} of `{}`", l.line, l.file));
        }
        diags.push(d);
    }
    Some(BblSplice {
        span,
        text: sanitize(&bbl.text()),
        diags,
    })
}

/// Replaces the style's `\expandafter\ifx\csname ..\endcsname` setup (outside folio's
/// language, §9.3) by the definition it selects without `url`'s `\Url` internals.
pub fn sanitize(bbl: &str) -> String {
    let mut out = String::with_capacity(bbl.len());
    let mut skipping = false;
    let mut had_doi = false;
    for line in bbl.lines() {
        let t = line.trim_start();
        if !skipping && t.starts_with("\\expandafter\\ifx\\csname") {
            skipping = true;
        }
        if skipping {
            had_doi |= line.contains("\\doi");
            if t.ends_with("\\fi") {
                skipping = false;
                if had_doi {
                    out.push_str("\\providecommand{\\doi}[1]{doi: #1}\n");
                    had_doi = false;
                }
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    // `\penalty0` (a break point the styles put in volume/number/pages) is
    // `\allowbreak`: folio has no `\penalty` with an unbraced number
    out.replace("\\penalty0", "\\allowbreak")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s7_1_sanitize_replaces_csname_setup() {
        let bbl = "\\begin{thebibliography}{1}\n\\providecommand{\\natexlab}[1]{#1}\n\\expandafter\\ifx\\csname urlstyle\\endcsname\\relax\n  \\providecommand{\\doi}[1]{doi: #1}\\else\n  \\providecommand{\\doi}{doi: \\begingroup \\urlstyle{rm}\\Url}\\fi\n\n\\bibitem{a}\nA.\n\\end{thebibliography}\n";
        let s = sanitize(bbl);
        assert!(!s.contains("expandafter"));
        assert!(s.contains("\\providecommand{\\doi}[1]{doi: #1}\n"));
        assert!(s.contains("\\bibitem{a}\nA."));
        assert_eq!(sanitize("9\\penalty0 (7)"), "9\\allowbreak (7)\n");
    }
}
