//! Native package and class modules (SPEC §5.8, ADR-0002, ADR-0008).
//!
//! A package's *identity* (its name, kind, signature file, requirements and loader
//! policy) is its row in the parse-time manifest, `folio_syntax::manifest`. Its
//! *behaviour* is one `Module` here: a static table that names the manifest entries
//! it implements, its load hook (the `\usepackage` options), the commands and
//! environments it handles, and catch-all hooks for the few modules whose dispatch is
//! not by name (beamer's overlays). Layout hooks are typed document-tree nodes
//! (`Node::Listing`, `Node::TcBox`) whose typesetting lives in the module's directory.
//!
//! `MODULES` is the explicit list of modules. The builder dispatches every command and
//! environment through `dispatch`, a name → handler map built once from it; kernel
//! commands stay in the builder's own match (ADR-0008 item 4). A manifest package with
//! `module: true` that no module lists is a built-in: loading it only records its
//! options. There is no general `.sty` interpretation: a package without a module is
//! executed in the class-author subset ([`splice_packages`], §5.8) when its file is
//! found, and ignored with a warning otherwise.
//!
//! Dispatch is lenient (ADR-0008 item 6): a module's commands work whether or not the
//! document loaded the package, as LaTeX documents often rely on a class or another
//! package loading it.

// Handlers have one fn-pointer signature, so those that write no output still take
// the output `Vec`.
#![allow(clippy::ptr_arg)]

use crate::build::Builder;
use crate::tree::Node;
use folio_diag::Span;
use folio_syntax::ast::{Command, Environment};
use folio_syntax::NodeId;
use std::collections::HashMap;
use std::sync::LazyLock;

pub(crate) mod api;
mod localcopy;
pub(crate) mod siunitx;
mod splice;

pub use siunitx::{format_number, format_unit};
pub use splice::{
    is_native, splice_packages, splice_packages_installed, splice_packages_mapped, SpliceMode,
    SplicedPackage,
};

mod algorithmic;
mod aliascnt;
pub(crate) mod amsart;
pub(crate) mod beamer;
mod blindtext;
pub(crate) mod bookclass;
pub(crate) mod boxes;
mod cleveref;
pub(crate) mod color;
mod dirtytalk;
pub(crate) mod exam;
mod fancyhdr;
mod fonts;
mod footnote;
mod glossaries;
mod graphicx;
mod hyperref;
mod tasks;
mod varioref;
pub(crate) mod xy;
pub(crate) use hyperref::acmart_links;
mod biblatex;
mod icml;
mod language;
pub(crate) mod listings;
mod lists;
mod logos;
mod mathpartir;
mod misc;
mod natbib;
mod page;
mod physics;
pub(crate) mod picture;
mod soul;
mod tables;
pub(crate) mod tikz;
mod titleblock;
mod titlesec;
pub(crate) mod tufte;
mod wallpaper;

/// The modules' typed state, one field per stateful module (ADR-0008 item 3). The
/// builder owns one; handlers reach it as `b.pkg`.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// listings: `\lstset` keys, styles and languages.
    pub(crate) lst: listings::LstState,
    /// tcolorbox/adjustbox/wrapfig/... state.
    pub(crate) boxes: boxes::BoxState,
    /// ICML's author list.
    pub(crate) icml: crate::classes::IcmlState,
    /// beamer's state (in beamer documents and `beamerarticle`).
    pub(crate) beamer: Option<Box<beamer::BeamerState>>,
    /// algorithm/algorithmic(x) state.
    pub(crate) alg: algorithmic::AlgState,
    /// TikZ styles and loop variables.
    pub(crate) tikz: tikz::TikzState,
    /// glossaries/acronym entries.
    pub(crate) gls: glossaries::GlsState,
    /// The exam class's answers flag and question counter.
    pub(crate) exam: exam::ExamState,
    /// The state of every other module, keyed by type ([`api::state`], ADR-0016): a new
    /// module needs no field here.
    pub(crate) ext: api::Ext,
}

/// A command as a handler sees it.
pub(crate) struct Call<'c> {
    /// The AST node of the command.
    pub(crate) id: NodeId,
    /// The command name, without backslash.
    pub(crate) name: &'c str,
    /// The command and its arguments.
    pub(crate) cmd: &'c Command,
    /// The command's source span.
    pub(crate) span: Span,
}

/// An environment as a handler sees it.
pub(crate) struct EnvCall<'c> {
    /// The AST node of the environment.
    pub(crate) id: NodeId,
    /// The environment name (with its `*`).
    pub(crate) name: &'c str,
    /// The environment, its arguments and body.
    pub(crate) env: &'c Environment,
}

// The `Call`/`EnvCall` argument accessors (`arg`, `star`, `text`, `content`, ...) are
// the package-author API: `api.rs`.

/// A `\usepackage` (or a class's `\RequirePackage`) of one of a module's packages.
pub(crate) struct Load<'c> {
    /// The package name.
    pub(crate) name: &'c str,
    /// Its options (`key` or `key=value`).
    pub(crate) options: &'c [String],
    /// The `\usepackage`'s span.
    pub(crate) span: Span,
    /// `true` the first time the package is loaded.
    pub(crate) first: bool,
}

/// A command handler: `true` if it handled the command; `false` passes it on to the
/// next module that claims the name, then to the kernel.
pub(crate) type CmdFn = fn(&mut Builder<'_>, &Call<'_>, &mut Vec<Node>) -> bool;
/// An environment handler, as [`CmdFn`].
pub(crate) type EnvFn = fn(&mut Builder<'_>, &EnvCall<'_>, &mut Vec<Node>) -> bool;
/// A load hook: applies the package's options.
pub(crate) type LoadFn = fn(&mut Builder<'_>, &Load<'_>);

/// One native package or class module: everything folio-doc does for it, in one
/// declaration (ADR-0008).
pub(crate) struct Module {
    /// The manifest entries it implements (packages or classes).
    pub(crate) packages: &'static [&'static str],
    /// Run on every `\usepackage` of one of [`Module::packages`], before its options
    /// are recorded in `Settings::packages`.
    pub(crate) load: Option<LoadFn>,
    /// The commands it handles: (names, handler).
    pub(crate) commands: &'static [(&'static [&'static str], CmdFn)],
    /// The environments it handles: (names, handler).
    pub(crate) environments: &'static [(&'static [&'static str], EnvFn)],
    /// A catch-all command hook, run before any name dispatch (beamer: overlay
    /// specifications on any command). Keep these rare: they run for every command.
    pub(crate) any_command: Option<CmdFn>,
    /// A catch-all environment hook, run before any name dispatch.
    pub(crate) any_environment: Option<EnvFn>,
    /// Environments the document defines through the package (`\newtcolorbox`): asked
    /// after the kernel's user-defined lists and theorems, before name dispatch.
    pub(crate) defined_environment: Option<EnvFn>,
    /// The macro layer of a package as TeX (package name, text): spliced after the
    /// package's `\usepackage` like a package file and executed in the class-author
    /// subset (SPEC §5.8), so the commands it defines can be redefined as in LaTeX.
    pub(crate) preludes: &'static [(&'static str, &'static str)],
    /// The text of the signature file of `packages[0]` (`signatures/<file>.sig`, the
    /// SPEC §3.2 format), when the module owns it: the `.sig` is generated from this
    /// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc s5_8_module_signatures`) and a test
    /// checks they agree (ADR-0016). Empty: the `.sig` file is maintained by hand.
    #[cfg_attr(not(test), allow(dead_code))] // the parser reads the generated `.sig`
    pub(crate) signatures: &'static str,
}

impl Module {
    /// A module that declares nothing (the base of struct-update syntax).
    pub(crate) const EMPTY: Module = Module {
        packages: &[],
        load: None,
        commands: &[],
        environments: &[],
        any_command: None,
        any_environment: None,
        defined_environment: None,
        preludes: &[],
        signatures: "",
    };
}

/// Every module, in precedence order: when two modules claim a name, the earlier one is
/// asked first.
pub(crate) const MODULES: &[&Module] = &[
    &beamer::MODULE,
    &boxes::MODULE,
    &color::MODULE,
    &listings::MODULE,
    &bookclass::MODULE,
    // before natbib (`\cite`) and misc (`\marginnote`): the tufte classes' own forms
    &tufte::MODULE,
    &icml::MODULE,
    &algorithmic::MODULE,
    &amsart::MODULE,
    &titleblock::MODULE,
    &fonts::MODULE,
    &fancyhdr::MODULE,
    &hyperref::MODULE,
    &page::MODULE,
    &language::MODULE,
    &graphicx::MODULE,
    &lists::MODULE,
    &tables::MODULE,
    &tikz::MODULE,
    &misc::MODULE,
    &glossaries::MODULE,
    &picture::MODULE,
    &exam::MODULE,
    // on the package-author API (ADR-0016)
    &natbib::MODULE,
    &cleveref::MODULE,
    &dirtytalk::MODULE,
    &physics::MODULE,
    &soul::MODULE,
    &mathpartir::MODULE,
    &footnote::MODULE,
    &wallpaper::MODULE,
    &biblatex::MODULE,
    &logos::MODULE,
    &blindtext::MODULE,
    &varioref::MODULE,
    &tasks::MODULE,
    &titlesec::MODULE,
    &xy::MODULE,
    &aliascnt::MODULE,
];

/// A handler for commands a module accepts without output.
pub(crate) fn ignore(_: &mut Builder<'_>, _: &Call<'_>, _: &mut Vec<Node>) -> bool {
    true
}

/// The dispatch tables built from [`MODULES`].
pub(crate) struct Dispatch {
    commands: HashMap<&'static str, Vec<CmdFn>>,
    environments: HashMap<&'static str, Vec<EnvFn>>,
    loads: HashMap<&'static str, Vec<LoadFn>>,
    /// The packages some module lists.
    modules: HashMap<&'static str, usize>,
    /// [`Module::any_command`] hooks.
    pub(crate) any_command: Vec<CmdFn>,
    /// [`Module::any_environment`] hooks.
    pub(crate) any_environment: Vec<EnvFn>,
    /// [`Module::defined_environment`] hooks.
    pub(crate) defined_environment: Vec<EnvFn>,
}

impl Dispatch {
    fn new(modules: &[&Module]) -> Dispatch {
        let mut d = Dispatch {
            commands: HashMap::new(),
            environments: HashMap::new(),
            loads: HashMap::new(),
            modules: HashMap::new(),
            any_command: Vec::new(),
            any_environment: Vec::new(),
            defined_environment: Vec::new(),
        };
        for (i, m) in modules.iter().enumerate() {
            for &(names, f) in m.commands {
                for &n in names {
                    d.commands.entry(n).or_default().push(f);
                }
            }
            for &(names, f) in m.environments {
                for &n in names {
                    d.environments.entry(n).or_default().push(f);
                }
            }
            for &p in m.packages {
                d.modules.entry(p).or_insert(i);
                if let Some(f) = m.load {
                    d.loads.entry(p).or_default().push(f);
                }
            }
            d.any_command.extend(m.any_command);
            d.any_environment.extend(m.any_environment);
            d.defined_environment.extend(m.defined_environment);
        }
        d
    }

    /// The handlers of command `name`, in precedence order.
    pub(crate) fn commands(&self, name: &str) -> &[CmdFn] {
        self.commands.get(name).map_or(&[], Vec::as_slice)
    }

    /// The handlers of environment `name`, in precedence order.
    pub(crate) fn environments(&self, name: &str) -> &[EnvFn] {
        self.environments.get(name).map_or(&[], Vec::as_slice)
    }

    /// The load hooks of package `name`.
    pub(crate) fn loads(&self, name: &str) -> &[LoadFn] {
        self.loads.get(name).map_or(&[], Vec::as_slice)
    }
}

/// The dispatch tables (built on first use).
pub(crate) fn dispatch() -> &'static Dispatch {
    static D: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(MODULES));
    &D
}

/// The TeX macro layer a module ships for package `name` ([`Module::preludes`]).
pub(crate) fn prelude(name: &str) -> Option<&'static str> {
    MODULES
        .iter()
        .flat_map(|m| m.preludes.iter())
        .find(|(n, _)| *n == name)
        .map(|&(_, t)| t)
}

/// `true` if folio-doc implements `name` natively: a module lists it, or it is a
/// manifest built-in (`module: true`).
pub fn has_module(name: &str) -> bool {
    dispatch().modules.contains_key(name)
        || folio_syntax::manifest::lookup(name).is_some_and(|p| p.module)
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_syntax::manifest::{lookup, Kind, PACKAGES};

    #[test]
    fn s5_8_registry_knows_corpus_packages() {
        assert!(has_module("geometry") && has_module("hyperref") && has_module("enumitem"));
        assert!(!has_module("pgfplots"));
    }

    /// ADR-0008: every package or class a module lists is a manifest entry with
    /// `module: true`, and at most one module lists it.
    #[test]
    fn s5_8_modules_match_the_manifest() {
        let mut seen: Vec<&str> = Vec::new();
        for m in MODULES {
            for &p in m.packages {
                let spec = lookup(p).unwrap_or_else(|| panic!("module for unknown `{p}`"));
                assert!(
                    spec.module,
                    "`{p}` has a module but the manifest says `module: false`"
                );
                assert!(spec.kind != Kind::Kernel, "{p}");
                assert!(!seen.contains(&p), "`{p}` is listed by two modules");
                seen.push(p);
            }
        }
        for p in PACKAGES {
            assert_eq!(has_module(p.name), p.module, "{}", p.name);
        }
        // native names are never executed by the class-author loader
        assert!(is_native("tcolorbox") && is_native("lineno") && is_native("memoir"));
        assert!(!is_native("neurips_2026"));
    }

    /// ADR-0008: a module's tables name each command and environment once (two
    /// modules may claim a name; their order in [`MODULES`] decides).
    #[test]
    fn s5_8_module_tables_have_no_duplicates() {
        for m in MODULES {
            let mut cmds: Vec<&str> = m
                .commands
                .iter()
                .flat_map(|c| c.0.iter().copied())
                .collect();
            let n = cmds.len();
            cmds.sort_unstable();
            cmds.dedup();
            assert_eq!(cmds.len(), n, "{:?}: a command is listed twice", m.packages);
            let mut envs: Vec<&str> = m
                .environments
                .iter()
                .flat_map(|c| c.0.iter().copied())
                .collect();
            let n = envs.len();
            envs.sort_unstable();
            envs.dedup();
            assert_eq!(
                envs.len(),
                n,
                "{:?}: an environment is listed twice",
                m.packages
            );
        }
    }

    /// ADR-0008: module commands are dispatched before the kernel's name tests (font
    /// commands, accents, symbols, `\hspace` aliases), so a module must not claim one
    /// of their names; it would shadow the kernel silently.
    #[test]
    fn s5_8_modules_do_not_shadow_kernel_tests() {
        for m in MODULES {
            for &(names, _) in m.commands {
                for &n in names {
                    assert!(
                        !crate::build::kernel_claims(n),
                        "{:?} claims `\\{n}`, which the kernel handles",
                        m.packages
                    );
                }
            }
        }
    }

    /// ADR-0016: a module that owns its signatures (`Module::signatures`) agrees with the
    /// `.sig` file the parser loads; `FOLIO_REGEN_SIGS=1` regenerates the file.
    #[test]
    fn s5_8_module_signatures_are_generated() {
        let regen = std::env::var_os("FOLIO_REGEN_SIGS").is_some_and(|v| v == "1");
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../folio-syntax/signatures");
        let mut stale = Vec::new();
        for m in MODULES.iter().filter(|m| !m.signatures.is_empty()) {
            let p = m.packages[0];
            let sig = lookup(p)
                .and_then(|s| s.sig)
                .unwrap_or_else(|| panic!("`{p}` declares signatures but has no manifest `sig!`"));
            if let Err(e) = folio_syntax::sigtable::parse_sig_file(sig.file, m.signatures) {
                panic!("{p}: {e:?}");
            }
            if sig.text != m.signatures {
                if regen {
                    std::fs::write(dir.join(format!("{}.sig", sig.file)), m.signatures)
                        .expect("write .sig");
                } else {
                    stale.push(sig.file);
                }
            }
        }
        assert!(
            stale.is_empty(),
            "signatures/{stale:?}.sig differ from their modules' `signatures`: run \
             FOLIO_REGEN_SIGS=1 cargo test -p folio-doc s5_8_module_signatures (then rebuild)"
        );
    }

    /// ADR-0016: every command a module handles has a signature where the parser looks
    /// (the kernel, the module's packages' `.sig` files and what they require, or a
    /// definition in `Module::preludes`): otherwise its arguments are parsed greedily
    /// (§3.3) and the handler sees the wrong ones.
    #[test]
    fn s5_8_module_commands_have_signatures() {
        let mut missing = Vec::new();
        for m in MODULES {
            let mut t = folio_syntax::SignatureTable::kernel();
            for p in m.packages {
                t.load_package(p);
            }
            for &(names, _) in m.commands {
                for &n in names {
                    if t.command(n).is_none()
                        && !m.preludes.iter().any(|(_, t)| defines(t, n))
                        && !KNOWN_UNDECLARED.contains(&n)
                    {
                        missing.push(format!("{:?}: \\{n}", m.packages));
                    }
                }
            }
            for &(names, _) in m.environments {
                for &n in names {
                    if t.environment(n).is_none() && !KNOWN_UNDECLARED.contains(&n) {
                        missing.push(format!("{:?}: {{{n}}}", m.packages));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "no signature for: {missing:#?}");
    }

    /// Names some module handles without a signature (taken as they are; listed so a new
    /// one is a decision, not an accident). The boxes module's pgf/tikz key commands take
    /// one greedy `{..}` (§3.3), which is what they need; `\listofalgorithms` takes none.
    const KNOWN_UNDECLARED: &[&str] = &[
        "usetikzlibrary",
        "usepgflibrary",
        "tikzset",
        "pgfkeys",
        "listofalgorithms",
        // found by this test: `algorithm.sig` declares `{algorithm}` only, so the `[h]`
        // of `\begin{algorithm*}[h]` is not an argument (left to the algorithm module)
        "algorithm*",
    ];

    /// `true` if TeX source `latex` defines command `name` (`\newcommand{\name}`,
    /// `\newcommand\name`, `\def\name`, `\NewDocumentCommand\name`, ...).
    fn defines(latex: &str, name: &str) -> bool {
        [
            "newcommand",
            "renewcommand",
            "providecommand",
            "DeclareRobustCommand",
            "def",
            "NewDocumentCommand",
            "DeclareDocumentCommand",
        ]
        .iter()
        .any(|d| {
            latex.contains(&format!("\\{d}{{\\{name}}}"))
                || latex.contains(&format!("\\{d}\\{name}{{"))
                || latex.contains(&format!("\\{d}\\{name}["))
                || latex.contains(&format!("\\{d}*{{\\{name}}}"))
        })
    }
}
