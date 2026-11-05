//! # folio-doc
//!
//! The document stage of folio (SPEC §5 and §7) and the driver of layout (§6):
//!
//! 1. [`build::build`] turns the expanded AST of `folio-syntax` into the typed
//!    [`tree::Document`] (§5): classes and packages ([`class`], [`packages`]), counters
//!    ([`counters`], §5.4), labels (§5.5), the TOC/LOF/LOT, lists, floats, tables.
//! 2. [`resolve::fixpoint`] lays the document out with [`typeset::Engine`] until the
//!    page-dependent values (page references, TOC page numbers) are stable (§7).
//!    The engine selects fonts through NFSS ([`nfss`], [`encoding`], §5.3), breaks
//!    paragraphs and pages with `folio-layout`, and places floats as `spec/floats.md`
//!    specifies ([`typeset::pages`]).
//! 3. [`write_pdf`] writes the pages with `folio-pdf` (§8).
//!
//! ```no_run
//! use folio_diag::{DiagSink, SourceMap};
//! let mut sm = SourceMap::new();
//! let src = "\\documentclass{article}\\begin{document}Hello\\end{document}";
//! let f = sm.add_file("a.tex", src).unwrap();
//! let (ast, _) = folio_syntax::parse(&sm, f);
//! let mut sink = DiagSink::new();
//! let ex = folio_syntax::expand(&ast, &mut sink);
//! let doc = folio_doc::build::build(&ex.ast, Default::default(), &mut sink);
//! let kpse = folio_layout::KpseResolver::new("pdflatex");
//! let r = folio_doc::resolve::fixpoint(&doc, &ex.ast, &kpse, &Default::default());
//! let pdf = folio_doc::write_pdf(&doc, &r, &kpse).unwrap();
//! assert!(pdf.starts_with(b"%PDF"));
//! ```

#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::needless_pass_by_value,
    clippy::match_same_arms,
    clippy::struct_excessive_bools,
    clippy::fn_params_excessive_bools,
    // layout code indexes parallel per-column arrays and mirrors TeX's loops
    clippy::needless_range_loop,
    clippy::assigning_clones,
    clippy::bool_to_int_with_if,
    clippy::unused_self,
    clippy::default_trait_access,
    clippy::format_push_string,
    clippy::items_after_statements,
    clippy::struct_field_names
)]

pub mod bib;
pub mod build;
pub mod class;
pub mod color;
mod color_names;
pub mod counters;
pub mod dims;
pub mod encoding;
pub mod keyval;
pub mod language;
pub mod math;
pub mod microtype;
pub mod nfss;
pub mod origin;
pub mod packages;
pub mod paths;
pub mod resolve;
pub mod tree;
pub mod typeset;

pub use build::{build, BuildOptions};
pub use origin::OriginMap;
pub use paths::SearchDirs;
pub use resolve::{fixpoint, Resolved};
pub use tree::Document;
pub use typeset::LayoutOptions;

/// Writes the resolved document as PDF (SPEC §8): fonts, images, bookmarks and the
/// hyperref document information.
pub fn write_pdf(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
) -> Result<Vec<u8>, folio_pdf::PdfError> {
    write_pdf_with(doc, r, files, folio_pdf::PdfOptions::from_env())
}

/// [`write_pdf`] starting from the caller's `opts` (e.g. with `font_map_cache` turned
/// on, as the CLI does); the document's info, outlines and link style are filled in.
pub fn write_pdf_with(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
    opts: folio_pdf::PdfOptions,
) -> Result<Vec<u8>, folio_pdf::PdfError> {
    write_pdf_synced(doc, r, files, opts).map(|(pdf, _)| pdf)
}

/// [`write_pdf_with`], also returning the `SyncTeX` boxes of every page (SPEC §9.4).
pub fn write_pdf_synced(
    doc: &Document,
    r: &Resolved,
    files: &dyn folio_pdf::FontFiles,
    mut opts: folio_pdf::PdfOptions,
) -> Result<(Vec<u8>, Vec<folio_pdf::synctex::SyncPage>), folio_pdf::PdfError> {
    let info = &doc.settings.pdf_info;
    opts.info.title = info.get("pdftitle").cloned();
    opts.info.author = info.get("pdfauthor").cloned();
    opts.info.subject = info.get("pdfsubject").cloned();
    opts.info.keywords = info.get("pdfkeywords").cloned();
    opts.outlines.clone_from(&r.laid.outlines);
    opts.link_borders = typeset::link_borders(&doc.settings);
    folio_pdf::write_pdf_synced(&r.laid.pages, &r.laid.fonts, &r.laid.images, files, &opts)
}

/// Splices `\input{file}`, `\input file` and `\include{file}` (with its `\clearpage`s)
/// into the source, recursively, looking names up in `dirs` (each directory in turn, the
/// name as given and with `.tex`). Commented-out uses are ignored. Returns the text and the names
/// that were not found (those uses are dropped).
///
/// This is a source-level operation done before parsing (SPEC §5.8), so that macro
/// definitions and scopes run across files as in LaTeX. Diagnostics in included
/// files point into the combined text.
pub fn inline_inputs(text: &str, dirs: &SearchDirs) -> (String, Vec<String>) {
    inline_inputs_mapped(
        text,
        std::path::Path::new(""),
        dirs,
        &mut OriginMap::default(),
    )
}

/// [`inline_inputs`] for the main file `main` (with text `text`), recording in `map`
/// where each byte of the result came from (SPEC §9.4): `main` and every spliced file
/// are registered, and one stage is pushed.
pub fn inline_inputs_mapped(
    text: &str,
    main: &std::path::Path,
    dirs: &SearchDirs,
    map: &mut OriginMap,
) -> (String, Vec<String>) {
    let mut missing = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut stage = origin::Stage::default();
    let file = map.add_file(main, text);
    let mut cx = InlineCx {
        dirs,
        missing: &mut missing,
        map,
        stage: &mut stage,
    };
    inline_rec(text, file, 0, &mut cx, &mut out);
    map.push_stage(stage);
    (out, missing)
}

struct InlineCx<'a> {
    dirs: &'a SearchDirs,
    missing: &'a mut Vec<String>,
    map: &'a mut OriginMap,
    stage: &'a mut origin::Stage,
}

/// Appends `text` (file `file` of the origin map) to `out` with its inputs spliced.
/// Between splice points the text is copied verbatim, which is recorded as one run.
fn inline_rec(text: &str, file: u32, depth: u32, cx: &mut InlineCx<'_>, out: &mut String) {
    if depth > 16 || !(text.contains("\\input") || text.contains("\\include")) {
        cx.stage.copy_file(out.len(), text.len(), file, 0);
        out.push_str(text);
        return;
    }
    // the current verbatim run: (start in `out`, start in `text`)
    let mut run = (out.len(), 0usize);
    let b = text.as_bytes();
    let mut i = 0;
    let mut in_comment = false;
    while i < b.len() {
        let c = b[i];
        if in_comment {
            let ch = text[i..].chars().next().unwrap_or('?');
            out.push(ch);
            if ch == '\n' {
                in_comment = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if c == b'%' {
            in_comment = true;
            out.push('%');
            i += 1;
            continue;
        }
        if c == b'\\' {
            let rest = &text[i..];
            let kw = if rest.starts_with("\\input") {
                Some(("\\input", false))
            } else if rest.starts_with("\\include")
                && !rest.starts_with("\\includegraphics")
                && !rest.starts_with("\\includeonly")
            {
                Some(("\\include", true))
            } else {
                None
            };
            if let Some((k, clear)) = kw {
                let after = &rest[k.len()..];
                let next = after.chars().next();
                if next.is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '@') {
                    // another command (\inputencoding, ...)
                    out.push('\\');
                    i += 1;
                    continue;
                }
                let trimmed = after.trim_start_matches([' ', '\t']);
                let skipped = after.len() - trimmed.len();
                let (name, used) = if let Some(r) = trimmed.strip_prefix('{') {
                    match r.find('}') {
                        Some(e) => (r[..e].trim().to_string(), skipped + e + 2),
                        None => (String::new(), 0),
                    }
                } else {
                    let e = trimmed
                        .find(|ch: char| ch.is_whitespace() || ch == '\\' || ch == '%' || ch == '}')
                        .unwrap_or(trimmed.len());
                    (trimmed[..e].to_string(), skipped + e)
                };
                if !name.is_empty() {
                    cx.stage.copy_file(run.0, out.len() - run.0, file, run.1);
                    let found = cx
                        .dirs
                        .find(&[name.clone(), format!("{name}.tex")])
                        .and_then(|p| std::fs::read(&p).ok().map(|b| (p, b)));
                    match found {
                        Some((path, bytes)) => {
                            let t = String::from_utf8_lossy(&bytes).into_owned();
                            if clear {
                                out.push_str("\\clearpage ");
                            }
                            let id = cx.map.add_file(&path, &t);
                            inline_rec(&t, id, depth + 1, cx, out);
                            out.push(if clear { ' ' } else { '\n' });
                            if clear {
                                out.push_str("\\clearpage ");
                            }
                        }
                        None => cx.missing.push(name),
                    }
                    i += k.len() + used;
                    run = (out.len(), i);
                    continue;
                }
            }
            // keep a control symbol together (\% is not a comment)
            out.push('\\');
            if let Some(n) = text[i + 1..].chars().next() {
                out.push(n);
                i += 1 + n.len_utf8();
            } else {
                i += 1;
            }
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or('?');
        out.push(ch);
        i += ch.len_utf8();
    }
    cx.stage.copy_file(run.0, out.len() - run.0, file, run.1);
}

#[cfg(test)]
mod input_tests {
    #[test]
    fn s5_8_input_is_spliced_and_comments_ignored() {
        let dir = std::env::temp_dir().join(format!("folio-input-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).expect("tmp dir");
        std::fs::write(dir.join("sub/a.tex"), "AAA \\input{sub/b}").expect("write");
        std::fs::write(dir.join("sub/b.tex"), "BBB").expect("write");
        let (t, missing) = super::inline_inputs(
            "x \\input{sub/a} % \\input{nope}\n\\input{gone} \\% y",
            &crate::SearchDirs::single(&dir),
        );
        assert!(t.contains("AAA BBB"), "{t}");
        assert!(t.contains("% \\input{nope}"));
        assert_eq!(missing, vec!["gone".to_string()]);
        assert!(t.ends_with("\\% y"));
    }

    /// A main file in a subfolder: root-relative names (as on Overleaf) and names next to
    /// the main file both resolve, the root first (SPEC §5.8 "Document files").
    #[test]
    fn s5_8_input_searches_root_then_main_dir() {
        let root = std::env::temp_dir().join(format!("folio-input-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("paper")).expect("tmp dir");
        std::fs::create_dir_all(root.join("body")).expect("tmp dir");
        std::fs::write(root.join("body/intro.tex"), "INTRO \\input{body/more}").expect("write");
        std::fs::write(root.join("body/more.tex"), "MORE").expect("write");
        std::fs::write(root.join("paper/checklist.tex"), "CHECK").expect("write");
        std::fs::write(root.join("both.tex"), "ROOT").expect("write");
        std::fs::write(root.join("paper/both.tex"), "SUB").expect("write");
        let dirs = crate::SearchDirs::new([root.clone(), root.join("paper")]);
        let (t, missing) = super::inline_inputs(
            "\\input{body/intro} \\input{checklist} \\input{both}",
            &dirs,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert!(t.contains("INTRO MORE") && t.contains("CHECK"), "{t}");
        assert!(t.contains("ROOT") && !t.contains("SUB"), "{t}");
    }
}
