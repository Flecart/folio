//! Golden snapshots of the document stage (maintainability R1, `CONTRIBUTING.md`).
//!
//! For every corpus document (`tests/corpus/*.tex`) and every per-package document
//! (`tests/golden/*.tex`) this records:
//!
//! - `<name>.tree`: [`folio_doc::Document::dump`] of the built tree, and
//! - `<name>.layout`: a compact layout summary: page count, fixpoint result, the
//!   number of lines on each page and its first and last line, and the diagnostic codes.
//!
//! Documents that go to the SPEC §9.3 fallback get a one-line `fallback` snapshot instead.
//!
//! Under `FOLIO_REQUIRE_TEXLIVE=1` (`cargo xtask ci`) a document that misses a TeX
//! input (a TFM, `.fd`, patterns or `.bst`; a font substitution `W0310`) fails before
//! its snapshots are compared, naming the files and their Debian packages
//! (`folio_doc::testing::RecordingResolver`, `folio_testkit::check_inputs`).
//!
//! These snapshots are **deliberately brittle**: they guard refactors of folio-doc
//! (build and typesetting) against any change in output. Regenerate them
//! (`INSTA_FORCE_PASS=1 cargo test -p folio-doc --test golden`, then `cargo insta review`)
//! only for an intended behaviour change, and give the reason in the commit message.
#![allow(clippy::unwrap_used, clippy::default_trait_access)]

use folio_diag::{codes, DiagSink, SourceMap};
use folio_layout::{FileKind, FileResolver, Node as LNode};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Mirrors the folio-cli pipeline (input splicing, the §5.8 package splice with its
/// retries, expansion, build, the in-process bibliography stage, the fixpoint), with a
/// fixed `\today`. Returns `(tree, layout)` snapshots.
fn run(path: &Path) -> (String, Option<String>) {
    let base = folio_doc::SearchDirs::single(path.parent().unwrap());
    let raw = std::fs::read_to_string(path).unwrap();
    let mut pre = DiagSink::new();
    let (text, missing) = folio_doc::inline_inputs(&raw, &base);
    for m in missing {
        pre.emit(folio_diag::Diagnostic::new(codes::DOC_INPUT, m));
    }
    let kpse = Arc::new(folio_doc::testing::RecordingResolver::new(
        folio_layout::KpseResolver::new("pdflatex"),
        &path.display().to_string(),
    ));
    let oracle = {
        let k = kpse.clone();
        let dir = base.clone();
        folio_syntax::FileOracle(Some(Arc::new(move |f: &str| {
            let names = [f.to_string(), format!("{f}.tex")];
            dir.find(&names).is_some() || names.iter().any(|n| k.find(n, FileKind::Tex).is_some())
        })))
    };
    let expand = |text: &str, sink: &mut DiagSink| {
        let mut sm = SourceMap::new();
        let f = sm.add_file("t.tex", text).unwrap();
        let (ast, d) = folio_syntax::parse(&sm, f);
        sink.extend(d);
        folio_syntax::expand_with(
            &ast,
            folio_syntax::ExpandOptions {
                file_exists: oracle.clone(),
                ..Default::default()
            },
            sink,
        )
    };
    let modes = [
        folio_doc::packages::SpliceMode::All,
        folio_doc::packages::SpliceMode::LocalOnly,
        folio_doc::packages::SpliceMode::None,
    ];
    let mut attempt = None;
    for (mi, mode) in modes.iter().enumerate() {
        let mut sink = pre.clone();
        let k = kpse.clone();
        let find = move |f: &str| k.find(f, FileKind::Tex);
        let (t, spliced) = folio_doc::packages::splice_packages(&text, &base, &find, *mode);
        let ex = expand(&t, &mut sink);
        let blown = sink
            .diagnostics()
            .iter()
            .any(|d| d.code == codes::RECURSION_LIMIT || d.code == codes::EXPANSION_BUDGET);
        if blown && !spliced.is_empty() && mi + 1 < modes.len() {
            continue;
        }
        attempt = Some((t, ex, sink));
        break;
    }
    let (t, ex, mut sink) = attempt.unwrap();
    if ex.needs_fallback || !t.contains("\\documentclass") {
        let mut names: Vec<String> = ex
            .unsupported
            .iter()
            .filter(|u| u.package.is_none())
            .map(|u| format!("\\{}", ex.ast.str(u.name)))
            .collect();
        names.sort();
        names.dedup();
        return (format!("fallback {}\n", names.join(" ")), None);
    }
    let opts = || folio_doc::BuildOptions {
        today: (2026, 1, 2),
        ..Default::default()
    };
    let mut doc = folio_doc::build(&ex.ast, opts(), &mut sink);
    let mut ex = ex;
    if let Some(bbl) = folio_doc::bib::prepare(&doc, &base) {
        let mut t = t.clone();
        let (a, b) = (bbl.span.0 as usize, bbl.span.1 as usize);
        if a <= b && b <= t.len() && t.is_char_boundary(a) && t.is_char_boundary(b) {
            t.replace_range(a..b, &bbl.text);
        }
        let mut s3 = pre.clone();
        s3.extend(bbl.diags);
        ex = expand(&t, &mut s3);
        doc = folio_doc::build(&ex.ast, opts(), &mut s3);
        sink = s3;
    }
    let lopts = folio_doc::LayoutOptions { dirs: base };
    let r = folio_doc::fixpoint(&doc, &ex.ast, &*kpse, &lopts);
    sink.extend(r.laid.diags.iter().cloned());
    // a missing TeX package fails here, by name, not as a snapshot diff
    kpse.check(sink.diagnostics());
    let out = layout_summary(&r, &sink);
    (doc.dump(), Some(out))
}

/// Pages, fixpoint result, lines per page (first and last) and diagnostic codes.
fn layout_summary(r: &folio_doc::Resolved, sink: &DiagSink) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "pages {} iterations {} converged {}",
        r.laid.pages.len(),
        r.iterations,
        r.converged
    );
    for (i, p) in r.laid.pages.iter().enumerate() {
        let mut lines = Vec::new();
        collect_lines(&p.content.list, &mut lines);
        if std::env::var_os("GOLDEN_DEBUG").is_some() {
            eprintln!("{lines:#?} {:016x}", fnv1a(&lines.join("\n")));
        }
        // the digest covers every line, the first and last are shown for review
        let _ = writeln!(
            out,
            "page {} lines {} text {:016x}",
            i + 1,
            lines.len(),
            fnv1a(&lines.join("\n"))
        );
        if let Some(f) = lines.first() {
            let _ = writeln!(out, "  first {f:?}");
        }
        if lines.len() > 1 {
            let _ = writeln!(out, "  last  {:?}", lines[lines.len() - 1]);
        }
    }
    let mut codes: Vec<String> = sink
        .diagnostics()
        .iter()
        .map(|d| format!("{:?} {}", d.severity, d.code.id))
        .collect();
    codes.sort();
    let mut counted: Vec<(String, usize)> = Vec::new();
    for c in codes {
        match counted.last_mut() {
            Some((l, n)) if *l == c => *n += 1,
            _ => counted.push((c, 1)),
        }
    }
    for (c, n) in counted {
        let _ = writeln!(out, "diag {c} x{n}");
    }
    out
}

/// The text lines of a vlist: every hlist that holds glyphs directly is one line
/// (glyphs as their character codes, glue as a space).
fn collect_lines(list: &[LNode], out: &mut Vec<String>) {
    for n in list {
        match n {
            LNode::HList(b) => {
                let mut s = String::new();
                if line_text(&b.list, &mut s) {
                    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !s.is_empty() {
                        out.push(s);
                    }
                } else {
                    collect_lines(&b.list, out);
                }
            }
            LNode::VList(b) => collect_lines(&b.list, out),
            LNode::Insert(ins) => collect_lines(&ins.list, out),
            _ => {}
        }
    }
}

/// Appends the text of an hlist; `true` if it holds glyphs (at any depth of hlists).
fn line_text(list: &[LNode], s: &mut String) -> bool {
    let mut any = false;
    for n in list {
        match n {
            LNode::Glyph(g) => {
                push_char(g.ch, s);
                any = true;
            }
            LNode::Ligature(l) => {
                for c in &l.orig {
                    push_char(*c, s);
                }
                any = true;
            }
            LNode::Glue(_) => s.push(' '),
            LNode::HList(b) => any |= line_text(&b.list, s),
            LNode::Disc(d) => {
                for x in &d.replace {
                    if let LNode::Glyph(g) = x {
                        push_char(g.ch, s);
                    }
                }
            }
            _ => {}
        }
    }
    any
}

fn push_char(c: u16, s: &mut String) {
    match u8::try_from(c) {
        Ok(b) if (0x20..0x7f).contains(&b) => s.push(b as char),
        _ => {
            let _ = write!(s, "^^{c:02x}");
        }
    }
}

/// Dumps longer than this keep their head and a digest of the rest, so that the
/// generated stress document does not put a megabyte of snapshot into review.
const MAX_DUMP_LINES: usize = 3000;

/// FNV-1a: stable across platforms and Rust versions (unlike `DefaultHasher`).
fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn shorten(dump: String) -> String {
    let n = dump.lines().count();
    if n <= MAX_DUMP_LINES {
        return dump;
    }
    let h = fnv1a(&dump);
    let mut out: String = dump
        .lines()
        .take(MAX_DUMP_LINES / 2)
        .flat_map(|l| [l, "\n"])
        .collect();
    let _ = writeln!(out, "... {n} lines in all, fnv1a64 {h:016x}");
    out
}

fn check(dir: &str, name: &str) {
    let path = root().join(dir).join(format!("{name}.tex"));
    let (tree, layout) = run(&path);
    let tree = shorten(tree);
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/snapshots"
    ));
    settings.set_prepend_module_to_snapshot(false);
    settings.set_omit_expression(true);
    settings.bind(|| {
        insta::assert_snapshot!(format!("{name}.tree"), tree);
        if let Some(l) = layout {
            insta::assert_snapshot!(format!("{name}.layout"), l);
        }
    });
}

macro_rules! golden {
    ($dir:literal: $($test:ident => $name:literal),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                check($dir, $name);
            }
        )*
        /// Every `.tex` in the directory has a test above.
        #[test]
        fn all_documents_are_covered() {
            let mut have: Vec<String> = std::fs::read_dir(root().join($dir))
                .unwrap()
                .filter_map(|e| {
                    let p = e.unwrap().path();
                    (p.extension()? == "tex").then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
                })
                .collect();
            have.sort();
            let mut listed = vec![$($name.to_string()),*];
            listed.sort();
            assert_eq!(have, listed, "add every document in {} to tests/golden.rs", $dir);
        }
    };
}

mod corpus {
    use super::{check, root};
    golden! { "tests/corpus":
        c01 => "01_plain_hello",
        c02 => "02_plain_tables_math",
        c03 => "03_article_minimal",
        c04 => "04_amsmath",
        c05 => "05_hyperref",
        c06 => "06_graphicx",
        c07 => "07_fonts_t1_utf8",
        c08 => "08_babel",
        c09 => "09_xcolor",
        c10 => "10_tikz",
        c11 => "11_pgfplots",
        c12 => "12_tables",
        c13 => "13_listings",
        c14 => "14_enumitem",
        c15 => "15_fancyhdr_geometry",
        c16 => "16_natbib_bibtex",
        c17 => "17_biblatex_biber",
        c18 => "18_microtype",
        c19 => "19_siunitx",
        c20 => "20_cleveref",
        c21 => "21_multicol_footnotes",
        c22 => "22_report_toc",
        c23 => "23_book_index",
        c24 => "24_beamer",
        c25 => "25_expl3",
        c26 => "26_kitchen_sink",
        c27 => "27_errors",
        c99 => "99_stress",
    }
}

mod packages {
    use super::{check, root};
    golden! { "crates/folio-doc/tests/golden":
        cls_aamas => "cls_aamas",
        cls_acmart => "cls_acmart",
        cls_amsart => "cls_amsart",
        cls_amsbook => "cls_amsbook",
        cls_amsproc => "cls_amsproc",
        cls_beamer => "cls_beamer",
        cls_article => "cls_article",
        cls_book => "cls_book",
        cls_elsarticle => "cls_elsarticle",
        cls_ieeetran => "cls_ieeetran",
        cls_ieeeconf => "cls_ieeeconf",
        cls_ieeecolor => "cls_ieeecolor",
        cls_llncs => "cls_llncs",
        cls_memoir => "cls_memoir",
        cls_report => "cls_report",
        cls_revtex => "cls_revtex",
        cls_scrartcl => "cls_scrartcl",
        cls_scrbook => "cls_scrbook",
        cls_scrreprt => "cls_scrreprt",
        cls_twocolumn => "cls_twocolumn",
        cls_tufte => "cls_tufte",
        cls_tufte_handout => "cls_tufte_handout",
        cls_unknown => "cls_unknown",
        pkg_algorithmic => "pkg_algorithmic",
        pkg_algorithm2e => "pkg_algorithm2e",
        pkg_braket => "pkg_braket",
        pkg_physics => "pkg_physics",
        pkg_mathpartir => "pkg_mathpartir",
        pkg_textfonts => "pkg_textfonts",
        pkg_algcompatible => "pkg_algcompatible",
        pkg_algpseudocode => "pkg_algpseudocode",
        pkg_ams => "pkg_ams",
        pkg_cite => "pkg_cite",
        pkg_babel => "pkg_babel",
        pkg_beamerarticle => "pkg_beamerarticle",
        pkg_cleveref => "pkg_cleveref",
        pkg_color => "pkg_color",
        pkg_enumitem => "pkg_enumitem",
        pkg_flafter => "pkg_flafter",
        pkg_floats => "pkg_floats",
        pkg_fonts => "pkg_fonts",
        pkg_fullpage => "pkg_fullpage",
        pkg_geometry_fancyhdr => "pkg_geometry_fancyhdr",
        pkg_graphicx => "pkg_graphicx",
        pkg_hyperref => "pkg_hyperref",
        pkg_biblatex => "pkg_biblatex",
        pkg_logos => "pkg_logos",
        pkg_ocgx2 => "pkg_ocgx2",
        pkg_icml => "pkg_icml",
        pkg_listings => "pkg_listings",
        pkg_listings_style => "pkg_listings_style",
        pkg_makecell => "pkg_makecell",
        pkg_imakeidx => "pkg_imakeidx",
        pkg_keyval => "pkg_keyval",
        pkg_soul => "pkg_soul",
        pkg_makeidx => "pkg_makeidx",
        pkg_multicol => "pkg_multicol",
        pkg_natbib => "pkg_natbib",
        pkg_newtxtext => "pkg_newtxtext",
        pkg_programming => "pkg_programming",
        pkg_psnfss_other => "pkg_psnfss_other",
        pkg_psnfss_times => "pkg_psnfss_times",
        pkg_newtxmath => "pkg_newtxmath",
        pkg_txfonts => "pkg_txfonts",
        pkg_pxfonts => "pkg_pxfonts",
        pkg_kpfonts => "pkg_kpfonts",
        pkg_libertinust1math => "pkg_libertinust1math",
        pkg_mathpazo => "pkg_mathpazo",
        pkg_siunitx => "pkg_siunitx",
        pkg_spacing => "pkg_spacing",
        pkg_subfig => "pkg_subfig",
        pkg_symbols => "pkg_symbols",
        pkg_tables => "pkg_tables",
        pkg_tcolorbox => "pkg_tcolorbox",
        pkg_glossaries => "pkg_glossaries",
        pkg_acronym => "pkg_acronym",
        pkg_bookpages => "pkg_bookpages",
        cls_exam => "cls_exam",
        pkg_tikz => "pkg_tikz",
        pkg_titlesec => "pkg_titlesec",
        pkg_dirtytalk => "pkg_dirtytalk",
        pkg_enumerate => "pkg_enumerate",
        pkg_footnote => "pkg_footnote",
        pkg_dblfloatfix => "pkg_dblfloatfix",
        pkg_stfloats => "pkg_stfloats",
        pkg_wallpaper => "pkg_wallpaper",
        pkg_blindtext => "pkg_blindtext",
        pkg_accsupp_beramono => "pkg_accsupp_beramono",
        pkg_xy => "pkg_xy",
        pkg_aliascnt => "pkg_aliascnt",
        pkg_varioref => "pkg_varioref",
        pkg_tasks => "pkg_tasks",
    }
}

/// Every native package and class of the manifest is loaded by some per-package
/// golden document (R2): a new native package needs one.
#[test]
fn every_native_package_has_a_golden_document() {
    use folio_syntax::manifest::{Kind, PACKAGES};
    let dir = root().join("crates/folio-doc/tests/golden");
    let mut used = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "tex") {
            continue;
        }
        let t = std::fs::read_to_string(p).unwrap();
        for kw in ["\\usepackage", "\\documentclass"] {
            for (at, _) in t.match_indices(kw) {
                let mut rest = t[at + kw.len()..].trim_start();
                if rest.starts_with('[') {
                    rest = rest.find(']').map_or("", |i| &rest[i + 1..]);
                }
                let rest = rest.find('{').map_or("", |i| &rest[i + 1..]);
                let names = rest.split('}').next().unwrap_or("");
                used.extend(names.split(',').map(|n| n.trim().to_string()));
            }
        }
    }
    let missing: Vec<&str> = PACKAGES
        .iter()
        .filter(|p| p.kind != Kind::Kernel && p.is_native())
        .map(|p| p.name)
        .filter(|n| !used.iter().any(|u| u == n))
        .collect();
    assert!(missing.is_empty(), "no golden document loads {missing:?}");
}
