//! The macro expander (SPEC §4): parsed [`Ast`] → expanded [`Ast`].
//!
//! Macros are AST templates (§4.2): a call is replaced by its body, with each `#n`
//! replaced by the n-th argument's nodes. Arguments are substituted unexpanded and the
//! result is expanded again (like TeX's rescanning, but on trees). Each argument keeps
//! the environment of its call site, so nested definitions and `##n` work as closures.
//!
//! Scoping (§4.3) mirrors the parser: groups, environments, math, alignment cells and the
//! arguments of non-transparent commands open a scope; `\global`/`\gdef` define
//! document-wide.
//!
//! The expander also
//! - evaluates the §4.4 conditionals it can decide (`\newif` booleans, `\iftrue`,
//!   `\iffalse`, `\ifthenelse` on literal text/booleans, `\IfBooleanTF`, `\IfValueTF`);
//!   others stay in the tree for the document stage;
//! - turns `\newlength`, `\setlength`, `\setcounter`, ... into [`NodeKind::Assignment`]s
//!   (§4.5; evaluated in P3);
//! - expands user environments, splicing the body into what the begin code leaves open
//!   (D-002).
//!
//! The output keeps [`NodeKind::Definition`] and [`NodeKind::Let`] nodes (inert) so that
//! the document stage can see redefinitions of built-ins such as `\thesection`.

mod cond;
mod etoolbox;
mod glue;
mod kernel;
mod package;
mod prim;

use crate::ast::{
    Arg, ArgShape, ArgValue, AssignOp, AssignValue, Assignment, Ast, Command, Conditional,
    Definition, Environment, LeftRight, LetTarget, Math, NodeId, NodeKind, Row, Scripts, Sym,
    UnknownUse, UnsupportedHit,
};
use crate::signature::{ArgKind, Signature};
use crate::sigtable::{CondKind, DefForm, FxHashMap};
use folio_diag::{codes, DiagSink, Diagnostic, Span};
use std::rc::Rc;

/// A file-existence test: `true` if the named file can be found.
pub type FileTest = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Answers `\IfFileExists` (§4.4).
#[derive(Clone, Default)]
pub struct FileOracle(pub Option<FileTest>);

impl std::fmt::Debug for FileOracle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "FileOracle(..)"
        } else {
            "FileOracle(None)"
        })
    }
}

/// Options for [`expand_with`].
#[derive(Clone, Debug)]
pub struct ExpandOptions {
    /// Maximum macro expansion depth (§4.2: 1000).
    pub recursion_limit: u32,
    /// Maximum number of output nodes before expansion stops.
    pub node_budget: usize,
    /// File lookup for `\IfFileExists`; without one every file is missing.
    pub file_exists: FileOracle,
    /// Stop expanding at the first recursion-limit or budget error (`E0203`, `E0204`):
    /// for an attempt the caller discards when one occurs (SPEC §5.8, executed packages).
    pub stop_at_limit: bool,
}

impl Default for ExpandOptions {
    fn default() -> Self {
        ExpandOptions {
            recursion_limit: 1000,
            node_budget: 4_000_000,
            file_exists: FileOracle::default(),
            stop_at_limit: false,
        }
    }
}

/// The result of expansion.
#[derive(Clone, Debug)]
pub struct Expansion {
    /// The expanded AST, ready for the document-model builder (P3).
    pub ast: Ast,
    /// `true` if any §9.3 unsupported construct was found: with `--fallback=auto` the
    /// document should be compiled with the external fallback engine (pdflatex) instead.
    pub needs_fallback: bool,
    /// All unsupported constructs (from parsing and expansion), in order found.
    pub unsupported: Vec<UnsupportedHit>,
    /// Unknown commands, including those only seen inside expanded macro bodies.
    pub unknown_commands: Vec<UnknownUse>,
    /// The document class that takes effect (SPEC §9.3): the first `\documentclass`
    /// (or `\LoadClass`) expanded, with the executed class files it was reached from.
    pub document_class: Option<DocumentClass>,
    /// When a limit error stopped the expansion ([`ExpandOptions::stop_at_limit`]): the
    /// byte offset in the source up to which its text decided the expansion, the end of
    /// the top-level node after the first one not taken (a command may have looked at
    /// that one, whose parse may look at the next). A text equal up to there expands to
    /// the same error.
    pub stopped_at: Option<u32>,
}

/// The document class that takes effect, as the expander met it (SPEC §5.8, §9.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentClass {
    /// The class name: a native class, or one whose file was not executed.
    pub name: String,
    /// The executed class files (§5.8) whose `\LoadClass` led to it, outermost first
    /// (`["moderncv"]` for `\documentclass{moderncv}` loading `article`); empty when the
    /// document names the class directly.
    pub within: Vec<String>,
}

/// Expands with the default options.
pub fn expand(ast: &Ast, sink: &mut DiagSink) -> Expansion {
    expand_with(ast, ExpandOptions::default(), sink)
}

/// The stack the expander runs on. Expansion recurses a few frames per macro level and
/// is bounded by [`ExpandOptions::recursion_limit`] (1000 by default), so it must not
/// depend on the caller's stack (2 MiB on a test thread, less in a debug build's
/// terms): the limit has to be reached, and reported as E0203, before the stack ends.
/// The size is reserved, not committed; only the pages used count towards RSS.
const EXPAND_STACK: usize = 256 << 20;

/// Expands `ast`, reporting into `sink`. Runs on a thread of its own with a 256 MiB
/// stack (reserved, not committed), joined before returning, so deep macro recursion
/// reaches the recursion limit (E0203) instead of the end of the caller's stack.
pub fn expand_with(ast: &Ast, options: ExpandOptions, sink: &mut DiagSink) -> Expansion {
    let mut opts = Some(options);
    let done = std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .name("folio-expand".into())
            .stack_size(EXPAND_STACK)
            .spawn_scoped(scope, || {
                expand_here(ast, opts.take().unwrap_or_default(), &mut *sink)
            });
        // no thread (resource limits): expand on the caller's stack below
        spawned
            .ok()
            .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
    });
    done.unwrap_or_else(|| expand_here(ast, opts.take().unwrap_or_default(), sink))
}

/// Expands a small snippet the caller built itself (a list label, a caption template) on
/// the current thread's stack, without [`expand_with`]'s thread. Only for text whose
/// macro recursion the caller bounds: a document goes through [`expand_with`].
pub fn expand_snippet(ast: &Ast, sink: &mut DiagSink) -> Expansion {
    expand_here(ast, ExpandOptions::default(), sink)
}

/// [`expand_with`] on the current thread's stack.
fn expand_here(ast: &Ast, options: ExpandOptions, sink: &mut DiagSink) -> Expansion {
    let mut out = Ast::new(ast.file);
    out.interner = ast.interner.clone();
    out.stats = ast.stats.clone();
    let mut ex = Expander {
        src: ast,
        out,
        opts: options,
        frames: vec![Frame::default()],
        begingroups: Vec::new(),
        budget_used: 0,
        budget_reported: false,
        stopped: false,
        root_stack: false,
        root_left: None,
        recursion_reported: false,
        nesting: 0,
        nesting_reported: false,
        pending_global: false,
        region_closed: false,
        unknown_seen: ast.stats.unknown_commands.iter().map(|u| u.name).collect(),
        diags: Vec::new(),
        sigs: crate::sigtable::SignatureTable::kernel(),
        declared: std::collections::HashSet::new(),
        loaded: Vec::new(),
        load_options: FxHashMap::default(),
        at_begin: Vec::new(),
        at_end: Vec::new(),
        in_document: false,
        pkgs: Vec::new(),
        passed: FxHashMap::default(),
        class_options: Vec::new(),
        pkg_budget_used: 0,
        cur_pkg: false,
        pkg_macro_used: 0,
        pkg_regions: Vec::new(),
        pkg_open: Vec::new(),
        pkg_out: Vec::new(),
        pkg_bytes: 0,
        counter_vals: FxHashMap::default(),
        float_prologue: FxHashMap::default(),
        env_hooks: FxHashMap::default(),
        echo: None,
        document_class: None,
        deferred: FxHashMap::default(),
    };
    // SPEC §9.3: constructs in macro bodies count only once a body is expanded
    let (deferred, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut ex.out.stats.unsupported)
        .into_iter()
        .partition(|u| u.deferred);
    ex.out.stats.unsupported = kept;
    for u in deferred {
        ex.deferred
            .insert((u.span.file, u.span.start), (u.kind, u.name));
    }
    ex.seed_constants();
    let mut root = Vec::new();
    let children = ast.root_children().to_vec();
    let stack: Vec<Item> = children
        .iter()
        .rev()
        .map(|&i| Item::Node(i, None, Ctxt::top()))
        .collect();
    ex.root_stack = true;
    ex.run_stack(stack, false, &mut root);
    let stopped_at = ex.stopped.then(|| {
        // the top-level nodes the expansion took are those before the first one left;
        // the text up to the end of the one after it decides how that one parses
        let first = ex.root_left.as_ref().and_then(|l| {
            let ids: std::collections::HashSet<NodeId> = l.iter().copied().collect();
            children.iter().position(|i| ids.contains(i))
        });
        first
            .and_then(|k| children.get(k + 1))
            .map_or(ast.span(ast.root).end, |&i| ast.span(i).end)
    });
    let root_id = ex.out.root;
    ex.out.node_mut(root_id).kind = NodeKind::Root(root);
    ex.out.node_mut(root_id).span = ast.span(ast.root);
    ex.out.shrink_to_fit();
    sink.extend(ex.diags);
    let mut bools: Vec<(String, bool)> = Vec::new();
    for f in &ex.frames {
        for (k, v) in &f.bools {
            let n = ex.out.str(*k);
            let n = n.strip_prefix("if").unwrap_or(n).to_owned();
            match bools.iter_mut().find(|(m, _)| *m == n) {
                Some(e) => e.1 = *v,
                None => bools.push((n, *v)),
            }
        }
    }
    bools.sort();
    ex.out.stats.booleans = bools;
    let unsupported = ex.out.stats.unsupported.clone();
    Expansion {
        // constructs skipped inside executed packages never need the fallback (§5.8)
        needs_fallback: unsupported.iter().any(|u| u.package.is_none()),
        unsupported,
        unknown_commands: ex.out.stats.unknown_commands.clone(),
        document_class: ex.document_class,
        stopped_at,
        ast: ex.out,
    }
}

type EnvRef = Option<Rc<Bind>>;

/// Argument bindings of one macro activation, chained to the definition's closure.
#[derive(Debug)]
struct Bind {
    args: Vec<Bound>,
    parent: EnvRef,
    level: u8,
}

#[derive(Clone, Debug)]
enum Bound {
    Nodes(Vec<NodeId>, EnvRef),
    Bool(bool),
    Absent,
    Verb(Sym),
}

#[derive(Debug)]
struct MacroDef {
    sig: Signature,
    defaults: Vec<Option<Vec<NodeId>>>,
    body: Vec<NodeId>,
    math_body: Option<Vec<NodeId>>,
    closure: EnvRef,
    level: u8,
    /// Code appended by `\g@addto@macro`, each part with its own environment.
    extra: Vec<(Vec<NodeId>, EnvRef)>,
}

#[derive(Debug)]
struct EnvDef {
    sig: Signature,
    defaults: Vec<Option<Vec<NodeId>>>,
    begin: Vec<NodeId>,
    end: Vec<NodeId>,
    closure: EnvRef,
    level: u8,
}

#[derive(Clone, Debug)]
enum Meaning {
    Macro(Rc<MacroDef>),
    Alias(Sym),
    Char(char),
    /// Expands to fixed text (`\p@` → `pt`, `\CurrentOption`).
    Text(String),
    MathOp {
        body: Vec<NodeId>,
        star: bool,
    },
}

#[derive(Debug, Default)]
struct Frame {
    cmds: FxHashMap<Sym, Meaning>,
    envs: FxHashMap<Sym, Option<Rc<EnvDef>>>,
    bools: FxHashMap<Sym, bool>,
}

/// Per-item context: macro depth, outermost call site, call chain (for errors).
#[derive(Clone, Debug)]
struct Ctxt {
    depth: u32,
    origin: Option<Span>,
    chain: Option<Rc<Call>>,
    /// Inside a macro or environment that an executed package defined (§5.8).
    pkg: bool,
}

#[derive(Debug)]
struct Call {
    name: Sym,
    parent: Option<Rc<Call>>,
}

impl Ctxt {
    fn top() -> Ctxt {
        Ctxt {
            depth: 0,
            origin: None,
            chain: None,
            pkg: false,
        }
    }
}

enum Item {
    Node(NodeId, EnvRef, Ctxt),
    /// A greedy argument that a macro's signature did not consume: re-emitted as content.
    Leftover(Box<Arg>, EnvRef, Ctxt),
    /// Synthetic text (the rest of a text node after `\@ifstar` took the `*`).
    Text(Sym, Span, Ctxt),
}

/// A hook collected by `\AtBeginDocument`/`\AtEndDocument`.
/// The package (§5.8) whose code registered it, if any.
type Hook = (Vec<NodeId>, EnvRef, Ctxt, Option<Sym>);

/// Counter names (`c@x`, `\thex`) LaTeX's `article` defines.
/// The counters of the kernel and `article`, declared in every expansion.
const ARTICLE_COUNTERS: &[&str] = &[
    "part",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "subparagraph",
    "page",
    "equation",
    "figure",
    "table",
    "footnote",
    "mpfootnote",
    "enumi",
    "enumii",
    "enumiii",
    "enumiv",
];

const MAX_NESTING: u32 = 300;
/// Recursion limit inside executed package code (§5.8).
const PKG_RECURSION_LIMIT: u32 = 200;
/// Output nodes executed package code may produce (§5.8).
const PKG_NODE_BUDGET: usize = 200_000;
/// Nodes package-defined macros may produce in the document, per byte of executed
/// package source, at least [`PKG_MACRO_MIN`] and at most [`PKG_NODE_BUDGET`] (§5.8).
const PKG_NODES_PER_BYTE: usize = 4;
/// See [`PKG_NODES_PER_BYTE`].
const PKG_MACRO_MIN: usize = 50_000;

#[allow(clippy::struct_excessive_bools)] // independent "reported once" flags
struct Expander<'a> {
    src: &'a Ast,
    out: Ast,
    opts: ExpandOptions,
    frames: Vec<Frame>,
    /// The frame depths at the `\begingroup`s of package code still open (§5.8): their
    /// `\endgroup` ends the definitions made since.
    begingroups: Vec<usize>,
    budget_used: usize,
    budget_reported: bool,
    /// A limit error ended the expansion ([`ExpandOptions::stop_at_limit`]).
    stopped: bool,
    /// The next [`Self::run_stack`] is the top level's ([`Expansion::stopped_at`]).
    root_stack: bool,
    /// The nodes left on the top level's stack when the expansion stopped.
    root_left: Option<Vec<NodeId>>,
    recursion_reported: bool,
    nesting: u32,
    nesting_reported: bool,
    pending_global: bool,
    /// [`Expander::close_region`] closed an opener region (read by `run_stack`).
    region_closed: bool,
    unknown_seen: std::collections::HashSet<Sym>,
    diags: Vec<Diagnostic>,
    /// Built-in signatures: the kernel plus the files of the loaded packages (§4.4).
    sigs: crate::sigtable::SignatureTable,
    /// Counters (`c@x`, `thex`) and lengths declared so far, besides
    /// [`ARTICLE_COUNTERS`] ([`Expander::is_declared`]).
    declared: std::collections::HashSet<String>,
    /// Classes and packages loaded so far (`\@ifpackageloaded`).
    loaded: Vec<String>,
    /// The options each package or class was loaded with (`\@ifpackagewith`).
    load_options: FxHashMap<String, Vec<String>>,
    at_begin: Vec<Hook>,
    at_end: Vec<Hook>,
    in_document: bool,
    /// Executed packages being expanded (§5.8), innermost last.
    pkgs: Vec<package::PkgFrame>,
    /// `\PassOptionsToPackage` options per package.
    passed: FxHashMap<String, Vec<String>>,
    /// The `\documentclass` options (global options for `\ProcessOptions`).
    class_options: Vec<String>,
    /// The class that takes effect ([`Expansion::document_class`]).
    document_class: Option<DocumentClass>,
    /// Nodes produced while executing package code.
    pkg_budget_used: usize,
    /// The item being expanded comes from a package-defined macro (§5.8).
    cur_pkg: bool,
    /// Nodes produced by package-defined macros in the document.
    pkg_macro_used: usize,
    /// Source ranges of executed package regions (closed ones), and the open ones'
    /// starts.
    pkg_regions: Vec<(u32, u32)>,
    pkg_open: Vec<u32>,
    /// Per open region: the length of its output list when it started (§5.8: a region
    /// executed inside the document typesets nothing itself).
    pkg_out: Vec<usize>,
    /// Total source bytes of executed packages.
    pkg_bytes: usize,
    /// Counter values as far as literal assignments decide them (for `\ifcsname`).
    counter_vals: FxHashMap<String, i64>,
    /// The begin code before `\@float` of a native float environment redefined around it
    /// (`\renewenvironment{table}{\setlength..\@float{table}}`): run at the start of
    /// every such float's body (§5.8).
    float_prologue: FxHashMap<Sym, Vec<NodeId>>,
    /// etoolbox's `\AtBeginEnvironment`/`\AtEndEnvironment` code per environment
    /// (`false`: begin, `true`: end), with the closure it was given in (§4.4).
    env_hooks: FxHashMap<(Sym, bool), Vec<EnvHook>>,
    /// The §9.3 constructs found in macro bodies, by the start of their node: reported
    /// the first time the node is expanded outside package code (SPEC §9.3).
    deferred: FxHashMap<(folio_diag::FileId, u32), (crate::sigtable::Unsupported, Sym)>,
    /// While the end code of an environment that writes its verbatim body to a file
    /// runs (D-082): the body, which `\verbatiminput` and `\input` read back.
    echo: Option<Echo>,
}

/// The body of an `Echo` environment (D-082), as the file its end code reads.
#[derive(Clone)]
struct Echo {
    /// The [`NodeKind::VerbatimText`] node (source AST).
    verb: NodeId,
    /// The body parsed as material (source AST).
    parsed: Vec<NodeId>,
    /// The scope of the use.
    env: EnvRef,
}

/// Environment-hook code with the closure it was given in.
type EnvHook = (Vec<NodeId>, EnvRef);

fn shape_matches(kind: &ArgKind, shape: ArgShape) -> bool {
    matches!(
        (kind, shape),
        (
            ArgKind::Mandatory | ArgKind::OptionalGroup { .. },
            ArgShape::Brace
        ) | (ArgKind::Optional { .. }, ArgShape::Bracket)
            | (ArgKind::Star, ArgShape::Star)
            | (ArgKind::Token(_), ArgShape::Token(_))
            | (ArgKind::Delimited { .. }, ArgShape::Delimited(..))
            | (ArgKind::Embellishment { .. }, ArgShape::Embellishment(_))
            | (ArgKind::Verbatim, ArgShape::Verbatim(_))
            | (ArgKind::Until { .. }, ArgShape::Until)
    )
}

impl Expander<'_> {
    // ---- scopes -----------------------------------------------------------------------

    fn push_scope(&mut self) {
        self.frames.push(Frame::default());
    }

    fn pop_scope(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    fn lookup(&self, name: Sym) -> Option<&Meaning> {
        self.frames.iter().rev().find_map(|f| f.cmds.get(&name))
    }

    fn lookup_env(&self, name: Sym) -> Option<Rc<EnvDef>> {
        for f in self.frames.iter().rev() {
            if let Some(e) = f.envs.get(&name) {
                return e.clone();
            }
        }
        None
    }

    fn lookup_bool(&self, name: Sym) -> Option<bool> {
        self.frames
            .iter()
            .rev()
            .find_map(|f| f.bools.get(&name).copied())
    }

    /// Whether counter or length `name` (`c@x`, `thex`, a length) is declared.
    fn is_declared(&self, name: &str) -> bool {
        self.declared.contains(name)
            || name
                .strip_prefix("c@")
                .or_else(|| name.strip_prefix("the"))
                .is_some_and(|c| ARTICLE_COUNTERS.contains(&c))
    }

    fn define(&mut self, name: Sym, m: Meaning, global: bool) {
        if global {
            for f in &mut self.frames[1..] {
                f.cmds.remove(&name);
            }
            self.frames[0].cmds.insert(name, m);
        } else if let Some(f) = self.frames.last_mut() {
            f.cmds.insert(name, m);
        }
    }

    fn define_env(&mut self, name: Sym, d: Option<Rc<EnvDef>>, global: bool) {
        if global {
            for f in &mut self.frames[1..] {
                f.envs.remove(&name);
            }
            self.frames[0].envs.insert(name, d);
        } else if let Some(f) = self.frames.last_mut() {
            f.envs.insert(name, d);
        }
    }

    fn set_bool(&mut self, name: Sym, v: bool, global: bool) {
        if global {
            for f in &mut self.frames[1..] {
                f.bools.remove(&name);
            }
            self.frames[0].bools.insert(name, v);
        } else if let Some(f) = self.frames.last_mut() {
            f.bools.insert(name, v);
        }
    }

    // ---- output -----------------------------------------------------------------------

    fn emit_node(&mut self, kind: NodeKind, span: Span, origin: Option<Span>) -> NodeId {
        self.budget_used += 1;
        if !self.pkgs.is_empty() {
            self.pkg_budget_used += 1;
        } else if self.cur_pkg {
            self.pkg_macro_used += 1;
        }
        self.out.push_with_origin(kind, span, origin)
    }

    /// `true` if `body` was written inside an executed package region (§5.8).
    /// `true` if `span` lies in the source of an executed package (§5.8).
    fn in_package_source(&self, span: Span) -> bool {
        let at = span.start;
        self.pkg_regions.iter().any(|&(a, b)| a <= at && at < b)
            || self.pkg_open.iter().any(|&a| a <= at)
    }

    fn is_package_code(&self, body: &[NodeId]) -> bool {
        if self.pkg_regions.is_empty() && self.pkg_open.is_empty() {
            return false;
        }
        let Some(&first) = body.first() else {
            return false;
        };
        let at = self.src.span(first).start;
        self.pkg_regions.iter().any(|&(a, b)| a <= at && at < b)
            || self.pkg_open.iter().any(|&a| a <= at)
    }

    /// The nodes package-defined macros may produce in the document: proportional to
    /// the executed source (§5.8), so a package the subset cannot run fails fast.
    fn pkg_macro_budget(&self) -> usize {
        (self.pkg_bytes.saturating_mul(PKG_NODES_PER_BYTE)).clamp(PKG_MACRO_MIN, PKG_NODE_BUDGET)
    }

    /// The recursion limit: smaller in package code and package-defined macros (§5.8),
    /// so that a package the subset cannot run is detected quickly.
    fn recursion_limit(&self) -> u32 {
        if self.pkgs.is_empty() && !self.cur_pkg {
            self.opts.recursion_limit
        } else {
            self.opts.recursion_limit.min(PKG_RECURSION_LIMIT)
        }
    }

    fn over_budget(&mut self, span: Span) -> bool {
        if self.budget_used <= self.opts.node_budget
            && (self.pkgs.is_empty() || self.pkg_budget_used <= PKG_NODE_BUDGET)
            && self.pkg_macro_used <= self.pkg_macro_budget()
        {
            return false;
        }
        if !self.budget_reported {
            self.budget_reported = true;
            self.stopped = self.opts.stop_at_limit;
            self.diags.push(
                Diagnostic::new(codes::EXPANSION_BUDGET, "expansion budget exceeded").with_primary(
                    span,
                    format!("more than {} nodes produced", self.opts.node_budget),
                ),
            );
        }
        true
    }

    fn enter(&mut self, span: Span) -> bool {
        if self.nesting >= MAX_NESTING {
            if !self.nesting_reported {
                self.nesting_reported = true;
                self.diags.push(
                    Diagnostic::new(codes::NESTING_TOO_DEEP, "expansion nests too deeply")
                        .with_primary(
                            span,
                            format!("more than {MAX_NESTING} nested groups after expansion"),
                        ),
                );
            }
            return false;
        }
        self.nesting += 1;
        true
    }

    fn leave(&mut self) {
        self.nesting = self.nesting.saturating_sub(1);
    }

    fn sym(&mut self, s: &str) -> Sym {
        self.out.intern(s)
    }

    // ---- copying (no expansion) -------------------------------------------------------

    fn copy_list(&mut self, ids: &[NodeId], origin: Option<Span>) -> Vec<NodeId> {
        ids.iter().map(|&i| self.copy_node(i, origin)).collect()
    }

    fn copy_opt(&mut self, ids: Option<&Vec<NodeId>>, origin: Option<Span>) -> Option<Vec<NodeId>> {
        ids.map(|v| self.copy_list(v, origin))
    }

    fn copy_args(&mut self, args: &[Arg], origin: Option<Span>) -> Vec<Arg> {
        args.iter()
            .map(|a| {
                let value = match &a.value {
                    ArgValue::Nodes(n) => ArgValue::Nodes(self.copy_list(n, origin)),
                    v => v.clone(),
                };
                Arg { value, ..a.clone() }
            })
            .collect()
    }

    /// Deep copy of an input subtree into the output arena.
    #[allow(clippy::too_many_lines)] // one arm per node kind
    fn copy_node(&mut self, id: NodeId, origin: Option<Span>) -> NodeId {
        let node = self.src.node(id);
        let span = node.span;
        let origin = origin.or(node.origin);
        let kind = match &node.kind {
            NodeKind::Root(c) => NodeKind::Root(self.copy_list(c, origin)),
            NodeKind::Group(c) => NodeKind::Group(self.copy_list(c, origin)),
            NodeKind::Rows(c) => NodeKind::Rows(self.copy_list(c, origin)),
            NodeKind::Cell(c) => NodeKind::Cell(self.copy_list(c, origin)),
            // the fields spelled out: `..c.clone()` would copy the lists replaced here
            NodeKind::Command(c) => NodeKind::Command(Box::new(Command {
                name: c.name,
                args: self.copy_args(&c.args, origin),
                known: c.known,
                transparent: c.transparent,
            })),
            NodeKind::Environment(e) => {
                let args = self.copy_args(&e.args, origin);
                let body = self.copy_list(&e.body, origin);
                NodeKind::Environment(Box::new(Environment {
                    name: e.name,
                    args,
                    body,
                    math: e.math,
                    known: e.known,
                    begin_span: e.begin_span,
                    end_span: e.end_span,
                    dangling: e.dangling,
                }))
            }
            NodeKind::Math(m) => NodeKind::Math(Box::new(Math {
                delim: m.delim,
                body: self.copy_list(&m.body, origin),
                dangling: m.dangling,
            })),
            NodeKind::Row(r) => {
                let cells = self.copy_list(&r.cells, origin);
                let end = r.end.map(|e| self.copy_node(e, origin));
                NodeKind::Row(Box::new(Row { cells, end }))
            }
            NodeKind::Scripts(s) => {
                let base = s.base.map(|b| self.copy_node(b, origin));
                let sup = self.copy_opt(s.sup.as_ref(), origin);
                let sub = self.copy_opt(s.sub.as_ref(), origin);
                NodeKind::Scripts(Box::new(Scripts {
                    base,
                    sup,
                    sub,
                    ..(**s).clone()
                }))
            }
            NodeKind::LeftRight(l) => {
                let segments = l
                    .segments
                    .iter()
                    .map(|s| self.copy_list(s, origin))
                    .collect();
                NodeKind::LeftRight(Box::new(LeftRight {
                    segments,
                    ..(**l).clone()
                }))
            }
            NodeKind::Conditional(c) => {
                let branches = c
                    .branches
                    .iter()
                    .map(|b| self.copy_list(b, origin))
                    .collect();
                let else_branch = self.copy_opt(c.else_branch.as_ref(), origin);
                // the test too: ids of the source tree must not leak into the output
                // (they would alias unrelated output nodes, even into a cycle)
                let test = self.copy_list(&c.test, origin);
                NodeKind::Conditional(Box::new(Conditional {
                    test,
                    branches,
                    else_branch,
                    ..(**c).clone()
                }))
            }
            NodeKind::Definition(d) => {
                let defaults = d
                    .defaults
                    .iter()
                    .map(|x| self.copy_opt(x.as_ref(), origin))
                    .collect();
                let body = self.copy_list(&d.body, origin);
                let math_body = self.copy_opt(d.math_body.as_ref(), origin);
                let end_body = self.copy_list(&d.end_body, origin);
                NodeKind::Definition(Box::new(Definition {
                    defaults,
                    body,
                    math_body,
                    end_body,
                    ..(**d).clone()
                }))
            }
            NodeKind::Assignment(a) => {
                let value = self.copy_list(&a.value, origin);
                NodeKind::Assignment(Box::new(Assignment {
                    value,
                    ..(**a).clone()
                }))
            }
            k => k.clone(),
        };
        self.emit_node(kind, span, origin)
    }

    // ---- the main loop ----------------------------------------------------------------

    /// Expands `ids` (input nodes) in environment `env` into `out` (output nodes).
    fn expand_list(
        &mut self,
        ids: &[NodeId],
        env: &EnvRef,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
    ) {
        let stack: Vec<Item> = ids
            .iter()
            .rev()
            .map(|&i| Item::Node(i, env.clone(), cx.clone()))
            .collect();
        self.run_stack(stack, math, out);
    }

    /// Expands a sequence of stack items (outermost first) into `out`.
    fn expand_items(&mut self, items: Vec<Item>, math: bool, out: &mut Vec<NodeId>) {
        self.run_stack(items.into_iter().rev().collect(), math, out);
    }

    /// Expands the items of `stack` (innermost last). After a command whose body leaves a
    /// math environment open (`\be`, D-002) the material up to its closer is expanded in
    /// math mode (the macros' math variants, §4.2).
    fn run_stack(&mut self, mut stack: Vec<Item>, math: bool, out: &mut Vec<NodeId>) {
        let mut region: Option<bool> = None;
        let root = std::mem::take(&mut self.root_stack);
        while let Some(item) = stack.pop() {
            if self.stopped {
                if root {
                    // the item just taken was not expanded either
                    stack.push(item);
                    self.root_left = Some(
                        stack
                            .iter()
                            .filter_map(|it| match it {
                                Item::Node(id, ..) => Some(*id),
                                _ => None,
                            })
                            .collect(),
                    );
                }
                return;
            }
            let m = region.unwrap_or(math);
            match item {
                Item::Leftover(arg, env, cx) => {
                    self.cur_pkg = cx.pkg;
                    self.leftover(&arg, &env, m, out, &cx);
                }
                Item::Node(id, env, cx) => {
                    self.cur_pkg = cx.pkg;
                    let n = out.len();
                    self.item(id, &env, m, out, &cx, &mut stack);
                    if std::mem::take(&mut self.region_closed) {
                        region = None;
                    } else if out.len() > n {
                        if let Some(&last) = out.last() {
                            match self.out.kind(last) {
                                NodeKind::Environment(e) if e.dangling => region = Some(e.math),
                                NodeKind::Math(x) if x.dangling => region = Some(true),
                                _ => {}
                            }
                        }
                    }
                }
                Item::Text(sym, span, cx) => {
                    out.push(self.emit_node(NodeKind::Text(sym), span, cx.origin));
                }
            }
        }
    }

    /// A closer (`\end{eqnarray}` of a `\ee` body) after the material of an opener
    /// region: moves the material into the environment the opener left open and closes
    /// it (D-002). `false` if `out` has no such open environment.
    fn close_region(&mut self, name: Sym, out: &mut Vec<NodeId>) -> bool {
        let want = self.out.str(name).to_owned();
        let Some(k) = out.iter().rposition(|&n| match self.out.kind(n) {
            NodeKind::Environment(e) => e.dangling && self.out.str(e.name) == want,
            NodeKind::Math(m) => m.dangling && want == "\\[",
            _ => false,
        }) else {
            return false;
        };
        let container = out[k];
        let material = out.split_off(k + 1);
        self.append_into(container, material);
        self.close_container(container);
        self.region_closed = true;
        true
    }

    fn leftover(&mut self, arg: &Arg, env: &EnvRef, math: bool, out: &mut Vec<NodeId>, cx: &Ctxt) {
        let Some(nodes) = arg.nodes() else { return };
        let span = arg.span.unwrap_or(Span::empty(self.src.file, 0));
        let mut inner = Vec::new();
        self.push_scope();
        self.expand_list(nodes, env, math, &mut inner, cx);
        self.pop_scope();
        if arg.shape == ArgShape::Bracket {
            let l = self.sym("[");
            let r = self.sym("]");
            out.push(self.emit_node(NodeKind::Text(l), span, cx.origin));
            out.extend(inner);
            out.push(self.emit_node(NodeKind::Text(r), span, cx.origin));
        } else {
            out.push(self.emit_node(NodeKind::Group(inner), span, cx.origin));
        }
    }

    fn push_nodes(stack: &mut Vec<Item>, ids: &[NodeId], env: &EnvRef, cx: &Ctxt) {
        for &i in ids.iter().rev() {
            stack.push(Item::Node(i, env.clone(), cx.clone()));
        }
    }

    #[allow(clippy::too_many_lines)]
    fn item(
        &mut self,
        id: NodeId,
        env: &EnvRef,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
        stack: &mut Vec<Item>,
    ) {
        let src = self.src;
        let node = src.node(id);
        let span = node.span;
        let origin = cx.origin;
        if !self.deferred.is_empty() && self.pkgs.is_empty() {
            if let Some((kind, name)) = self.deferred.remove(&(span.file, span.start)) {
                self.report_deferred(kind, name, span);
            }
        }
        match &node.kind {
            NodeKind::Param { number, depth } => {
                self.param(*number, *depth, span, env, out, cx, stack);
            }
            NodeKind::Command(c) => {
                // package code's `\begingroup..\endgroup` scopes its `\let`s and
                // definitions (`\let\newcounter\@gobble` inside one stays inside)
                if !self.pkgs.is_empty() {
                    match src.str(c.name) {
                        "begingroup" => {
                            self.push_scope();
                            self.begingroups.push(self.frames.len());
                        }
                        "endgroup" if self.begingroups.last() == Some(&self.frames.len()) => {
                            self.begingroups.pop();
                            self.pop_scope();
                        }
                        _ => {}
                    }
                }
                self.command(id, c, env, math, out, cx, stack);
            }
            NodeKind::MathSymbol { name, .. } => {
                if let Some(Meaning::Macro(m)) = self.lookup(*name).cloned() {
                    let pkg = self.is_package_code(&m.body);
                    Self::call(pkg, *name, span, &m, &[], env, math, cx, stack);
                } else {
                    out.push(self.copy_node(id, origin));
                }
            }
            NodeKind::Environment(e) => self.environment(id, e, env, math, out, cx),
            NodeKind::Conditional(c) => self.conditional(id, c, env, math, out, cx, stack),
            NodeKind::Definition(d) => {
                self.definition(d, env);
                out.push(self.copy_node(id, origin));
            }
            NodeKind::Let(l) => {
                let m = match l.target {
                    LetTarget::Command(t) => match self.lookup(t).cloned() {
                        Some(m) => m,
                        None => Meaning::Alias(t),
                    },
                    LetTarget::Char(c) => Meaning::Char(c),
                };
                let global = l.global || std::mem::take(&mut self.pending_global);
                self.define(l.name, m, global);
                out.push(self.copy_node(id, origin));
            }
            NodeKind::Group(c) => {
                if !self.enter(span) {
                    out.push(self.copy_node(id, origin));
                    return;
                }
                self.push_scope();
                let mut inner = Vec::new();
                self.expand_list(c, env, math, &mut inner, cx);
                self.pop_scope();
                self.leave();
                out.push(self.emit_node(NodeKind::Group(inner), span, origin));
            }
            NodeKind::Math(m) => {
                if !self.enter(span) {
                    out.push(self.copy_node(id, origin));
                    return;
                }
                self.push_scope();
                let mut inner = Vec::new();
                self.expand_list(&m.body, env, true, &mut inner, cx);
                self.pop_scope();
                self.leave();
                out.push(self.emit_node(
                    NodeKind::Math(Box::new(Math {
                        body: inner,
                        ..(**m).clone()
                    })),
                    span,
                    origin,
                ));
            }
            NodeKind::Rows(rows) => {
                let mut v = Vec::new();
                for &r in rows {
                    self.item(r, env, math, &mut v, cx, &mut Vec::new());
                }
                out.push(self.emit_node(NodeKind::Rows(v), span, origin));
            }
            NodeKind::Row(r) => {
                // a row terminator that a macro argument brought into a cell (`\\` in
                // `\@author` inside a title tabular) ends the row there (§3.1)
                let mut cells = Vec::new();
                for &c in &r.cells {
                    let cspan = src.span(c);
                    let NodeKind::Cell(items) = src.kind(c) else {
                        continue;
                    };
                    self.push_scope();
                    let mut inner = Vec::new();
                    self.expand_list(items, env, math, &mut inner, cx);
                    self.pop_scope();
                    let mut seg = Vec::new();
                    for n in inner {
                        let is_end = matches!(self.out.kind(n), NodeKind::Command(k)
                            if matches!(self.out.str(k.name), "\\" | "tabularnewline"));
                        if is_end {
                            let cell = std::mem::take(&mut seg);
                            cells.push(self.emit_node(NodeKind::Cell(cell), cspan, origin));
                            let row = Row {
                                cells: std::mem::take(&mut cells),
                                end: Some(n),
                            };
                            out.push(self.emit_node(NodeKind::Row(Box::new(row)), span, origin));
                        } else if matches!(self.out.kind(n), NodeKind::AlignMark) {
                            // and an `&` a cell (physics' `\mqty(a & b)`)
                            let cell = std::mem::take(&mut seg);
                            cells.push(self.emit_node(NodeKind::Cell(cell), cspan, origin));
                        } else {
                            seg.push(n);
                        }
                    }
                    cells.push(self.emit_node(NodeKind::Cell(seg), cspan, origin));
                }
                let end = r.end.and_then(|e| {
                    let mut v = Vec::new();
                    self.expand_list(&[e], env, math, &mut v, cx);
                    v.first().copied()
                });
                out.push(self.emit_node(NodeKind::Row(Box::new(Row { cells, end })), span, origin));
            }
            NodeKind::Scripts(s) => {
                if !self.enter(span) {
                    out.push(self.copy_node(id, origin));
                    return;
                }
                let base = s.base.and_then(|b| {
                    let mut v = Vec::new();
                    self.expand_list(&[b], env, true, &mut v, cx);
                    match v.len() {
                        0 => None,
                        1 => Some(v[0]),
                        _ => {
                            let bspan = src.span(b);
                            Some(self.emit_node(NodeKind::Group(v), bspan, origin))
                        }
                    }
                });
                let sup = s.sup.as_ref().map(|v| self.scoped_list(v, env, true, cx));
                let sub = s.sub.as_ref().map(|v| self.scoped_list(v, env, true, cx));
                self.leave();
                let new = Scripts {
                    base,
                    sup,
                    sub,
                    ..(**s).clone()
                };
                // A script from a macro body (`\newcommand\inv{^{-1}}`) attaches to the
                // preceding atom (§4.2).
                if new.base.is_none() && cx.depth > 0 {
                    if let Some(&last) = out.last() {
                        if !matches!(
                            self.out.kind(last),
                            NodeKind::Scripts(_) | NodeKind::Space | NodeKind::Comment(_)
                        ) {
                            out.pop();
                            let lspan = self.out.span(last);
                            let new = Scripts {
                                base: Some(last),
                                ..new
                            };
                            out.push(self.emit_node(
                                NodeKind::Scripts(Box::new(new)),
                                lspan.to(span),
                                origin,
                            ));
                            return;
                        }
                    }
                }
                out.push(self.emit_node(NodeKind::Scripts(Box::new(new)), span, origin));
            }
            NodeKind::LeftRight(l) => {
                if !self.enter(span) {
                    out.push(self.copy_node(id, origin));
                    return;
                }
                self.push_scope();
                let segments = l
                    .segments
                    .iter()
                    .map(|s| self.scoped_list(s, env, true, cx))
                    .collect();
                self.pop_scope();
                self.leave();
                out.push(self.emit_node(
                    NodeKind::LeftRight(Box::new(LeftRight {
                        segments,
                        ..(**l).clone()
                    })),
                    span,
                    origin,
                ));
            }
            NodeKind::Closer(name) => {
                if !self.close_region(*name, out) {
                    out.push(self.copy_node(id, origin));
                }
            }
            _ => out.push(self.copy_node(id, origin)),
        }
    }

    fn scoped_list(&mut self, ids: &[NodeId], env: &EnvRef, math: bool, cx: &Ctxt) -> Vec<NodeId> {
        self.push_scope();
        let mut v = Vec::new();
        self.expand_list(ids, env, math, &mut v, cx);
        self.pop_scope();
        v
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn param(
        &mut self,
        number: u8,
        depth: u8,
        span: Span,
        env: &EnvRef,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
        stack: &mut Vec<Item>,
    ) {
        let mut cur = env.clone();
        while let Some(b) = cur.clone() {
            if b.level == depth {
                match b.args.get(number as usize - 1).cloned() {
                    Some(Bound::Nodes(nodes, aenv)) => Self::push_nodes(stack, &nodes, &aenv, cx),
                    Some(Bound::Bool(v)) => {
                        out.push(self.emit_node(NodeKind::BoolValue(v), span, cx.origin));
                    }
                    Some(Bound::Absent) => {
                        out.push(self.emit_node(NodeKind::NoValue, span, cx.origin));
                    }
                    Some(Bound::Verb(s)) => {
                        out.push(self.emit_node(NodeKind::VerbatimText(s), span, cx.origin));
                    }
                    None => {}
                }
                return;
            }
            if b.level < depth {
                break;
            }
            cur.clone_from(&b.parent);
        }
        // Not bound: a `##n` that becomes `#n` after one level of expansion.
        let levels = env.as_ref().map_or(0, |b| b.level + 1);
        let d = depth.saturating_sub(levels);
        out.push(self.emit_node(NodeKind::Param { number, depth: d }, span, cx.origin));
    }

    // ---- definitions ------------------------------------------------------------------

    fn definition(&mut self, d: &Definition, env: &EnvRef) {
        let global = d.global || std::mem::take(&mut self.pending_global);
        if d.form.is_environment()
            && crate::ast::native_env_redefinition(self.src, self.src.str(d.name), &d.body)
        {
            let pre: Vec<NodeId> = d
                .body
                .iter()
                .copied()
                .take_while(|&n| !matches!(self.src.command_name(n), Some("@float" | "@dblfloat")))
                .collect();
            self.float_prologue.insert(d.name, pre);
            return;
        }
        if !d.effective {
            return;
        }
        // `\renewcommand\section{\@startsection..}`, `\renewcommand\small{\@setfontsize..}`:
        // declarations of the native heading and size tables, not macros (§5.8)
        if crate::ast::native_redefinition(self.src, self.src.str(d.name), &d.body) {
            return;
        }
        match d.form {
            DefForm::NewIf => {
                self.set_bool(d.name, false, true);
            }
            DefForm::MathOperator => {
                self.define(
                    d.name,
                    Meaning::MathOp {
                        body: d.body.clone(),
                        star: d.star,
                    },
                    global,
                );
            }
            f if f.is_environment() => {
                let def = EnvDef {
                    sig: d.signature.clone(),
                    defaults: d.defaults.clone(),
                    begin: d.body.clone(),
                    end: d.end_body.clone(),
                    closure: env.clone(),
                    level: d.level,
                };
                self.define_env(d.name, Some(Rc::new(def)), global);
            }
            DefForm::Let => {}
            _ => {
                let def = MacroDef {
                    sig: d.signature.clone(),
                    defaults: d.defaults.clone(),
                    body: d.body.clone(),
                    math_body: d.math_body.clone(),
                    closure: env.clone(),
                    level: d.level,
                    extra: Vec::new(),
                };
                self.define(d.name, Meaning::Macro(Rc::new(def)), global);
            }
        }
    }

    /// Binds a use's arguments to a signature. Returns the bindings and the greedy
    /// arguments the signature did not consume.
    fn bind(
        sig: &Signature,
        defaults: &[Option<Vec<NodeId>>],
        args: &[Arg],
        env: &EnvRef,
        closure: &EnvRef,
        body: Option<&[NodeId]>,
    ) -> (Vec<Bound>, Vec<Arg>) {
        let aligned = args.len() == sig.args.iter().filter(|a| a.kind != ArgKind::Body).count()
            && sig
                .args
                .iter()
                .filter(|a| a.kind != ArgKind::Body)
                .zip(args)
                .all(|(s, a)| shape_matches(&s.kind, a.shape));
        let mut out = Vec::with_capacity(sig.len());
        let mut it = args.iter().peekable();
        for (i, spec) in sig.args.iter().enumerate() {
            if spec.kind == ArgKind::Body {
                out.push(Bound::Nodes(body.unwrap_or(&[]).to_vec(), env.clone()));
                continue;
            }
            let arg = if aligned {
                it.next()
            } else {
                // remap greedy arguments (§3.3) onto the real signature
                let want = match spec.kind {
                    ArgKind::Mandatory | ArgKind::OptionalGroup { .. } => Some(ArgShape::Brace),
                    ArgKind::Optional { .. } => Some(ArgShape::Bracket),
                    _ => None,
                };
                match (want, it.peek()) {
                    (Some(w), Some(a)) if a.shape == w => it.next(),
                    _ => None,
                }
            };
            let default = defaults.get(i).and_then(Option::as_ref);
            let b = match arg.map(|a| &a.value) {
                Some(ArgValue::Nodes(n)) => Bound::Nodes(n.clone(), env.clone()),
                Some(ArgValue::Bool(v)) => Bound::Bool(*v),
                Some(ArgValue::Verbatim(s)) => Bound::Verb(*s),
                Some(ArgValue::Absent) | None => match (&spec.kind, default) {
                    (ArgKind::Star | ArgKind::Token(_), _) => Bound::Bool(false),
                    (ArgKind::Mandatory | ArgKind::Until { .. }, _) => {
                        Bound::Nodes(Vec::new(), env.clone())
                    }
                    (_, Some(d)) => Bound::Nodes(d.clone(), closure.clone()),
                    _ => Bound::Absent,
                },
            };
            out.push(b);
        }
        let rest: Vec<Arg> = it.cloned().collect();
        (out, rest)
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn call(
        pkg: bool,
        name: Sym,
        span: Span,
        m: &Rc<MacroDef>,
        args: &[Arg],
        env: &EnvRef,
        math: bool,
        cx: &Ctxt,
        stack: &mut Vec<Item>,
    ) {
        let (bound, rest) = Self::bind(&m.sig, &m.defaults, args, env, &m.closure, None);
        let new_env = Some(Rc::new(Bind {
            args: bound,
            parent: m.closure.clone(),
            level: m.level,
        }));
        let ncx = Ctxt {
            depth: cx.depth + 1,
            origin: cx.origin.or(Some(span)),
            chain: Some(Rc::new(Call {
                name,
                parent: cx.chain.clone(),
            })),
            pkg: cx.pkg || pkg,
        };
        for a in rest.into_iter().rev() {
            stack.push(Item::Leftover(Box::new(a), env.clone(), cx.clone()));
        }
        for (part, penv) in m.extra.iter().rev() {
            Self::push_nodes(stack, part, penv, &ncx);
        }
        let body = if math {
            m.math_body.as_ref().unwrap_or(&m.body)
        } else {
            &m.body
        };
        Self::push_nodes(stack, body, &new_env, &ncx);
    }

    fn recursion_error(&mut self, name: Sym, span: Span, cx: &Ctxt) {
        if self.recursion_reported {
            return;
        }
        self.recursion_reported = true;
        self.stopped = self.opts.stop_at_limit;
        let mut names = Vec::new();
        let mut c = cx.chain.as_ref();
        while let Some(call) = c {
            names.push(format!("\\{}", self.out.str(call.name)));
            c = call.parent.as_ref();
        }
        names.reverse();
        let shown: Vec<String> = if names.len() > 12 {
            let mut v = names[..6].to_vec();
            v.push(format!("... ({} more)", names.len() - 12));
            v.extend_from_slice(&names[names.len() - 6..]);
            v
        } else {
            names
        };
        let nm = self.out.str(name).to_owned();
        let mut d = Diagnostic::new(
            codes::RECURSION_LIMIT,
            format!("macro recursion limit exceeded expanding `\\{nm}`"),
        )
        .with_primary(
            span,
            format!("expansion depth exceeds {}", self.opts.recursion_limit),
        )
        .with_note(format!("call chain: {}", shown.join(" → ")));
        if let Some(o) = cx.origin {
            d = d.with_secondary(o, "outermost use");
        }
        self.diags.push(d);
    }

    // ---- commands ---------------------------------------------------------------------

    fn arg_nodes(c: &Command, i: usize) -> Option<&[NodeId]> {
        c.args.get(i).and_then(Arg::nodes)
    }

    fn expand_args(&mut self, args: &[Arg], env: &EnvRef, scoped: bool, cx: &Ctxt) -> Vec<Arg> {
        args.iter()
            .map(|a| {
                let value = match &a.value {
                    ArgValue::Nodes(n) => {
                        if scoped {
                            self.push_scope();
                        }
                        let mut v = Vec::new();
                        self.expand_list(n, env, a.math, &mut v, cx);
                        if scoped {
                            self.pop_scope();
                        }
                        ArgValue::Nodes(v)
                    }
                    v => v.clone(),
                };
                Arg { value, ..a.clone() }
            })
            .collect()
    }

    fn expanded_text(
        &mut self,
        ids: &[NodeId],
        env: &EnvRef,
        cx: &Ctxt,
    ) -> (Vec<NodeId>, Option<String>) {
        let mut v = Vec::new();
        self.expand_list(ids, env, false, &mut v, cx);
        let t = self.out.plain_text(&v);
        (v, t)
    }

    fn name_of(&mut self, ids: &[NodeId], env: &EnvRef, cx: &Ctxt) -> Option<Sym> {
        if let [one] = ids {
            if let NodeKind::Command(c) = self.src.kind(*one) {
                return Some(c.name);
            }
        }
        let (_, t) = self.expanded_text(ids, env, cx);
        let t = t?;
        let t = t.trim();
        if t.is_empty() {
            None
        } else {
            Some(self.sym(t))
        }
    }

    /// `\verbatiminput`/`\input` inside the end code of an environment that wrote its
    /// verbatim body to a file (D-082): read that body back. Kept out of [`Self::command`]
    /// so the recursive expansion frame stays small (the recursion-limit test runs on the
    /// default test-thread stack).
    #[inline(never)]
    fn echo_read(
        &mut self,
        name: Sym,
        span: Span,
        origin: Option<Span>,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
    ) -> bool {
        let Some(echo) = self.echo.clone() else {
            return false;
        };
        // the file an `Echo` environment's begin code wrote (D-082)
        match self.src.str(name) {
            "verbatiminput" | "VerbatimInput" => {
                let body = vec![self.copy_node(echo.verb, origin)];
                let node = Environment {
                    name: self.out.intern("verbatim"),
                    args: Vec::new(),
                    body,
                    math: false,
                    known: true,
                    begin_span: span,
                    end_span: None,
                    dangling: false,
                };
                out.push(self.emit_node(NodeKind::Environment(Box::new(node)), span, origin));
                return true;
            }
            "input" | "include" => {
                let mut v = Vec::new();
                self.push_scope();
                self.expand_list(&echo.parsed, &echo.env, math, &mut v, cx);
                self.pop_scope();
                out.push(self.emit_node(NodeKind::Group(v), span, origin));
                return true;
            }
            _ => {}
        }
        false
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn command(
        &mut self,
        id: NodeId,
        c: &Command,
        env: &EnvRef,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
        stack: &mut Vec<Item>,
    ) {
        let span = self.src.span(id);
        let origin = cx.origin;
        let name = c.name;
        if self.echo.is_some() && self.echo_read(name, span, origin, math, out, cx) {
            return;
        }
        if let Some(m) = self.lookup(name).cloned() {
            match m {
                Meaning::Macro(def) => {
                    if cx.depth >= self.recursion_limit() {
                        self.recursion_error(name, span, cx);
                        out.push(self.copy_node(id, origin));
                        return;
                    }
                    if self.over_budget(span) {
                        out.push(self.copy_node(id, origin));
                        return;
                    }
                    let pkg = self.is_package_code(&def.body);
                    Self::call(pkg, name, span, &def, &c.args, env, math, cx, stack);
                    return;
                }
                Meaning::Alias(target) => {
                    let args = self.expand_args(&c.args, env, !c.transparent, cx);
                    let cmd = Command {
                        name: target,
                        args,
                        known: true,
                        transparent: c.transparent,
                    };
                    out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, origin));
                    return;
                }
                Meaning::Char(ch) => {
                    let s = self.sym(&ch.to_string());
                    out.push(self.emit_node(NodeKind::Text(s), span, origin));
                    return;
                }
                Meaning::Text(t) => {
                    if !t.is_empty() {
                        let s = self.sym(&t);
                        out.push(self.emit_node(NodeKind::Text(s), span, origin));
                    }
                    return;
                }
                Meaning::MathOp { body, star } => {
                    let mut v = Vec::new();
                    self.expand_list(&body, env, false, &mut v, cx);
                    let op = self.sym("operatorname");
                    let args = vec![
                        Arg {
                            shape: ArgShape::Star,
                            value: ArgValue::Bool(star),
                            math: false,
                            span: None,
                        },
                        Arg {
                            shape: ArgShape::Brace,
                            value: ArgValue::Nodes(v),
                            math: true,
                            span: None,
                        },
                    ];
                    let cmd = Command {
                        name: op,
                        args,
                        known: true,
                        transparent: false,
                    };
                    out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, origin));
                    return;
                }
            }
        }
        let nm = self.src.str(name).to_owned();
        // booleans from \newif (§4.4)
        if let Some(stem) = nm.strip_suffix("true").or_else(|| nm.strip_suffix("false")) {
            if let Some(key) = self.out.interner.find(&format!("if{stem}")) {
                if self.lookup_bool(key).is_some() {
                    let global = std::mem::take(&mut self.pending_global);
                    self.set_bool(key, nm.ends_with("true"), global);
                    return;
                }
            }
        }
        if self.primitive_command(&nm, c, span, out, cx, stack)
            || self.package_command(&nm, c, env, out, cx)
            || self.kernel_command(&nm, c, env, out, cx, stack)
            || self.etoolbox_command(&nm, c, env, cx, stack)
        {
            return;
        }
        match nm.as_str() {
            "global" if c.args.is_empty() => {
                self.pending_global = true;
                return;
            }
            "newboolean" | "provideboolean" | "setboolean" => {
                let Some(n) = Self::arg_nodes(c, 0) else {
                    return;
                };
                let (_, t) = self.expanded_text(n, env, cx);
                let Some(t) = t else { return };
                let key = self.sym(&format!("@bool:{}", t.trim()));
                if nm == "setboolean" {
                    let v = Self::arg_nodes(c, 1).map(|n| self.expanded_text(n, env, cx).1);
                    if let Some(Some(v)) = v {
                        let b = v.trim().eq_ignore_ascii_case("true");
                        let global = std::mem::take(&mut self.pending_global);
                        self.set_bool(key, b, global);
                    }
                } else if nm == "newboolean" || self.lookup_bool(key).is_none() {
                    self.set_bool(key, false, true);
                }
                return;
            }
            "ifthenelse" => {
                if let (Some(test), Some(a), Some(b)) = (
                    Self::arg_nodes(c, 0),
                    Self::arg_nodes(c, 1),
                    Self::arg_nodes(c, 2),
                ) {
                    let mut v = Vec::new();
                    self.expand_list(test, env, false, &mut v, cx);
                    if let Some(r) = self.eval_test(&v) {
                        Self::push_nodes(stack, if r { a } else { b }, env, cx);
                        return;
                    }
                }
            }
            "IfBooleanTF" | "IfBooleanT" | "IfBooleanF" | "IfValueTF" | "IfValueT" | "IfValueF"
            | "IfNoValueTF" | "IfNoValueT" | "IfNoValueF" => {
                if let Some(test) = Self::arg_nodes(c, 0) {
                    let mut v = Vec::new();
                    self.expand_list(test, env, math, &mut v, cx);
                    let decided = if nm.starts_with("IfBoolean") {
                        self.bool_value(&v)
                    } else {
                        Some(self.has_value(&v))
                    };
                    if let Some(mut r) = decided {
                        if nm.starts_with("IfNoValue") {
                            r = !r;
                        }
                        let (t, f) = if nm.ends_with("TF") {
                            (Self::arg_nodes(c, 1), Self::arg_nodes(c, 2))
                        } else if nm.ends_with('T') {
                            (Self::arg_nodes(c, 1), None)
                        } else {
                            (None, Self::arg_nodes(c, 1))
                        };
                        if let Some(branch) = if r { t } else { f } {
                            Self::push_nodes(stack, branch, env, cx);
                        }
                        return;
                    }
                }
            }
            _ => {}
        }
        if let Some(op) = assign_op(&nm) {
            if let Some(node) = self.assignment(op, c, env, math, span, cx) {
                out.push(node);
                return;
            }
        }
        if !c.known && cx.depth > 0 && self.unknown_seen.insert(name) {
            self.out.stats.unknown_commands.push(UnknownUse {
                name,
                first: span,
                count: 1,
            });
            let mut d =
                Diagnostic::new(codes::UNKNOWN_COMMAND, format!("unknown command `\\{nm}`"))
                    .with_primary(span, "used in a macro body; no signature is known");
            if let Some(o) = origin {
                d = d.with_secondary(o, "expanded from here");
            }
            self.diags.push(d);
        }
        let args = self.expand_args(&c.args, env, !c.transparent, cx);
        let mut cmd = Command { args, ..c.clone() };
        if matches!(
            nm.as_str(),
            "usepackage" | "RequirePackage" | "documentclass"
        ) {
            self.add_passed_options(&mut cmd);
        }
        out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, origin));
    }

    fn bool_value(&self, v: &[NodeId]) -> Option<bool> {
        let mut r = None;
        for &n in v {
            match self.out.kind(n) {
                NodeKind::BoolValue(b) => r = Some(*b),
                NodeKind::Command(c) if self.out.str(c.name) == "BooleanTrue" => r = Some(true),
                NodeKind::Command(c) if self.out.str(c.name) == "BooleanFalse" => r = Some(false),
                NodeKind::Space => {}
                _ => return None,
            }
        }
        r
    }

    fn has_value(&self, v: &[NodeId]) -> bool {
        !v.iter().any(|&n| match self.out.kind(n) {
            NodeKind::NoValue => true,
            NodeKind::Command(c) => self.out.str(c.name) == "NoValue",
            _ => false,
        })
    }

    /// Evaluates an `\ifthenelse` test (expanded output nodes), if it is decidable.
    fn eval_test(&self, v: &[NodeId]) -> Option<bool> {
        #[derive(Clone, Copy, PartialEq)]
        enum T {
            Val(bool),
            Not,
            And,
            Or,
        }
        let mut toks = Vec::new();
        let mut text = String::new();
        let flush = |text: &mut String, toks: &mut Vec<T>| -> Option<()> {
            let t = text.trim().to_owned();
            text.clear();
            if t.is_empty() {
                return Some(());
            }
            let (a, op, b) = ['<', '>', '='].iter().find_map(|&o| {
                t.split_once(o)
                    .map(|(a, b)| (a.trim().to_owned(), o, b.trim().to_owned()))
            })?;
            let a: i64 = a.parse().ok()?;
            let b: i64 = b.parse().ok()?;
            toks.push(T::Val(match op {
                '<' => a < b,
                '>' => a > b,
                _ => a == b,
            }));
            Some(())
        };
        for &n in v {
            match self.out.kind(n) {
                NodeKind::Text(t) => text.push_str(self.out.str(*t)),
                NodeKind::Space => text.push(' '),
                NodeKind::Command(c) => {
                    flush(&mut text, &mut toks)?;
                    let name = self.out.str(c.name);
                    let arg = |i: usize| {
                        c.args
                            .get(i)
                            .and_then(Arg::nodes)
                            .and_then(|n| self.out.plain_text(n))
                    };
                    match name {
                        "equal" => {
                            c.args.get(1)?;
                            toks.push(T::Val(match (arg(0), arg(1)) {
                                (Some(a), Some(b)) => a == b,
                                // expanded material that is not plain text (math, a
                                // command) never equals plain text: `\equal{#2}{}`
                                (Some(_), None) | (None, Some(_)) => false,
                                (None, None) => return None,
                            }));
                        }
                        "isodd" => toks.push(T::Val(arg(0)?.trim().parse::<i64>().ok()? % 2 != 0)),
                        "boolean" => {
                            let key = self
                                .out
                                .interner
                                .find(&format!("@bool:{}", arg(0)?.trim()))?;
                            toks.push(T::Val(self.lookup_bool(key)?));
                        }
                        "not" | "NOT" => toks.push(T::Not),
                        "and" | "AND" => toks.push(T::And),
                        "or" | "OR" => toks.push(T::Or),
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        flush(&mut text, &mut toks)?;
        // or-of-ands, with prefix \not
        let mut result = false;
        let mut acc: Option<bool> = None;
        let mut neg = false;
        let mut expect_val = true;
        for t in toks {
            match t {
                T::Not if expect_val => neg = !neg,
                T::Val(b) if expect_val => {
                    let b = b != neg;
                    neg = false;
                    acc = Some(acc.map_or(b, |a| a && b));
                    expect_val = false;
                }
                T::And if !expect_val => expect_val = true,
                T::Or if !expect_val => {
                    result = result || acc.unwrap_or(false);
                    acc = None;
                    expect_val = true;
                }
                _ => return None,
            }
        }
        if expect_val {
            return None;
        }
        Some(result || acc.unwrap_or(false))
    }

    fn assignment(
        &mut self,
        op: AssignOp,
        c: &Command,
        env: &EnvRef,
        math: bool,
        span: Span,
        cx: &Ctxt,
    ) -> Option<NodeId> {
        let target_nodes = Self::arg_nodes(c, 0)?;
        let target = self.name_of(target_nodes, env, cx)?;
        let value_idx = match op {
            AssignOp::NewLength | AssignOp::StepCounter | AssignOp::RefStepCounter => None,
            AssignOp::NewCounter => Some(1),
            _ => Some(c.args.len().saturating_sub(1).max(1)),
        };
        let value = match value_idx.and_then(|i| c.args.get(i)) {
            Some(a) => match &a.value {
                ArgValue::Nodes(n) => {
                    let mut v = Vec::new();
                    self.expand_list(n, env, math && a.math, &mut v, cx);
                    v
                }
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let parsed = match op {
            AssignOp::SetLength | AssignOp::AddToLength => {
                glue::parse_glue(&self.out, &value).map(AssignValue::Glue)
            }
            AssignOp::SetCounter | AssignOp::AddToCounter => self
                .out
                .plain_text(&value)
                .and_then(|t| t.trim().parse::<i64>().ok())
                .map(AssignValue::Int),
            _ => None,
        };
        let global = std::mem::take(&mut self.pending_global);
        {
            let name = self.out.str(target).to_owned();
            let v = match &parsed {
                Some(AssignValue::Int(i)) => Some(*i),
                _ => None,
            };
            match op {
                AssignOp::NewCounter => {
                    self.counter_vals.insert(name, 0);
                }
                AssignOp::SetCounter => {
                    if let Some(v) = v {
                        self.counter_vals.insert(name, v);
                    } else {
                        self.counter_vals.remove(&name);
                    }
                }
                AssignOp::AddToCounter => match v {
                    Some(v) => {
                        if let Some(c) = self.counter_vals.get_mut(&name) {
                            *c += v;
                        }
                    }
                    None => {
                        self.counter_vals.remove(&name);
                    }
                },
                AssignOp::StepCounter | AssignOp::RefStepCounter => {
                    if let Some(c) = self.counter_vals.get_mut(&name) {
                        *c += 1;
                    }
                }
                _ => {}
            }
        }
        let a = Assignment {
            op,
            target,
            value,
            parsed,
            global,
        };
        Some(self.emit_node(NodeKind::Assignment(Box::new(a)), span, cx.origin))
    }

    // ---- conditionals -----------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn conditional(
        &mut self,
        id: NodeId,
        c: &Conditional,
        env: &EnvRef,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
        stack: &mut Vec<Item>,
    ) {
        // `\ifcase\m` with `\m` a known number (an xkeyval choice key's index, §4.4):
        // that branch, else the `\else` branch
        if c.kind == CondKind::Primitive && self.src.str(c.name) == "ifcase" {
            if let Some((n, skip)) = self.decide_ifcase(c) {
                let empty: Vec<NodeId> = Vec::new();
                let b: &[NodeId] = match c.branches.get(n) {
                    Some(b) if n == 0 => b.get(skip..).unwrap_or(&[]),
                    Some(b) => b,
                    None => c.else_branch.as_ref().unwrap_or(&empty),
                };
                Self::push_nodes(stack, b, env, cx);
                return;
            }
        }
        // `\ifx` operands taken from the true branch (an empty `#1`, §4.4)
        let mut skip = 0;
        let decided = match c.kind {
            CondKind::True => Some(true),
            CondKind::False => Some(false),
            CondKind::Declared => self.lookup_bool(c.name),
            CondKind::Unknown => {
                let b = self.lookup_bool(c.name);
                if b.is_none() {
                    let n = self.src.str(c.name).to_owned();
                    self.report_undecidable(&n, self.src.span(id));
                }
                b
            }
            CondKind::Ifx => {
                let b = self.decide_ifx(c, env).map(|(v, n)| {
                    skip = n;
                    v
                });
                if b.is_none() {
                    let n = self.src.str(c.name).to_owned();
                    self.report_undecidable(&n, self.src.span(id));
                }
                b
            }
            CondKind::Defined | CondKind::Csname => {
                let b = self.decide_test(c.kind, &c.test, env, cx);
                if b.is_none() {
                    let n = self.src.str(c.name).to_owned();
                    self.report_undecidable(&n, self.src.span(id));
                }
                b
            }
            CondKind::Primitive => None,
            // §4.4, D-090: the mode where the conditional is expanded
            CondKind::Mode => match self.src.str(c.name) {
                "ifmmode" => Some(math),
                "ifhmode" => Some(!math),
                _ => Some(false),
            },
        };
        let empty = Vec::new();
        match decided {
            Some(true) => {
                let b = c.branches.first().unwrap_or(&empty);
                Self::push_nodes(stack, b.get(skip..).unwrap_or(&[]), env, cx);
            }
            Some(false) => {
                Self::push_nodes(stack, c.else_branch.as_ref().unwrap_or(&empty), env, cx);
            }
            // a skipped construct inside package code produces nothing (§5.8)
            None if !self.pkgs.is_empty() => {}
            None => {
                let span = self.src.span(id);
                let branches = c
                    .branches
                    .iter()
                    .map(|b| self.scoped_list(b, env, math, cx))
                    .collect();
                let else_branch = c
                    .else_branch
                    .as_ref()
                    .map(|b| self.scoped_list(b, env, math, cx));
                let node = Conditional {
                    branches,
                    else_branch,
                    ..c.clone()
                };
                out.push(self.emit_node(NodeKind::Conditional(Box::new(node)), span, cx.origin));
            }
        }
    }

    // ---- environments -----------------------------------------------------------------

    #[allow(clippy::too_many_lines)]
    fn environment(
        &mut self,
        id: NodeId,
        e: &Environment,
        env: &EnvRef,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
    ) {
        let span = self.src.span(id);
        let origin = cx.origin;
        if !self.enter(span) {
            out.push(self.copy_node(id, origin));
            return;
        }
        let user = if e.dangling {
            None
        } else {
            self.lookup_env(e.name)
        };
        if let Some(def) = user {
            if cx.depth >= self.recursion_limit() {
                self.recursion_error(e.name, span, cx);
                out.push(self.copy_node(id, origin));
                self.leave();
                return;
            }
            self.push_scope();
            let body_arg = def.sig.args.iter().any(|a| a.kind == ArgKind::Body);
            let (bound, _) = Self::bind(
                &def.sig,
                &def.defaults,
                &e.args,
                env,
                &def.closure,
                Some(&e.body),
            );
            let new_env = Some(Rc::new(Bind {
                args: bound,
                parent: def.closure.clone(),
                level: def.level,
            }));
            let ncx = Ctxt {
                depth: cx.depth + 1,
                origin: origin.or(Some(e.begin_span)),
                chain: Some(Rc::new(Call {
                    name: e.name,
                    parent: cx.chain.clone(),
                })),
                pkg: cx.pkg || self.is_package_code(&def.begin),
            };
            // `\begin{example}..`: the begin code writes the body to a file, the end
            // code reads it back (D-082); the writing is not run, the reading reads it
            let echo = match e.body.as_slice() {
                [v, g] if matches!(self.src.kind(*v), NodeKind::VerbatimText(_)) => {
                    match self.src.kind(*g) {
                        NodeKind::Group(p) => Some(Echo {
                            verb: *v,
                            parsed: p.clone(),
                            env: env.clone(),
                        }),
                        _ => None,
                    }
                }
                _ => None,
            };
            let mut prefix = Vec::new();
            self.run_env_hooks(e.name, false, math, &mut prefix, cx);
            if echo.is_none() {
                self.expand_list(&def.begin, &new_env, math, &mut prefix, &ncx);
            }
            let mut inner = Vec::new();
            if !body_arg && echo.is_none() {
                self.expand_list(&e.body, env, e.math, &mut inner, cx);
            }
            let mut suffix = Vec::new();
            self.run_env_hooks(e.name, true, math, &mut suffix, cx);
            let saved = std::mem::replace(&mut self.echo, echo);
            self.expand_list(&def.end, &new_env, math, &mut suffix, &ncx);
            self.echo = saved;
            self.pop_scope();
            let merged = self.merge(prefix, inner, suffix);
            out.push(self.emit_node(NodeKind::Group(merged), span, origin));
            self.leave();
            return;
        }
        self.push_scope();
        let args = self.expand_args(&e.args, env, true, cx);
        let mut body = Vec::new();
        let is_document = cx.depth == 0 && !self.in_document && self.src.str(e.name) == "document";
        if is_document {
            // \AtBeginDocument code runs first (§5.8)
            self.in_document = true;
            self.run_hooks(false, false, &mut body);
        }
        if let Some(pre) = self.float_prologue.get(&e.name).cloned() {
            self.expand_list(&pre, &None, false, &mut body, cx);
        }
        self.run_env_hooks(e.name, false, e.math, &mut body, cx);
        self.expand_list(&e.body, env, e.math, &mut body, cx);
        self.run_env_hooks(e.name, true, e.math, &mut body, cx);
        if is_document {
            self.run_hooks(true, false, &mut body);
        }
        self.pop_scope();
        self.leave();
        let ename = self.src.str(e.name).to_owned();
        let trailing = self.split_at_closer(&ename, &body, span);
        let node = Environment {
            args,
            body,
            ..e.clone()
        };
        out.push(self.emit_node(NodeKind::Environment(Box::new(node)), span, origin));
        self.reopened(&ename, trailing, out);
    }

    /// The material after an alignment's closer met in a cell ([`Self::split_at_closer`]):
    /// the environment it reopened takes the rest, and this environment's `\end`
    /// closes it.
    fn reopened(&mut self, ename: &str, trailing: Option<Vec<NodeId>>, out: &mut Vec<NodeId>) {
        if let Some(mut trailing) = trailing {
            let last = trailing.iter().rposition(|&n| {
                matches!(self.out.kind(n), NodeKind::Environment(x) if x.dangling
                    && self.out.str(x.name) == ename)
            });
            if let Some(k) = last {
                let rest = trailing.split_off(k + 1);
                self.append_into(trailing[k], rest);
                self.close_container(trailing[k]);
            }
            out.extend(trailing);
        }
    }

    /// A closer of the alignment environment `name` in one of its cells (§3.1): a macro
    /// expanded in a cell ended the environment (`\And` of the `NeurIPS` and ICLR title
    /// styles, `\end{tabular}\hfil\linebreak[0]\hfil\begin{tabular}[t]{c}..`, met in
    /// the `\@author` of a title tabular). Cuts the rows at the closer and returns the
    /// material after it, the later cells and rows flattened with their `&` and row
    /// ends; `None` without such a closer.
    fn split_at_closer(&mut self, name: &str, body: &[NodeId], span: Span) -> Option<Vec<NodeId>> {
        let rows_id = body
            .iter()
            .copied()
            .find(|&b| matches!(self.out.kind(b), NodeKind::Rows(_)))?;
        let NodeKind::Rows(rows) = self.out.kind(rows_id).clone() else {
            return None;
        };
        for (ri, &r) in rows.iter().enumerate() {
            let NodeKind::Row(row) = self.out.kind(r).clone() else {
                continue;
            };
            for (ci, &c) in row.cells.iter().enumerate() {
                let NodeKind::Cell(items) = self.out.kind(c).clone() else {
                    continue;
                };
                let Some(k) = items.iter().position(|&n| {
                    matches!(self.out.kind(n), NodeKind::Closer(x) if self.out.str(*x) == name)
                }) else {
                    continue;
                };
                self.out.node_mut(c).kind = NodeKind::Cell(items[..k].to_vec());
                let mut trailing = items[k + 1..].to_vec();
                let later = &row.cells[ci + 1..];
                if !later.is_empty() {
                    trailing.push(self.emit_node(NodeKind::AlignMark, span, None));
                }
                trailing.extend(self.flatten_row(later, row.end, span));
                for &r2 in &rows[ri + 1..] {
                    if let NodeKind::Row(row2) = self.out.kind(r2).clone() {
                        trailing.extend(self.flatten_row(&row2.cells, row2.end, span));
                    }
                }
                self.out.node_mut(r).kind = NodeKind::Row(Box::new(Row {
                    cells: row.cells[..=ci].to_vec(),
                    end: None,
                }));
                self.out.node_mut(rows_id).kind = NodeKind::Rows(rows[..=ri].to_vec());
                return Some(trailing);
            }
        }
        None
    }

    /// Expands the `\AtBeginEnvironment` (`end`: `\AtEndEnvironment`) code of `name`.
    fn run_env_hooks(
        &mut self,
        name: Sym,
        end: bool,
        math: bool,
        out: &mut Vec<NodeId>,
        cx: &Ctxt,
    ) {
        let Some(hooks) = self.env_hooks.get(&(name, end)).cloned() else {
            return;
        };
        for (code, env) in hooks {
            self.expand_list(&code, &env, math, out, cx);
        }
    }

    /// Material after a dangling container in `list` belongs inside it: a macro that
    /// only opens an environment (`\newcommand\mybeginframe{\begin{tcolorbox}}`) used
    /// in a user environment's begin code leaves the container followed by the rest of
    /// that code (`\centering`), which TeX sets inside the environment (D-002). Moved
    /// in, at every level, so [`Self::dangling_chain`] finds the innermost container.
    fn absorb_after_dangling(&mut self, list: &mut Vec<NodeId>) {
        let dangling = |e: &Self, n: NodeId| match e.out.kind(n) {
            NodeKind::Environment(x) => x.dangling,
            NodeKind::Math(m) => m.dangling,
            _ => false,
        };
        let Some(k) = list.iter().rposition(|&n| dangling(self, n)) else {
            return;
        };
        let target = list[k];
        let rest = list.split_off(k + 1);
        self.append_into(target, rest);
        let body = match self.out.kind(target) {
            NodeKind::Environment(e)
                if !e
                    .body
                    .iter()
                    .any(|&b| matches!(self.out.kind(b), NodeKind::Rows(_))) =>
            {
                e.body.clone()
            }
            NodeKind::Math(m) => m.body.clone(),
            _ => return,
        };
        let mut body = body;
        self.absorb_after_dangling(&mut body);
        match &mut self.out.node_mut(target).kind {
            NodeKind::Environment(e) => e.body = body,
            NodeKind::Math(m) => m.body = body,
            _ => {}
        }
    }

    /// The chain of dangling containers at the end of `list` (outermost first).
    fn dangling_chain(&self, list: &[NodeId]) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut cur: Vec<NodeId> = list.to_vec();
        loop {
            let Some(&last) = cur.iter().rev().find(|&&n| {
                !matches!(
                    self.out.kind(n),
                    NodeKind::Space | NodeKind::Comment(_) | NodeKind::ParBreak
                )
            }) else {
                break;
            };
            match self.out.kind(last) {
                NodeKind::Environment(e) if e.dangling => {
                    chain.push(last);
                    cur = self.insertion_list(&e.body);
                }
                NodeKind::Math(m) if m.dangling => {
                    chain.push(last);
                    cur.clone_from(&m.body);
                }
                _ => break,
            }
        }
        chain
    }

    fn insertion_list(&self, body: &[NodeId]) -> Vec<NodeId> {
        if let [rows] = body {
            if let NodeKind::Rows(r) = self.out.kind(*rows) {
                if let Some(&row) = r.last() {
                    if let NodeKind::Row(row) = self.out.kind(row) {
                        if let Some(&cell) = row.cells.last() {
                            if let NodeKind::Cell(c) = self.out.kind(cell) {
                                return c.clone();
                            }
                        }
                    }
                }
            }
        }
        body.to_vec()
    }

    fn append_into(&mut self, container: NodeId, nodes: Vec<NodeId>) {
        if nodes.is_empty() {
            return;
        }
        let rows_id = match self.out.kind(container) {
            NodeKind::Environment(e) => match e.body.as_slice() {
                [r] if matches!(self.out.kind(*r), NodeKind::Rows(_)) => Some(*r),
                _ => None,
            },
            _ => None,
        };
        if let Some(r) = rows_id {
            self.append_rows(r, nodes);
            return;
        }
        match &mut self.out.node_mut(container).kind {
            NodeKind::Environment(e) => e.body.extend(nodes),
            NodeKind::Math(m) => m.body.extend(nodes),
            _ => {}
        }
    }

    /// Appends content to an alignment: rows are merged (the first new row continues
    /// the last unterminated one), other nodes go into the last cell.
    fn append_rows(&mut self, rows_id: NodeId, nodes: Vec<NodeId>) {
        let NodeKind::Rows(target) = self.out.kind(rows_id).clone() else {
            return;
        };
        let mut new_rows = Vec::new();
        let mut loose = Vec::new();
        for n in nodes {
            match self.out.kind(n) {
                NodeKind::Rows(r) => new_rows.extend(r.iter().copied()),
                _ => loose.push(n),
            }
        }
        // loose material with row ends or `&` (the rows of `\@author` after a
        // `\And` that reopened the title tabular): its rows end there (§3.1)
        if new_rows.is_empty() && loose.iter().any(|&n| self.is_cell_break(n)) {
            new_rows = self.rows_of(std::mem::take(&mut loose));
        }
        let mut target = target;
        if !loose.is_empty() {
            if let Some(&last) = target.last() {
                self.extend_last_cell(last, loose);
            }
        }
        let mut src_rows = new_rows.into_iter();
        if let (Some(&last), Some(first)) = (target.last(), src_rows.next()) {
            let NodeKind::Row(lrow) = self.out.kind(last).clone() else {
                return;
            };
            let NodeKind::Row(frow) = self.out.kind(first).clone() else {
                return;
            };
            if lrow.end.is_none() {
                let mut cells = lrow.cells.clone();
                let mut fcells = frow.cells.iter().copied();
                if let (Some(&lc), Some(fc)) = (cells.last(), fcells.next()) {
                    if let NodeKind::Cell(items) = self.out.kind(fc).clone() {
                        if let NodeKind::Cell(c) = &mut self.out.node_mut(lc).kind {
                            c.extend(items);
                        }
                    }
                }
                cells.extend(fcells);
                self.out.node_mut(last).kind = NodeKind::Row(Box::new(Row {
                    cells,
                    end: frow.end,
                }));
            } else {
                target.push(first);
            }
        }
        target.extend(src_rows);
        self.out.node_mut(rows_id).kind = NodeKind::Rows(target);
    }

    /// The cells of a row as loose material: their items with `&` between them, then the
    /// row end.
    fn flatten_row(&mut self, cells: &[NodeId], end: Option<NodeId>, span: Span) -> Vec<NodeId> {
        let mut v = Vec::new();
        for (i, &c) in cells.iter().enumerate() {
            if i > 0 {
                v.push(self.emit_node(NodeKind::AlignMark, span, None));
            }
            if let NodeKind::Cell(it) = self.out.kind(c) {
                v.extend(it.iter().copied());
            }
        }
        v.extend(end);
        v
    }

    /// A row end (`\\`, `\tabularnewline`) or an `&`.
    fn is_cell_break(&self, n: NodeId) -> bool {
        match self.out.kind(n) {
            NodeKind::Command(k) => matches!(self.out.str(k.name), "\\" | "tabularnewline"),
            NodeKind::AlignMark => true,
            _ => false,
        }
    }

    /// Rows of loose alignment material, split at its row ends and `&`s; the last row
    /// is unterminated.
    fn rows_of(&mut self, nodes: Vec<NodeId>) -> Vec<NodeId> {
        let span = nodes
            .first()
            .map_or(Span::empty(self.src.file, 0), |&n| self.out.span(n));
        let mut rows = Vec::new();
        let mut cells = Vec::new();
        let mut seg = Vec::new();
        for n in nodes {
            if !self.is_cell_break(n) {
                seg.push(n);
                continue;
            }
            let cell = self.emit_node(NodeKind::Cell(std::mem::take(&mut seg)), span, None);
            cells.push(cell);
            if !matches!(self.out.kind(n), NodeKind::AlignMark) {
                let row = Row {
                    cells: std::mem::take(&mut cells),
                    end: Some(n),
                };
                rows.push(self.emit_node(NodeKind::Row(Box::new(row)), span, None));
            }
        }
        let cell = self.emit_node(NodeKind::Cell(seg), span, None);
        cells.push(cell);
        let row = Row { cells, end: None };
        rows.push(self.emit_node(NodeKind::Row(Box::new(row)), span, None));
        rows
    }

    fn extend_last_cell(&mut self, row: NodeId, nodes: Vec<NodeId>) {
        let NodeKind::Row(r) = self.out.kind(row) else {
            return;
        };
        let Some(&cell) = r.cells.last() else { return };
        if let NodeKind::Cell(c) = &mut self.out.node_mut(cell).kind {
            c.extend(nodes);
        }
    }

    fn close_container(&mut self, id: NodeId) {
        match &mut self.out.node_mut(id).kind {
            NodeKind::Environment(e) => {
                e.dangling = false;
                // closed by the end code of the user environment
                e.end_span.get_or_insert(e.begin_span);
            }
            NodeKind::Math(m) => m.dangling = false,
            _ => {}
        }
    }

    /// Splices a user environment's body into what its begin code left open (D-002).
    fn merge(
        &mut self,
        mut prefix: Vec<NodeId>,
        inner: Vec<NodeId>,
        suffix: Vec<NodeId>,
    ) -> Vec<NodeId> {
        self.absorb_after_dangling(&mut prefix);
        let chain = self.dangling_chain(&prefix);
        // split the end code at its closers
        let mut segs: Vec<Vec<NodeId>> = vec![Vec::new()];
        for n in suffix {
            if matches!(self.out.kind(n), NodeKind::Closer(_)) {
                segs.push(Vec::new());
            } else if let Some(s) = segs.last_mut() {
                s.push(n);
            }
        }
        if chain.is_empty() {
            prefix.extend(inner);
            for s in segs {
                prefix.extend(s);
            }
            return prefix;
        }
        let mut open = chain.len();
        self.append_into(chain[open - 1], inner);
        let mut segs = segs.into_iter();
        if let Some(s0) = segs.next() {
            self.append_into(chain[open - 1], s0);
        }
        for seg in segs {
            if open > 0 {
                self.close_container(chain[open - 1]);
                open -= 1;
            }
            if open == 0 {
                prefix.extend(seg);
            } else {
                self.append_into(chain[open - 1], seg);
            }
        }
        for &c in &chain[..open] {
            self.close_container(c);
        }
        prefix
    }
}

fn assign_op(name: &str) -> Option<AssignOp> {
    Some(match name {
        "newlength" => AssignOp::NewLength,
        "setlength" => AssignOp::SetLength,
        "addtolength" => AssignOp::AddToLength,
        "settowidth" => AssignOp::SetToWidth,
        "settoheight" => AssignOp::SetToHeight,
        "settodepth" => AssignOp::SetToDepth,
        "newcounter" => AssignOp::NewCounter,
        "setcounter" => AssignOp::SetCounter,
        "addtocounter" => AssignOp::AddToCounter,
        "stepcounter" => AssignOp::StepCounter,
        "refstepcounter" => AssignOp::RefStepCounter,
        _ => return None,
    })
}
