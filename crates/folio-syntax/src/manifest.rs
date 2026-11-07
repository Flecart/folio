//! The package manifest (SPEC §5.8, ADR-0008 item 1): the single source of a package's
//! or class's identity.
//!
//! Every package and class folio knows by name has exactly one [`PackageSpec`] in
//! [`PACKAGES`]: its kind, its signature file, what it requires, whether folio-doc has a
//! native module for it, and whether the class-author loader may execute its `.sty`.
//! Every consumer derives from this table:
//!
//! - the signature table loads [`PackageSpec::sig`] (and [`PackageSpec::requires`]) on
//!   `\usepackage` and reports W0003 for a name that is not [`PackageSpec::is_native`];
//! - folio-doc implements exactly the entries with [`PackageSpec::module`]: each is
//!   listed by one of its `packages::MODULES` (its handlers, load hook and layout,
//!   ADR-0008) or is a built-in whose loading only records its options;
//! - the §5.8 splicer executes a package file only if [`execute_policy`] is
//!   [`Execute::IfFound`], which is the policy of every name *not* listed here.
//!
//! The consistency tests at the end of this file check the table.

/// What a manifest entry names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The LaTeX kernel (always loaded).
    Kernel,
    /// A document class (`\documentclass`).
    Class,
    /// A package (`\usepackage`).
    Package,
}

/// Whether the class-author loader (§5.8) may execute the package's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execute {
    /// Never executed: folio implements it natively, or its code is unwanted or far
    /// outside the class-author subset (then it is ignored with W0003).
    Never,
    /// Executed when its file is found (the policy of every unlisted name).
    IfFound,
}

/// A built-in signature file (`signatures/<file>.sig`).
#[derive(Clone, Copy, Debug)]
pub struct Sig {
    /// The file stem (`graphicx` for `graphics` too).
    pub file: &'static str,
    /// The file content.
    pub text: &'static str,
}

/// One package or class.
#[derive(Clone, Copy, Debug)]
pub struct PackageSpec {
    /// The name (`geometry`, `report`).
    pub name: &'static str,
    /// Package, class or kernel.
    pub kind: Kind,
    /// The signature file its commands are declared in, if any.
    pub sig: Option<Sig>,
    /// Packages whose signatures it loads too.
    pub requires: &'static [&'static str],
    /// (option, package): a native package the class or package loads when given the
    /// option (revtex's `amsmath`, `amssymb`); the §5.8 loader adds its `\usepackage`.
    pub option_requires: &'static [(&'static str, &'static str)],
    /// folio-doc implements it (a package module, or class support).
    pub module: bool,
    /// The §5.8 loader policy.
    pub execute: Execute,
}

impl PackageSpec {
    /// The same entry with [`PackageSpec::option_requires`].
    const fn option_requires(mut self, v: &'static [(&'static str, &'static str)]) -> Self {
        self.option_requires = v;
        self
    }

    /// `true` if folio handles it natively: it has a module or a signature file.
    pub const fn is_native(&self) -> bool {
        self.module || self.sig.is_some()
    }
}

macro_rules! sig {
    ($file:literal) => {
        Some(Sig {
            file: $file,
            text: include_str!(concat!("../signatures/", $file, ".sig")),
        })
    };
}

/// A package with a native module and no signature file.
const fn module(name: &'static str) -> PackageSpec {
    PackageSpec {
        name,
        kind: Kind::Package,
        sig: None,
        requires: &[],
        option_requires: &[],
        module: true,
        execute: Execute::Never,
    }
}

/// A package with a native module and a signature file.
const fn native(
    name: &'static str,
    sig: Option<Sig>,
    requires: &'static [&'static str],
) -> PackageSpec {
    PackageSpec {
        name,
        kind: Kind::Package,
        sig,
        requires,
        option_requires: &[],
        module: true,
        execute: Execute::Never,
    }
}

/// A class.
const fn class(
    name: &'static str,
    sig: Option<Sig>,
    requires: &'static [&'static str],
    module: bool,
) -> PackageSpec {
    PackageSpec {
        name,
        kind: Kind::Class,
        sig,
        requires,
        option_requires: &[],
        module,
        execute: Execute::Never,
    }
}

/// A package without a module that is never executed (it is ignored with W0003).
const fn ignored(name: &'static str) -> PackageSpec {
    PackageSpec {
        name,
        kind: Kind::Package,
        sig: None,
        requires: &[],
        option_requires: &[],
        module: false,
        execute: Execute::Never,
    }
}

/// Every package and class folio knows. Names are unique.
pub const PACKAGES: &[PackageSpec] = &[
    PackageSpec {
        name: "kernel",
        kind: Kind::Kernel,
        sig: sig!("kernel"),
        requires: &[],
        option_requires: &[],
        module: false,
        execute: Execute::Never,
    },
    // ---- classes
    class("article", None, &[], true),
    class("report", sig!("report"), &[], true),
    class("book", sig!("book"), &["report"], true),
    class("amsart", sig!("amsart"), &["amsmath", "amsthm"], true),
    // amsproc.cls is amsart with proceedings defaults: laid out as amsart
    class("amsproc", sig!("amsart"), &["amsmath", "amsthm"], true),
    // native conference and journal class modules (folio-doc classes.rs), never executed
    class("IEEEtran", sig!("ieeetran"), &[], true),
    // IEEE variants laid out by the IEEEtran module: ieeeconf.cls (conference
    // proceedings) and ieeecolor.cls (Transactions colour template)
    class("ieeeconf", sig!("ieeetran"), &[], true),
    class("ieeecolor", sig!("ieeetran"), &[], true),
    class(
        "acmart",
        sig!("acmart"),
        &[
            "amsmath",
            "amsfonts",
            "amssymb",
            "graphicx",
            "xcolor",
            "hyperref",
            "natbib",
            "booktabs",
            "geometry",
            "caption",
            "float",
            "microtype",
            "setspace",
        ],
        true,
    ),
    // AAMAS's acmart fork (aamas.cls), laid out as acmart sigconf
    class(
        "aamas",
        sig!("aamas"),
        &[
            "amsmath",
            "amsfonts",
            "amssymb",
            "graphicx",
            "xcolor",
            "hyperref",
            "natbib",
            "booktabs",
            "geometry",
            "caption",
            "float",
            "microtype",
            "setspace",
        ],
        true,
    ),
    class("llncs", sig!("llncs"), &[], true),
    class(
        "elsarticle",
        sig!("elsarticle"),
        &["natbib", "graphicx"],
        true,
    ),
    class("revtex4-2", sig!("revtex"), &["natbib", "graphicx"], true).option_requires(&[
        ("amsmath", "amsmath"),
        ("amssymb", "amssymb"),
        ("amsfonts", "amsfonts"),
    ]),
    // no class support (built as article, DOC_UNKNOWN_CLASS) and never executed
    // beamer: a native class module (folio-doc `beamer/`, ADR-0014), never executed
    class(
        "beamer",
        sig!("beamer"),
        &[
            "hyperref", "xcolor", "graphicx", "amsmath", "amsthm", "amssymb",
        ],
        true,
    ),
    // book-class families (folio-doc packages/bookclass/, SPEC §5.7), laid out as book /
    // report / article plus their own data; never executed
    class("memoir", sig!("memoir"), &["book", "report"], true),
    // tufte-latex (folio-doc packages/tufte.rs): book/article plus the margin layout
    class(
        "tufte-book",
        sig!("tufte"),
        &[
            "book", "report", "natbib", "xcolor", "setspace", "hyperref", "placeins",
        ],
        true,
    ),
    class(
        "tufte-handout",
        sig!("tufte"),
        &["natbib", "xcolor", "setspace", "hyperref", "placeins"],
        true,
    ),
    class("scrbook", sig!("koma"), &["book", "report"], true),
    class("scrreprt", sig!("koma"), &["report"], true),
    class("scrartcl", sig!("koma"), &[], true),
    class("amsbook", sig!("amsbook"), &["report"], true),
    // exam: article plus its question lists (folio-doc packages/exam.rs)
    class("exam", sig!("exam"), &[], true),
    // ---- AMS
    native("amsmath", sig!("amsmath"), &["amstext"]),
    native("amstext", sig!("amstext"), &[]),
    native("amssymb", sig!("amssymb"), &["amsfonts"]),
    native("amsfonts", sig!("amsfonts"), &[]),
    native("amsthm", sig!("amsthm"), &[]),
    native("mathtools", sig!("mathtools"), &["amsmath"]),
    module("amsbsy"),
    module("amsopn"),
    module("amscd"),
    // ---- graphics, colour, boxes
    native("graphicx", sig!("graphicx"), &[]),
    native("graphics", sig!("graphicx"), &[]),
    native("xcolor", sig!("xcolor"), &[]),
    native("color", sig!("xcolor"), &[]),
    native("colortbl", sig!("xcolor"), &["xcolor"]),
    native("tcolorbox", sig!("tcolorbox"), &["xcolor", "graphicx"]),
    native("adjustbox", sig!("adjustbox"), &["graphicx"]),
    native("tikz", sig!("tikz"), &["xcolor", "graphicx"]),
    // ---- links
    native("hyperref", sig!("hyperref"), &["url"]),
    native("url", sig!("url"), &[]),
    module("nameref"),
    native("bookmark", sig!("bookmark"), &["hyperref"]),
    // ocgx2's `ocgcolorlinks`: coloured link text (folio-doc packages/hyperref)
    native("ocgx2", None, &["hyperref"]),
    // ---- floats
    native("wrapfig", sig!("wrapfig"), &[]),
    native("subfigure", sig!("subfigure"), &[]),
    native("algorithm", sig!("algorithm"), &["float"]),
    native("algorithmic", sig!("algorithmic"), &["ifthen"]),
    native("algorithmicx", sig!("algorithmicx"), &["ifthen"]),
    native("algpseudocode", None, &["algorithmicx"]),
    native("algcompatible", None, &["algorithmicx"]),
    native("algorithm2e", sig!("algorithm2e"), &["xspace"]),
    // physics notation: TeX preludes over amsmath (folio-doc packages/physics)
    native("physics", None, &["amsmath"]),
    // soul: TeX preludes, the text without its decoration (folio-doc packages/soul, D-092)
    native("soul", None, &[]),
    native("mathpartir", sig!("mathpartir"), &["amsmath"]),
    module("braket"),
    module("stfloats"),
    native("todonotes", sig!("todonotes"), &["xcolor", "tikz"]),
    native("caption", sig!("caption"), &[]),
    // capt-of: only `\captionof`, which the caption module implements
    native("capt-of", sig!("caption"), &[]),
    native("subcaption", sig!("subcaption"), &["caption"]),
    native("float", sig!("float"), &[]),
    module("subfig"),
    module("afterpage"),
    native("placeins", sig!("placeins"), &[]),
    // double-column floats may take `b` (floats.md §F.9; the page loop reads them)
    native("dblfloatfix", None, &[]),
    native("nextpage", sig!("nextpage"), &[]),
    native("marginnote", sig!("marginnote"), &[]),
    native("glossaries", sig!("glossaries"), &[]),
    native("glossaries-extra", sig!("glossaries"), &["glossaries"]),
    native("acronym", sig!("acronym"), &[]),
    module("flafter"),
    // ---- tables
    native("booktabs", sig!("booktabs"), &[]),
    native("array", sig!("array"), &[]),
    native("tabularx", sig!("tabularx"), &["array"]),
    native("longtable", sig!("longtable"), &[]),
    native("multirow", sig!("multirow"), &[]),
    native("makecell", sig!("makecell"), &[]),
    module("dcolumn"),
    // ---- lists, page style, sectioning, spacing
    native("enumitem", sig!("enumitem"), &[]),
    native("enumerate", sig!("enumerate"), &[]),
    native("geometry", sig!("geometry"), &[]),
    native("fancyhdr", sig!("fancyhdr"), &[]),
    native("titlesec", sig!("titlesec"), &[]),
    native("setspace", sig!("setspace"), &[]),
    native("multicol", sig!("multicol"), &[]),
    module("footmisc"),
    module("parskip"),
    module("ragged2e"),
    module("lastpage"),
    // ---- references, bibliography, index, units
    native("natbib", sig!("natbib"), &[]),
    native("cite", sig!("cite"), &[]),
    // ICML's style: a package module with class data (folio-doc classes.rs, SPEC §5.7)
    native(
        "icml2026",
        sig!("icml"),
        &[
            "fancyhdr",
            "natbib",
            "algorithm",
            "algorithmic",
            "url",
            "caption",
            "xcolor",
        ],
    ),
    native("cleveref", sig!("cleveref"), &[]),
    native("siunitx", sig!("siunitx"), &[]),
    native("makeidx", sig!("makeidx"), &[]),
    native("imakeidx", sig!("imakeidx"), &[]),
    module("fullpage"),
    native("nicefrac", sig!("nicefrac"), &[]),
    // ---- verbatim and code
    native("listings", sig!("listings"), &[]),
    native("comment", sig!("comment"), &[]),
    module("verbatim"),
    // ---- programming
    native("ifthen", sig!("ifthen"), &[]),
    // engine tests: declared booleans set as for pdfTeX (expand/kernel.rs, §4.4)
    module("iftex"),
    module("ifpdf"),
    module("ifxetex"),
    module("ifluatex"),
    // beamer's article mode (ADR-0014): the beamer commands, frames unwrapped
    native("beamerarticle", sig!("beamer"), &["xcolor", "amsthm"]),
    ignored("beamerbasearticle"),
    ignored("pgfpages"),
    module("xparse"),
    native("environ", sig!("environ"), &[]),
    module("calc"),
    // a module (no runtime effect beyond the expander, §4.4) with a signature file
    PackageSpec {
        sig: sig!("etoolbox"),
        ..module("etoolbox")
    },
    module("keyval"),
    PackageSpec {
        sig: sig!("kvoptions"),
        ..module("kvoptions")
    },
    native("xspace", sig!("xspace"), &[]),
    module("fixltx2e"),
    // ---- fonts and encodings
    native("textcomp", sig!("textcomp"), &[]),
    native("babel", sig!("babel"), &[]),
    native("microtype", sig!("microtype"), &[]),
    native("pifont", sig!("pifont"), &[]),
    native("bbm", sig!("bbm"), &[]),
    module("inputenc"),
    module("fontenc"),
    module("lmodern"),
    module("inconsolata"),
    module("beramono"),
    module("upquote"),
    module("csquotes"),
    module("upgreek"),
    native("bm", sig!("bm"), &[]),
    module("latexsym"),
    module("fontawesome"),
    module("eurosym"),
    module("times"),
    module("mathptmx"),
    module("mathptm"),
    module("helvet"),
    module("courier"),
    module("palatino"),
    module("mathpazo"),
    module("newcent"),
    module("bookman"),
    module("charter"),
    module("avant"),
    module("libertine"),
    module("newpxtext"),
    module("newpxmath"),
    module("newtxtext"),
    module("tgpagella"),
    module("tgtermes"),
    module("tgheros"),
    module("tgschola"),
    module("tgbonum"),
    // math font packages (folio-math setups, SPEC §6.5); newtxmath loads amsmath
    native("newtxmath", sig!("mathfonts"), &["amsmath"]),
    native("txfonts", sig!("mathfonts"), &[]),
    native("pxfonts", sig!("mathfonts"), &[]),
    native("kpfonts", sig!("mathfonts"), &[]),
    native("libertinust1math", sig!("mathfonts"), &[]),
    // ---- packages added with `cargo xtask new-package` (ADR-0016); its rows go here
    native("dirtytalk", sig!("dirtytalk"), &[]),
    native("footnote", sig!("footnote"), &[]),
    native("wallpaper", sig!("wallpaper"), &["graphicx"]),
    // biblatex: signatures; the bibliography from the document's `.bbl` (D-211)
    native("biblatex", sig!("biblatex"), &[]),
    // hologo, mflogo: logos without executing the packages (folio-doc packages/logos)
    native("hologo", sig!("logos"), &[]),
    native("mflogo", sig!("logos"), &[]),
    native("blindtext", sig!("blindtext"), &[]),
    native("xy", sig!("xy"), &[]),
    native("aliascnt", sig!("aliascnt"), &[]),
    native("varioref", sig!("varioref"), &[]),
    native("tasks", sig!("tasks"), &[]),
    // ---- never executed: unwanted (line numbers) or far outside the subset (§5.8)
    ignored("lineno"),
    // programming-layer libraries: loading one is silent (the code using them is
    // judged on its own, §5.8)
    module("expl3"),
    ignored("l3keys2e"),
    ignored("pgf"),
    ignored("pgfcore"),
    ignored("pgfkeys"),
    ignored("pgfrcs"),
    ignored("pgfsys"),
    PackageSpec {
        sig: sig!("xkeyval"),
        ..ignored("xkeyval")
    },
    module("kvsetkeys"),
    module("kvdefinekeys"),
    module("ltxcmds"),
    module("infwarerr"),
    module("pdftexcmds"),
    ignored("atbegshi"),
    ignored("everyshi"),
    ignored("eso-pic"),
    ignored("fontawesome5"),
    ignored("pgfplots"),
    ignored("luatex85"),
    ignored("scrlfile"),
    ignored("fix-cm"),
    ignored("logreq"),
    ignored("blx-compat"),
    ignored("biblatex2"),
    ignored("fontspec"),
    ignored("unicode-math"),
    ignored("polyglossia"),
    ignored("luacode"),
    ignored("minted"),
    ignored("fvextra"),
    ignored("fancyvrb"),
    ignored("hyperxmp"),
    ignored("tikzpagenodes"),
    ignored("forest"),
    // accsupp: PDF accessibility (`/ActualText`) only; its `.sty` exceeds the package
    // expansion limits, which dropped every package executed with it (eccv.sty)
    PackageSpec {
        sig: sig!("accsupp"),
        ..ignored("accsupp")
    },
    // axessibility: the math source as PDF `/ActualText`, nothing visible; executing it
    // redefined `equation` and friends (their bodies were read as text)
    ignored("axessibility"),
    // scrlayer-scrpage: KOMA-Script's head and foot fields; executing it exceeded the
    // expansion limits (with cleanthesis.sty, which then lost its colours and fonts). Its
    // `scrheadings`/`scrplain` styles are KOMA-Script's `headings`/`plain`
    PackageSpec {
        sig: sig!("scrlayer-scrpage"),
        ..ignored("scrlayer-scrpage")
    },
    // tocloft: the contents lists' layout; folio sets the lists natively, and executing
    // tocloft's redefined `\tableofcontents`/`\listoffigures` printed their titles twice
    PackageSpec {
        sig: sig!("tocloft"),
        ..ignored("tocloft")
    },
    // silence: filters LaTeX warnings, nothing visible; its `\WarningFilter`s from a
    // style (eccv.sty) blew the expansion limits of the packages executed with it
    PackageSpec {
        sig: sig!("silence"),
        ..ignored("silence")
    },
    ignored("listingsutf8"),
    ignored("pdfpages"),
    ignored("standalone"),
];

/// The manifest entry for `name`.
pub fn lookup(name: &str) -> Option<&'static PackageSpec> {
    PACKAGES.iter().find(|p| p.name == name)
}

/// The §5.8 loader policy for `name`: [`Execute::IfFound`] for unlisted names.
pub fn execute_policy(name: &str) -> Execute {
    lookup(name).map_or(Execute::IfFound, |p| p.execute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_8_manifest_names_are_unique() {
        for (i, p) in PACKAGES.iter().enumerate() {
            assert!(
                PACKAGES[..i].iter().all(|q| q.name != p.name),
                "`{}` is listed twice",
                p.name
            );
        }
    }

    #[test]
    fn s5_8_native_packages_are_never_executed() {
        for p in PACKAGES {
            // a native package is never executed; a listed non-native one is listed
            // only to be ignored (unlisted names are executed)
            assert_eq!(p.execute, Execute::Never, "`{}`", p.name);
            if p.kind == Kind::Package && !p.is_native() {
                assert!(!p.module && p.sig.is_none(), "`{}`", p.name);
            }
        }
        assert_eq!(execute_policy("some-local-package"), Execute::IfFound);
    }

    #[test]
    fn s5_8_requires_name_native_packages() {
        for p in PACKAGES {
            for r in p.requires {
                let q = lookup(r).unwrap_or_else(|| panic!("{} requires unknown {r}", p.name));
                assert!(q.is_native(), "{} requires non-native {r}", p.name);
            }
        }
    }

    #[test]
    fn s5_8_every_sig_file_is_referenced() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("signatures");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .expect("signatures dir")
            .filter_map(|e| {
                let p = e.ok()?.path();
                if p.extension()? != "sig" {
                    return None;
                }
                Some(p.file_stem()?.to_string_lossy().into_owned())
            })
            .collect();
        files.sort();
        for f in &files {
            assert!(
                PACKAGES.iter().any(|p| p.sig.is_some_and(|s| s.file == f)),
                "signatures/{f}.sig is not referenced by the manifest"
            );
        }
        for p in PACKAGES {
            if let Some(s) = p.sig {
                assert!(
                    files.contains(&s.file.to_string()),
                    "{}: no {}.sig",
                    p.name,
                    s.file
                );
            }
        }
    }

    /// SPEC §5.8: every signature file of the manifest parses (a broken file would be
    /// skipped silently when its package is loaded).
    #[test]
    fn s5_8_signature_files_parse() {
        for p in PACKAGES {
            if let Some(s) = &p.sig {
                if let Err(e) = crate::sigtable::parse_sig_file(s.file, s.text) {
                    panic!("{}: {e:?}", s.file);
                }
            }
        }
    }

    #[test]
    fn s5_8_classes_and_kernel() {
        let k: Vec<&str> = PACKAGES
            .iter()
            .filter(|p| p.kind == Kind::Kernel)
            .map(|p| p.name)
            .collect();
        assert_eq!(k, ["kernel"]);
        for c in ["article", "report", "book", "amsart"] {
            assert!(
                lookup(c).is_some_and(|p| p.kind == Kind::Class && p.module),
                "{c}"
            );
        }
    }
}
