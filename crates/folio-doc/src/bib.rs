//! The bibliography stage (SPEC §7.1): runs `folio-bib` on the document's citations,
//! style and databases, and returns the `.bbl` source that replaces `\bibliography`.
//!
//! LaTeX reads the `.bbl` written by an earlier BibTeX run in place of
//! `\bibliography{..}`. Folio does the same in one invocation (D-005): the document is
//! built once to collect the request ([`crate::tree::BibRequest`]), the style is run in
//! process, and the source is built again with the `.bbl` text spliced in. Usually the
//! request is read from the source text first ([`guess`], SPEC §7.1 "Speculation"), its
//! `.bbl` spliced in before the only build, which confirms it ([`confirms`]).

use crate::tree::Document;
use folio_diag::{codes, Diagnostic, Severity};
use std::path::{Path, PathBuf};

/// The `.bbl` to splice into the source.
#[derive(Clone, Debug)]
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
    let req = &doc.settings.bib;
    let style = req.style.clone().or_else(|| class_default_style(doc));
    let s = prepare_run(req, style, dirs, loc)?;
    Some(job_bbl(s, dirs, jobname))
}

/// The splice of run `s`, or the document's own `<jobname>.bbl` when the style or every
/// database was missing.
fn job_bbl(mut s: Run, dirs: &crate::SearchDirs, jobname: &str) -> BblSplice {
    if s.complete || jobname.is_empty() {
        return s.splice;
    }
    let name = format!("{jobname}.bbl");
    if let Some(text) = dirs.find(&[&name]).and_then(|p| std::fs::read(p).ok()) {
        s.splice.diags.push(Diagnostic::new(
            codes::BIB_NO_STYLE,
            format!("using the document's `{name}`"),
        ));
        s.splice.text = sanitize(&String::from_utf8_lossy(&text));
    }
    s.splice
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
    let m = doc.settings.class_style.module?;
    default_style(m, &doc.class.options)
}

/// [`class_default_style`] of class module `module` with `options`.
fn default_style(module: &str, options: &[String]) -> Option<String> {
    if module != "revtex4-2" {
        return None;
    }
    let aip = options.iter().any(|o| o == "aip");
    Some(if aip { "aipnum4-2" } else { "apsrev4-2" }.into())
}

/// A bibliography run: the splice, and whether the style and every database were found.
struct Run {
    splice: BblSplice,
    complete: bool,
}

fn prepare_run(
    req: &crate::tree::BibRequest,
    style: Option<String>,
    dirs: &crate::SearchDirs,
    loc: &folio_bib::Locator,
) -> Option<Run> {
    let span = req.span?;
    let mut diags = Vec::new();
    let Some(style) = style else {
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

/// A bibliography request read from the source text before the document is built
/// (SPEC §7.1 "Speculation"): the `.bbl` is computed from it and spliced in at once,
/// and the build confirms it ([`confirms`]) or the document is built twice as usual.
#[derive(Debug, Default)]
pub struct Guess {
    /// The keys of the citation commands in order, the first `\bibliographystyle`, and
    /// the databases and byte range of the last `\bibliography{..}`.
    pub request: crate::tree::BibRequest,
    /// The style in effect: the request's, else the class's default.
    pub style: Option<String>,
}

/// Verbatim environments, skipped by [`guess`].
const VERBATIM_ENVS: &[&str] = &[
    "verbatim",
    "verbatim*",
    "Verbatim",
    "lstlisting",
    "minted",
    "comment",
];

/// Reads the bibliography request from `text` (after package splicing) as LaTeX source,
/// without expanding it. `None` when the text has no `\bibliography{..}` outside
/// executed package code, has a `\\printbibliography` (biblatex), or gives a citation, style or database by
/// anything but literal text (a macro or parameter). Package code is read for the
/// style only.
#[must_use]
pub fn guess(text: &str) -> Option<Guess> {
    let b = text.as_bytes();
    let mut g = Guess::default();
    let mut class: Option<(String, Vec<String>)> = None;
    // the first style of the document text, else of package code (acl.sty sets one)
    let (mut style, mut pkg_style) = (None, None);
    let mut pkg = 0usize;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'\\' => {
                let start = i;
                i += 1;
                let n0 = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if i == n0 {
                    i += 1; // a control symbol
                    continue;
                }
                let name = &text[n0..i];
                match name {
                    "FolioPackage" => pkg += 1,
                    "FolioEndPackage" => pkg = pkg.saturating_sub(1),
                    "printbibliography" if pkg == 0 => return None,
                    "verb" => {
                        if b.get(i) == Some(&b'*') {
                            i += 1;
                        }
                        let d = *b.get(i)?;
                        i += 1;
                        while i < b.len() && b[i] != d && b[i] != b'\n' {
                            i += 1;
                        }
                        i += 1;
                    }
                    "begin" => {
                        if let Some((env, end)) = literal_arg(text, i, false) {
                            if VERBATIM_ENVS.contains(&env) {
                                let close = format!("\\end{{{env}}}");
                                i = end + text[end..].find(&close)? + close.len();
                            }
                        }
                    }
                    "documentclass" if pkg == 0 && class.is_none() => {
                        let o = text[i..].trim_start();
                        let opts: String = o
                            .strip_prefix('[')
                            .and_then(|o| o.find(']').map(|e| &o[..e]))
                            .unwrap_or("")
                            .lines()
                            .map(|l| l.split('%').next().unwrap_or(""))
                            .collect();
                        let opts = opts.split(',').map(|o| o.trim().to_string()).collect();
                        let (n, end) = literal_arg(text, i, true)?;
                        class = Some((n.trim().to_string(), opts));
                        i = end;
                    }
                    "bibliographystyle" => match literal_arg(text, i, false) {
                        Some((v, end)) => {
                            i = end;
                            let v = Some(v.trim().to_string());
                            if pkg == 0 && style.is_none() {
                                style = v;
                            } else if pkg_style.is_none() {
                                pkg_style = v;
                            }
                        }
                        None if pkg == 0 => return None,
                        None => {}
                    },
                    // a citation in a definition is made where the macro is used
                    "def"
                    | "gdef"
                    | "edef"
                    | "xdef"
                    | "newcommand"
                    | "renewcommand"
                    | "providecommand"
                    | "DeclareRobustCommand"
                    | "newenvironment"
                    | "renewenvironment"
                        if pkg == 0 =>
                    {
                        i = skip_definition(b, i, name.ends_with("environment"));
                    }
                    "bibliography" if pkg == 0 => {
                        let (v, end) = literal_arg(text, i, false)?;
                        g.request.files = v
                            .split(',')
                            .map(|f| f.trim().to_string())
                            .filter(|f| !f.is_empty())
                            .collect();
                        g.request.span = Some((start as u32, end as u32));
                        i = end;
                    }
                    n if pkg == 0 && crate::build::bib::is_cite_command(n) => {
                        let (v, end) = literal_arg(text, i, true)?;
                        i = end;
                        g.request.cites.extend(
                            v.split(',')
                                .map(str::trim)
                                .filter(|k| !k.is_empty())
                                .map(str::to_string),
                        );
                    }
                    _ => {}
                }
            }
            _ => i += 1,
        }
    }
    g.request.span?;
    g.request.style = style.or(pkg_style);
    g.style = g.request.style.clone().or_else(|| {
        let (name, opts) = class.as_ref()?;
        default_style(name, opts)
    });
    Some(g)
}

/// The offset after the definition at `i` (after `\\def` or `\\newcommand`): its
/// name, then everything up to and including its first balanced group (two for an
/// environment).
fn skip_definition(b: &[u8], mut i: usize, env: bool) -> usize {
    // the name: a control sequence, or a braced one
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    if b.get(i) == Some(&b'*') {
        i += 1;
    }
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    match b.get(i) {
        Some(b'\\') => {
            i += 1;
            let n0 = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i == n0 {
                i += 1;
            }
        }
        Some(b'{') => i = skip_group(b, i),
        _ => {}
    }
    for _ in 0..if env { 2 } else { 1 } {
        // parameters and options up to the body
        while i < b.len() && b[i] != b'{' {
            if b[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        i = skip_group(b, i);
    }
    i
}

/// The offset after the balanced group that opens at `i` (escaped braces and comments
/// skipped).
fn skip_group(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0usize;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    i
}

/// The first braced argument at `i` (after spaces; with `opts`, a `*` and bracketed
/// options first), as literal text and the offset after it: `None` if it holds a
/// control sequence, parameter, group or tie.
fn literal_arg(text: &str, mut i: usize, opts: bool) -> Option<(&str, usize)> {
    let b = text.as_bytes();
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    if opts {
        if b.get(i) == Some(&b'*') {
            i += 1;
        }
        loop {
            skip_ws(&mut i);
            if b.get(i) != Some(&b'[') {
                break;
            }
            let mut depth = 0i32;
            while i < b.len() && !(b[i] == b']' && depth == 0) {
                match b[i] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            i += 1;
        }
    }
    if b.get(i) != Some(&b'{') {
        return None;
    }
    let s = i + 1;
    let e = s + text.get(s..)?.find('}')?;
    let v = &text[s..e];
    if v.contains(['\\', '{', '#', '%', '~']) {
        return None;
    }
    Some((v, e + 1))
}

/// The `.bbl` of a guessed request ([`guess`]), spliced after its `\bibliography`.
#[must_use]
pub fn prepare_guess(
    g: &Guess,
    dirs: &crate::SearchDirs,
    loc: &folio_bib::Locator,
    jobname: &str,
) -> Option<BblSplice> {
    let s = prepare_run(&g.request, g.style.clone(), dirs, loc)?;
    Some(job_bbl(s, dirs, jobname))
}

/// Whether the document built with the `.bbl` of `g` in place makes the same request
/// (SPEC §7.1 "Speculation"): its `\bibliography` is the guessed one, with the same
/// databases and style in effect, and its citations outside the `.bbl` name the same keys
/// in the same order of first use (no two of them equal but for case, which BibTeX
/// reports per use). The `.bbl` is then the one the request gives.
#[must_use]
pub fn confirms(g: &Guess, doc: &Document) -> bool {
    let firsts = |keys: &[String]| {
        let mut seen = std::collections::HashSet::new();
        keys.iter()
            .filter(|k| seen.insert(k.as_str()))
            .cloned()
            .collect::<Vec<_>>()
    };
    let keys = firsts(&doc.settings.bib.cites);
    let mut folded = std::collections::HashSet::new();
    confirms_but_keys(g, doc)
        && keys == firsts(&g.request.cites)
        && keys.iter().all(|k| folded.insert(k.to_lowercase()))
}

/// [`confirms`] but for the keys: the `\bibliography`, databases and style are the
/// guessed ones.
#[must_use]
pub fn confirms_but_keys(g: &Guess, doc: &Document) -> bool {
    let req = &doc.settings.bib;
    !req.biblatex
        && req.span == g.request.span
        && req.files == g.request.files
        && req.style.clone().or_else(|| class_default_style(doc)) == g.style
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
