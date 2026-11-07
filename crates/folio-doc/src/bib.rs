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
    dirs: &crate::SearchDirs,
    name: &str,
    ext: &str,
    kpse: impl Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let file = if Path::new(name).extension().is_some_and(|e| e == ext) {
        name.to_string()
    } else {
        format!("{name}.{ext}")
    };
    dirs.find(&[&file]).or_else(|| kpse(name))
}

/// Runs the bibliography stage for `doc` (files are looked up in `dirs`, then through
/// kpathsea). `None` if the document has no `\bibliography`.
pub fn prepare(doc: &Document, dirs: &crate::SearchDirs) -> Option<BblSplice> {
    prepare_with(doc, dirs, &folio_bib::Locator::new())
}

/// [`prepare`] with styles and databases found by `loc` (e.g. in the folio data
/// tree, SPEC §8.1).
pub fn prepare_with(
    doc: &Document,
    dirs: &crate::SearchDirs,
    loc: &folio_bib::Locator,
) -> Option<BblSplice> {
    prepare_job(doc, dirs, loc, "")
}

/// [`prepare_with`] for the main file `jobname`: when the style or every database is
/// missing, the document's own `<jobname>.bbl` (as arXiv sources ship it) is used.
pub fn prepare_job(
    doc: &Document,
    dirs: &crate::SearchDirs,
    loc: &folio_bib::Locator,
    jobname: &str,
) -> Option<BblSplice> {
    if doc.settings.bib.biblatex {
        return Some(biblatex_splice(doc, dirs, jobname));
    }
    let mut s = prepare_run(doc, dirs, loc)?;
    if s.complete || jobname.is_empty() {
        return Some(s.splice);
    }
    let name = format!("{jobname}.bbl");
    if let Some(text) = dirs.find(&[&name]).and_then(|p| std::fs::read(p).ok()) {
        s.splice.diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            format!("using the document's `{name}`"),
        ));
        s.splice.text = sanitize(&String::from_utf8_lossy(&text));
    }
    Some(s.splice)
}

/// biblatex's `\printbibliography` (SPEC §7.1, D-211): the entries of the document's
/// biblatex `<jobname>.bbl` (written by biber), as a `thebibliography`; without one the
/// bibliography is left out.
fn biblatex_splice(doc: &Document, dirs: &crate::SearchDirs, jobname: &str) -> BblSplice {
    let span = doc.settings.bib.span.unwrap_or_default();
    let mut diags = Vec::new();
    let name = format!("{jobname}.bbl");
    let bbl = (!jobname.is_empty())
        .then(|| dirs.find(&[&name]))
        .flatten()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|t| crate::biblatex::is_biblatex_bbl(t));
    let text = if let Some(t) = bbl {
        let opts = doc
            .settings
            .packages
            .get("biblatex")
            .cloned()
            .unwrap_or_default();
        let o = crate::biblatex::Options::from_package(&opts);
        crate::biblatex::to_thebibliography(&t, &o)
    } else {
        diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            format!(
                "biblatex: no biblatex `{name}` (biber's output) next to the document; \
                 the bibliography is left out"
            ),
        ));
        String::new()
    };
    BblSplice { span, text, diags }
}

/// The style a class uses when the document gives no `\bibliographystyle` (SPEC §7.1):
/// revtex4-2 writes `\bibstyle{apsrev4-2}` (`aipnum4-2` with the `aip` option).
fn class_default_style(doc: &Document) -> Option<String> {
    if doc.settings.class_style.module != Some("revtex4-2") {
        return None;
    }
    let aip = doc.class.options.iter().any(|o| o == "aip");
    Some(if aip { "aipnum4-2" } else { "apsrev4-2" }.into())
}

/// A bibliography run: the splice, and whether the style and every database were found.
struct Run {
    splice: BblSplice,
    complete: bool,
}

fn prepare_run(doc: &Document, dirs: &crate::SearchDirs, loc: &folio_bib::Locator) -> Option<Run> {
    let req = &doc.settings.bib;
    let span = req.span?;
    let mut diags = Vec::new();
    let Some(style) = req.style.clone().or_else(|| class_default_style(doc)) else {
        diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            "no \\bibliographystyle; the bibliography is left out",
        ));
        return Some(Run {
            splice: BblSplice {
                span,
                text: String::new(),
                diags,
            },
            complete: true,
        });
    };
    let Some(bst_path) = find(dirs, &style, "bst", |n| loc.find_style(n)) else {
        diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            format!("bibliography style `{style}` not found; the bibliography is left out"),
        ));
        return Some(Run {
            splice: BblSplice {
                span,
                text: String::new(),
                diags,
            },
            complete: false,
        });
    };
    let bst = std::fs::read(&bst_path).unwrap_or_default();
    let mut bibs = Vec::new();
    let mut missing = 0;
    for f in &req.files {
        if let Some(p) = find(dirs, f, "bib", |n| loc.find_database(n)) {
            let bytes = std::fs::read(&p).unwrap_or_default();
            bibs.push(folio_bib::BibFile::parse_bytes(&format!("{f}.bib"), &bytes));
        } else {
            missing += 1;
            diags.push(Diagnostic::new(
                codes::BIB_NO_STYLE,
                format!("bibliography database `{f}` not found"),
            ));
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
    Some(Run {
        splice: BblSplice {
            span,
            text: sanitize(&bbl.text()),
            diags,
        },
        complete: missing == 0 || missing < req.files.len(),
    })
}

/// The `.bbl` text as a contained region of the document (SPEC §10): between
/// `\FolioRegion{bbl}` and `\FolioEndRegion{bbl}`, so that a construct it leaves open
/// (an unclosed `{` in a style's `\providecommand`) ends at its end instead of
/// swallowing the rest of the document.
pub fn contain(bbl: &str) -> String {
    let sep = if bbl.is_empty() || bbl.ends_with('\n') {
        ""
    } else {
        "%\n"
    };
    format!("\\FolioRegion{{bbl}}%\n{bbl}{sep}\\FolioEndRegion{{bbl}}")
}

/// What apsrev4-2's entries use, in folio's language (SPEC §7.1).
const APS_DEFS: &str = "\\def\\BibitemOpen{}\\def\\BibitemShut#1{}\\def\\bibinfo#1#2{#2}\
\\def\\bibfield#1#2{#2}\\def\\bibnamefont#1{#1}\\def\\bibfnamefont#1{#1}\\def\\citenamefont#1{#1}\
\\def\\href@noop#1#2{#2}\\def\\urlprefix{URL }\\def\\Eprint#1#2{#2}\\def\\eprint#1{#1}\n";

/// Replaces the style's `\expandafter\ifx\csname ..\endcsname` setup (outside folio's
/// language, §9.3) by the definition it selects without `url`'s `\Url` internals.
pub fn sanitize(bbl: &str) -> String {
    let mut out = String::with_capacity(bbl.len());
    let mut skipping = false;
    // apsrev4-2 (revtex): a `\makeatletter` preamble of token-level helper macros up
    // to `%</preamble>`, replaced by the definitions the entries need
    let mut aps = false;
    for line in bbl.lines() {
        let t = line.trim_start();
        if t.starts_with("\\makeatletter") && bbl.contains("%</preamble>") {
            aps = true;
            out.push_str(line);
            out.push('\n');
            out.push_str(APS_DEFS);
            continue;
        }
        if aps {
            if t.starts_with("%</preamble>") {
                aps = false;
            }
            continue;
        }
        // IEEEtran.bst: `\csname url@samestyle\endcsname` (url's internals)
        if t.starts_with("\\csname url@samestyle\\endcsname") {
            continue;
        }
        if !skipping && t.starts_with("\\expandafter\\ifx\\csname") {
            skipping = true;
        }
        if skipping {
            if t.ends_with("\\fi") {
                skipping = false;
                // natbib's `\doi` (`doi: \Url` in roman) is folio's built-in `\doi`, whose
                // argument is verbatim like `\url`'s (SPEC §7.1)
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
        // \doi is built in (a verbatim argument), not a macro of the .bbl
        assert!(!s.contains("\\doi"));
        assert!(s.contains("\\bibitem{a}\nA."));
        assert_eq!(sanitize("9\\penalty0 (7)"), "9\\allowbreak (7)\n");
    }
}
