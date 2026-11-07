//! The AST (SPEC §3): an arena of [`Node`]s addressed by [`NodeId`], with interned
//! strings ([`Sym`]) and a [`Span`] on every node (§2.6).
//!
//! The same node types are used for the parser output and for the expanded AST that the
//! expander (§4) hands to the document-model builder. Some kinds only occur in one of
//! them; this is noted on each variant.

use crate::signature::Signature;
use crate::sigtable::{CondKind, DefForm, FxHashMap, Unsupported};
use folio_diag::{FileId, Span};
use std::fmt::Write as _;
use std::sync::Arc;

/// Index of a node in an [`Ast`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// An interned string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sym(pub u32);

/// String interner owned by an [`Ast`].
#[derive(Clone, Debug, Default)]
pub struct Interner {
    map: FxHashMap<Arc<str>, Sym>,
    strs: Vec<Arc<str>>,
}

impl Interner {
    /// Interns `s`.
    pub fn intern(&mut self, s: &str) -> Sym {
        if let Some(&sym) = self.map.get(s) {
            return sym;
        }
        let sym = Sym(self.strs.len() as u32);
        let a: Arc<str> = Arc::from(s);
        self.strs.push(a.clone());
        self.map.insert(a, sym);
        sym
    }

    /// The string for `sym` (empty for a foreign symbol).
    pub fn get(&self, sym: Sym) -> &str {
        self.strs.get(sym.0 as usize).map_or("", |s| s)
    }

    /// Looks `s` up without interning it.
    pub fn find(&self, s: &str) -> Option<Sym> {
        self.map.get(s).copied()
    }
}

/// TeX's math atom classes (SPEC §5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AtomClass {
    /// Ordinary
    Ord,
    /// Large operator
    Op,
    /// Binary operator
    Bin,
    /// Relation
    Rel,
    /// Opening delimiter
    Open,
    /// Closing delimiter
    Close,
    /// Punctuation
    Punct,
    /// Inner (fractions, `\left..\right`)
    Inner,
}

impl AtomClass {
    /// The class TeX assigns to a character in math mode (its default mathcode class).
    pub fn of_char(c: char) -> AtomClass {
        match c {
            '+' | '-' | '*' => AtomClass::Bin,
            '=' | '<' | '>' | ':' => AtomClass::Rel,
            '(' | '[' => AtomClass::Open,
            ')' | ']' | '!' | '?' => AtomClass::Close,
            ',' | ';' => AtomClass::Punct,
            _ => AtomClass::Ord,
        }
    }

    fn name(self) -> &'static str {
        match self {
            AtomClass::Ord => "ord",
            AtomClass::Op => "op",
            AtomClass::Bin => "bin",
            AtomClass::Rel => "rel",
            AtomClass::Open => "open",
            AtomClass::Close => "close",
            AtomClass::Punct => "punct",
            AtomClass::Inner => "inner",
        }
    }
}

/// How an argument was delimited in the source (determines how it prints).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArgShape {
    /// `{..}` (`m`, `g`, or a single item, §3.4)
    Brace,
    /// `[..]` (`o`, `O`)
    Bracket,
    /// `*` (`s`)
    Star,
    /// A token flag (`t<c>`)
    Token(char),
    /// `<a>..<b>` (`r`, `R`, `d`, `D`)
    Delimited(char, char),
    /// `<c>{..}` (one `e`/`E` embellishment)
    Embellishment(char),
    /// Verbatim (`v`): braced if the char is `{`, else delimited by it.
    Verbatim(char),
    /// The material before a TeX parameter delimiter (`\def\bal#1\eal`, §4.1).
    Until,
}

/// The value of an argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgValue {
    /// An optional argument that is not present (xparse's `-NoValue-`).
    Absent,
    /// A star/token flag: present or not.
    Bool(bool),
    /// Parsed content.
    Nodes(Vec<NodeId>),
    /// Raw verbatim text (§2.5).
    Verbatim(Sym),
}

/// One argument of a command or environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arg {
    /// How it was written.
    pub shape: ArgShape,
    /// What it holds.
    pub value: ArgValue,
    /// Whether its content was parsed in math mode.
    pub math: bool,
    /// Source span including delimiters (`None` if absent).
    pub span: Option<Span>,
}

impl Arg {
    /// The parsed nodes, if the argument holds nodes.
    pub fn nodes(&self) -> Option<&[NodeId]> {
        match &self.value {
            ArgValue::Nodes(n) => Some(n),
            _ => None,
        }
    }
}

/// A command use `\name args` (§3.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// The name without backslash (`section`, `\\`, `,`).
    pub name: Sym,
    /// Arguments, in signature order (or greedy order for unknown commands, §3.3).
    pub args: Vec<Arg>,
    /// `false` if the command had no signature (§3.3).
    pub known: bool,
    /// Arguments do not open definition scopes.
    pub transparent: bool,
}

/// An environment `\begin{name}args body \end{name}` (§3.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    /// The environment name.
    pub name: Sym,
    /// Arguments after `\begin{name}`.
    pub args: Vec<Arg>,
    /// The body. For alignment environments it is a single [`NodeKind::Rows`] node; for
    /// verbatim environments a single [`NodeKind::VerbatimText`] node (for an `Echo`
    /// environment, D-082, followed by a [`NodeKind::Group`] of the body parsed).
    pub body: Vec<NodeId>,
    /// The body is math.
    pub math: bool,
    /// `false` if the environment had no signature.
    pub known: bool,
    /// Span of `\begin{name}` (without arguments).
    pub begin_span: Span,
    /// Span of `\end{name}`, if it was found.
    pub end_span: Option<Span>,
    /// Only in macro bodies: the environment is left open for the use site (D-002).
    pub dangling: bool,
}

/// How math was delimited.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathDelim {
    /// `$..$`
    Dollar,
    /// `\(..\)`
    Paren,
    /// `\[..\]`
    Bracket,
    /// `$$..$$` (deprecated, D-006)
    DoubleDollar,
}

impl MathDelim {
    /// `true` for display math.
    pub fn is_display(self) -> bool {
        matches!(self, MathDelim::Bracket | MathDelim::DoubleDollar)
    }
}

/// A math formula delimited by `$`, `\(`, `\[` or `$$`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Math {
    /// The delimiters.
    pub delim: MathDelim,
    /// The math list.
    pub body: Vec<NodeId>,
    /// Only in macro bodies: left open for the use site (D-002).
    pub dangling: bool,
}

/// A base with sub/superscripts and primes (`x_1^2`, `f'`, `\sum\limits_{i}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scripts {
    /// The nucleus, absent for `{}^2` style or a script at list start.
    pub base: Option<NodeId>,
    /// Superscript list.
    pub sup: Option<Vec<NodeId>>,
    /// Subscript list.
    pub sub: Option<Vec<NodeId>>,
    /// Number of `'` primes (they precede the superscript).
    pub primes: u8,
    /// `\limits` (`Some(true)`) / `\nolimits` (`Some(false)`).
    pub limits: Option<bool>,
}

/// A delimiter after `\left`, `\middle` or `\right`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delim {
    /// The delimiter as written: `"("`, `"."`, `"\\langle"`, `"\\{"`.
    pub text: Sym,
    /// Its span.
    pub span: Span,
}

/// `\left<d> .. \middle<d> .. \right<d>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftRight {
    /// The `\left` delimiter.
    pub left: Delim,
    /// The `\middle` delimiters.
    pub middles: Vec<Delim>,
    /// The `\right` delimiter (absent after an error).
    pub right: Option<Delim>,
    /// The math lists between the delimiters (`middles.len() + 1` of them).
    pub segments: Vec<Vec<NodeId>>,
}

/// One row of an alignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The cells ([`NodeKind::Cell`] nodes), separated by `&` in the source.
    pub cells: Vec<NodeId>,
    /// The row terminator (a `\\`/`\tabularnewline`/`\cr` [`NodeKind::Command`]), absent
    /// for the last row.
    pub end: Option<NodeId>,
}

/// A conditional (§4.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conditional {
    /// The `\if..` name, without backslash.
    pub name: Sym,
    /// Its kind.
    pub kind: CondKind,
    /// The operands of a structural test (§4.4): the control sequence after
    /// `\ifdefined`, the material up to `\endcsname` after `\ifcsname`, the two
    /// tokens after `\ifx`. Empty for other kinds.
    pub test: Vec<NodeId>,
    /// The *true* branch, then one more per `\or` (`\ifcase`).
    pub branches: Vec<Vec<NodeId>>,
    /// The `\else` branch.
    pub else_branch: Option<Vec<NodeId>>,
    /// `\fi` was found.
    pub closed: bool,
}

/// A macro or environment definition (§4.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// Which definition form.
    pub form: DefForm,
    /// The command actually used (may differ from the form's usual name after `\let`).
    pub cmd: Sym,
    /// `*` form (`\newcommand*`).
    pub star: bool,
    /// Document-wide (`\global`, `\gdef`, `\xdef`).
    pub global: bool,
    /// The defined command (without backslash) or environment name.
    pub name: Sym,
    /// The argument signature of the defined macro.
    pub signature: Signature,
    /// `\newcommand`'s `[n]`, as written.
    pub nargs: Option<u8>,
    /// The xparse signature text (`\NewDocumentCommand`) or `\def` parameter text.
    pub sig_text: Option<Sym>,
    /// Parsed defaults, one entry per signature argument.
    pub defaults: Vec<Option<Vec<NodeId>>>,
    /// The body (begin code for environments), parsed in text mode.
    pub body: Vec<NodeId>,
    /// The body parsed in math mode (commands only), used when the macro is expanded
    /// inside math (§4.2).
    pub math_body: Option<Vec<NodeId>>,
    /// End code (environments), with [`NodeKind::Closer`] nodes for the environments the
    /// begin code left open.
    pub end_body: Vec<NodeId>,
    /// Template nesting level of the body: 0 for a top-level definition. A parameter
    /// `#..#n` of depth `d` refers to the definition at level `d`.
    pub level: u8,
    /// Whether the definition takes effect (`false` e.g. for `\newcommand` of an existing
    /// command, or a delimited `\def`).
    pub effective: bool,
}

/// What `\let` copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LetTarget {
    /// A control sequence (name without backslash).
    Command(Sym),
    /// A character.
    Char(char),
}

/// `\let\a\b`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LetDef {
    /// The command actually used.
    pub cmd: Sym,
    /// `\global\let`.
    pub global: bool,
    /// The new name.
    pub name: Sym,
    /// What it becomes an alias of (snapshot semantics, §4.1).
    pub target: LetTarget,
}

/// Length/counter operations (§4.5), produced by the expander.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssignOp {
    /// `\newlength`
    NewLength,
    /// `\setlength`
    SetLength,
    /// `\addtolength`
    AddToLength,
    /// `\settowidth`
    SetToWidth,
    /// `\settoheight`
    SetToHeight,
    /// `\settodepth`
    SetToDepth,
    /// `\newcounter` (value: the optional parent counter)
    NewCounter,
    /// `\setcounter`
    SetCounter,
    /// `\addtocounter`
    AddToCounter,
    /// `\stepcounter`
    StepCounter,
    /// `\refstepcounter`
    RefStepCounter,
}

/// A dimension unit (§4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    /// pt
    Pt,
    /// bp
    Bp,
    /// mm
    Mm,
    /// cm
    Cm,
    /// in
    In,
    /// pc
    Pc,
    /// dd
    Dd,
    /// cc
    Cc,
    /// sp
    Sp,
    /// em
    Em,
    /// ex
    Ex,
    /// mu (math units)
    Mu,
    /// fil, fill, filll (order 1..3)
    Fil(u8),
    /// A length register such as `\textwidth`.
    Register(Sym),
}

impl Unit {
    /// Every unit keyword (TeX §458; `true` is a prefix handled by the parser). The
    /// absolute ones must agree with `folio_layout::Unit` (tested in folio-doc, which
    /// sees both crates; syntax cannot depend on layout).
    pub const KEYWORDS: &'static [(&'static str, Unit)] = &[
        ("pt", Unit::Pt),
        ("bp", Unit::Bp),
        ("mm", Unit::Mm),
        ("cm", Unit::Cm),
        ("in", Unit::In),
        ("pc", Unit::Pc),
        ("dd", Unit::Dd),
        ("cc", Unit::Cc),
        ("sp", Unit::Sp),
        ("em", Unit::Em),
        ("ex", Unit::Ex),
        ("mu", Unit::Mu),
        ("fil", Unit::Fil(1)),
        ("fill", Unit::Fil(2)),
        ("filll", Unit::Fil(3)),
    ];

    /// Parses a unit keyword, ignoring case as TeX does.
    pub fn from_keyword(word: &str) -> Option<Unit> {
        let w = word.to_ascii_lowercase();
        Self::KEYWORDS
            .iter()
            .find(|(k, _)| *k == w)
            .map(|&(_, u)| u)
    }

    /// The keyword of a unit; `None` for a register.
    pub fn keyword(self) -> Option<&'static str> {
        Self::KEYWORDS
            .iter()
            .find(|(_, u)| *u == self)
            .map(|&(k, _)| k)
    }

    /// `true` for the absolute units (`pt` … `sp`), the ones with a fixed size.
    pub fn is_absolute(self) -> bool {
        !matches!(
            self,
            Unit::Em | Unit::Ex | Unit::Mu | Unit::Fil(_) | Unit::Register(_)
        )
    }
}

/// `factor × unit`, the factor in fixed point (1/65536), like TeX's scaled points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Dimen {
    /// Factor × 65536.
    pub factor: i64,
    /// Unit.
    pub unit: Unit,
}

/// A glue value `natural plus stretch minus shrink`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Glue {
    /// Natural size.
    pub natural: Dimen,
    /// Stretch, if given.
    pub stretch: Option<Dimen>,
    /// Shrink, if given.
    pub shrink: Option<Dimen>,
}

/// A literal value of an assignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssignValue {
    /// A length or glue (`1.5pt plus 1fil`, `0.5\textwidth`).
    Glue(Glue),
    /// An integer (counters).
    Int(i64),
}

/// A parsed length or counter operation (§4.5), evaluated in P3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assignment {
    /// The operation.
    pub op: AssignOp,
    /// The length register (command name) or counter name.
    pub target: Sym,
    /// The value argument (empty for `\newlength`, `\stepcounter`, ...).
    pub value: Vec<NodeId>,
    /// The value parsed as glue/dimension or integer, when it is a literal.
    pub parsed: Option<AssignValue>,
    /// `\global` prefix.
    pub global: bool,
}

/// The node kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// The file root.
    Root(Vec<NodeId>),
    /// A run of letters/other characters.
    Text(Sym),
    /// Inter-word space (§2.4).
    Space,
    /// Paragraph break (§2.4).
    ParBreak,
    /// `~`
    Tilde,
    /// `% ...` (text after `%`).
    Comment(Sym),
    /// `{..}`
    Group(Vec<NodeId>),
    /// A command.
    Command(Box<Command>),
    /// An environment.
    Environment(Box<Environment>),
    /// Inline or display math.
    Math(Box<Math>),
    /// Raw text of a verbatim environment.
    VerbatimText(Sym),
    /// The body of an alignment: [`NodeKind::Row`] nodes.
    Rows(Vec<NodeId>),
    /// One alignment row.
    Row(Box<Row>),
    /// One alignment cell.
    Cell(Vec<NodeId>),
    /// `&` where it is not a cell separator (macro bodies, error recovery).
    AlignMark,
    /// `#n` in a macro body: parameter `number` of the definition `depth` levels out.
    Param {
        /// 1..9
        number: u8,
        /// 0 for `#n`, 1 for `##n`, 2 for `####n`, ...
        depth: u8,
    },
    /// A character atom in math.
    MathChar {
        /// The character.
        ch: char,
        /// Its atom class.
        class: AtomClass,
    },
    /// A zero-argument math symbol command (`\alpha`, `\sum`, `\leq`).
    MathSymbol {
        /// Command name without backslash.
        name: Sym,
        /// Its atom class.
        class: AtomClass,
    },
    /// Sub/superscripts.
    Scripts(Box<Scripts>),
    /// `\left..\right`.
    LeftRight(Box<LeftRight>),
    /// A conditional.
    Conditional(Box<Conditional>),
    /// A definition.
    Definition(Box<Definition>),
    /// `\let`.
    Let(Box<LetDef>),
    /// Macro bodies only: `\end{name}` (or `\]`) closing an environment opened outside
    /// the body (D-002).
    Closer(Sym),
    /// Expanded AST only: a length/counter operation (§4.5).
    Assignment(Box<Assignment>),
    /// Expanded AST only: the value of an `s`/`t` argument substituted for `#n`.
    BoolValue(bool),
    /// Expanded AST only: an absent optional argument substituted for `#n`.
    NoValue,
}

/// A node: kind plus span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// What the node is.
    pub kind: NodeKind,
    /// Where it is in the source (for expanded nodes: where its text was written, e.g. in
    /// a macro body).
    pub span: Span,
    /// Expanded AST only: the span of the outermost macro use this node came from.
    pub origin: Option<Span>,
}

/// A use of an unknown command or environment, for reports (§3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownUse {
    /// Name without backslash.
    pub name: Sym,
    /// First use.
    pub first: Span,
    /// Number of uses.
    pub count: u32,
}

/// A hit of a §9.3 construct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedHit {
    /// Which construct.
    pub kind: Unsupported,
    /// The command name that triggered it.
    pub name: Sym,
    /// Where.
    pub span: Span,
    /// The executed package (§5.8) whose code contains it; such hits are skipped and do
    /// not make the document need the fallback.
    pub package: Option<Sym>,
    /// Found in a macro body outside package code (SPEC §9.3): reported by the expander
    /// only when the body is expanded in the document, so an unused definition never
    /// needs the fallback. The expander removes these from its `unsupported` list.
    pub deferred: bool,
}

/// `true` if a definition of `name` with this body declares a native table instead of
/// a macro (SPEC §5.8): a sectioning command defined as a call of `\@startsection`, or a
/// size command (`\normalsize`, ...) whose body sets the size with `\@setfontsize`,
/// `\@setsize` or `\fontsize`. Such definitions are kept in the tree for the document
/// stage, and the command keeps its built-in signature and meaning.
pub fn native_redefinition(ast: &Ast, name: &str, body: &[NodeId]) -> bool {
    let first = body
        .iter()
        .copied()
        .find(|&n| !matches!(ast.kind(n), NodeKind::Space | NodeKind::Comment(_)));
    let cmd_name = |n: NodeId| match ast.kind(n) {
        NodeKind::Command(c) => Some(ast.str(c.name)),
        _ => None,
    };
    match name {
        "part" | "chapter" | "section" | "subsection" | "subsubsection" | "paragraph"
        | "subparagraph" => first.and_then(cmd_name) == Some("@startsection"),
        "tiny" | "scriptsize" | "footnotesize" | "small" | "normalsize" | "large" | "Large"
        | "LARGE" | "huge" | "Huge" => body
            .iter()
            .any(|&n| matches!(cmd_name(n), Some("@setfontsize" | "@setsize" | "fontsize"))),
        _ => false,
    }
}

/// `true` if a redefinition of environment `name` with this begin code keeps the native
/// environment (SPEC §5.8): `figure`/`table` (and starred) redefined around LaTeX's
/// internal `\@float`/`\@dblfloat`.
pub fn native_env_redefinition(ast: &Ast, name: &str, begin: &[NodeId]) -> bool {
    matches!(name, "figure" | "table" | "figure*" | "table*")
        && begin.iter().any(|&n| {
            matches!(ast.kind(n), NodeKind::Command(c)
                if matches!(ast.str(c.name), "@float" | "@dblfloat"))
        })
}

/// Statistics collected while parsing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParseStats {
    /// Unknown commands (§3.3), in first-use order.
    pub unknown_commands: Vec<UnknownUse>,
    /// Unknown environments, in first-use order.
    pub unknown_environments: Vec<UnknownUse>,
    /// Packages without a built-in module (§5.8).
    pub unknown_packages: Vec<UnknownUse>,
    /// Unsupported constructs (§9.3), in source order.
    pub unsupported: Vec<UnsupportedHit>,
    /// The `\newif` booleans at the end of the expansion (name without `if`, value),
    /// sorted: what packages decided that only the page output needs (§5.8, the
    /// submission line-number rulers).
    pub booleans: Vec<(String, bool)>,
    /// The executed package and class regions (§5.8): name and the byte range of its
    /// spliced source, innermost last when nested. The document stage names the file a
    /// redefinition of a kernel command came from (§5.8 "Redefinitions", ADR-0017).
    pub package_regions: Vec<(String, u32, u32)>,
}

/// The node arena: fixed-size chunks, not one vector. A long document has millions of
/// nodes; a doubling vector would keep up to half of them as spare capacity and, while
/// it grows, hold the old and the new buffer at once (the peak of a book's compile).
#[derive(Clone, Debug, Default)]
struct Arena {
    chunks: Vec<Vec<Node>>,
    len: usize,
}

impl Arena {
    /// Nodes per chunk (a power of two: ids split into chunk and offset by shifts).
    const CHUNK_BITS: u32 = 12;
    const CHUNK: usize = 1 << Self::CHUNK_BITS;

    fn push(&mut self, n: Node) -> NodeId {
        let id = NodeId(self.len as u32);
        match self.chunks.last_mut() {
            Some(c) if c.len() < Self::CHUNK => c.push(n),
            _ => {
                let mut c = Vec::with_capacity(Self::CHUNK);
                c.push(n);
                self.chunks.push(c);
            }
        }
        self.len += 1;
        id
    }

    fn get(&self, id: NodeId) -> &Node {
        let i = id.0 as usize;
        &self.chunks[i >> Self::CHUNK_BITS][i & (Self::CHUNK - 1)]
    }

    fn get_mut(&mut self, id: NodeId) -> &mut Node {
        let i = id.0 as usize;
        &mut self.chunks[i >> Self::CHUNK_BITS][i & (Self::CHUNK - 1)]
    }

    /// Releases the spare capacity of the last chunk.
    fn shrink_to_fit(&mut self) {
        if let Some(c) = self.chunks.last_mut() {
            c.shrink_to_fit();
        }
    }
}

/// An AST: the node arena, the interner and the root.
#[derive(Clone, Debug)]
pub struct Ast {
    /// The file this AST was parsed from.
    pub file: FileId,
    nodes: Arena,
    /// Interned strings.
    pub interner: Interner,
    /// The root ([`NodeKind::Root`]).
    pub root: NodeId,
    /// Parse statistics (unknown commands, unsupported constructs).
    pub stats: ParseStats,
}

impl Ast {
    /// An AST with an empty root.
    pub fn new(file: FileId) -> Self {
        let mut ast = Ast {
            file,
            nodes: Arena::default(),
            interner: Interner::default(),
            root: NodeId(0),
            stats: ParseStats::default(),
        };
        ast.root = ast.push(NodeKind::Root(Vec::new()), Span::empty(file, 0));
        ast
    }

    /// Adds a node and returns its id.
    pub fn push(&mut self, kind: NodeKind, span: Span) -> NodeId {
        self.nodes.push(Node {
            kind,
            span,
            origin: None,
        })
    }

    /// Releases the spare capacity of the node arena (a finished AST: the expanded one
    /// lives until the PDF is written).
    pub fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
    }

    /// Adds a node with an origin span.
    pub fn push_with_origin(&mut self, kind: NodeKind, span: Span, origin: Option<Span>) -> NodeId {
        self.nodes.push(Node { kind, span, origin })
    }

    /// The node with id `id`.
    ///
    /// # Panics
    /// If `id` does not belong to this AST (a programming error).
    pub fn node(&self, id: NodeId) -> &Node {
        self.nodes.get(id)
    }

    /// Mutable access to a node.
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        self.nodes.get_mut(id)
    }

    /// The kind of node `id`.
    pub fn kind(&self, id: NodeId) -> &NodeKind {
        &self.node(id).kind
    }

    /// The span of node `id`.
    pub fn span(&self, id: NodeId) -> Span {
        self.node(id).span
    }

    /// Number of nodes in the arena (including unreachable ones).
    pub fn len(&self) -> usize {
        self.nodes.len
    }

    /// `true` if the arena holds only the root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len <= 1
    }

    /// Interns a string.
    pub fn intern(&mut self, s: &str) -> Sym {
        self.interner.intern(s)
    }

    /// The string for a symbol.
    pub fn str(&self, sym: Sym) -> &str {
        self.interner.get(sym)
    }

    /// The root's children.
    pub fn root_children(&self) -> &[NodeId] {
        match self.kind(self.root) {
            NodeKind::Root(c) => c,
            _ => &[],
        }
    }

    /// The command name of a command node, if it is one.
    pub fn command_name(&self, id: NodeId) -> Option<&str> {
        match self.kind(id) {
            NodeKind::Command(c) => Some(self.str(c.name)),
            _ => None,
        }
    }

    /// All direct children of a node, in order (arguments, bodies, branches, ...).
    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let args = |out: &mut Vec<NodeId>, args: &[Arg]| {
            for a in args {
                if let ArgValue::Nodes(n) = &a.value {
                    out.extend_from_slice(n);
                }
            }
        };
        match self.kind(id) {
            NodeKind::Root(c) | NodeKind::Group(c) | NodeKind::Rows(c) | NodeKind::Cell(c) => {
                out.extend_from_slice(c);
            }
            NodeKind::Command(c) => args(&mut out, &c.args),
            NodeKind::Environment(e) => {
                args(&mut out, &e.args);
                out.extend_from_slice(&e.body);
            }
            NodeKind::Math(m) => out.extend_from_slice(&m.body),
            NodeKind::Row(r) => {
                out.extend_from_slice(&r.cells);
                out.extend(r.end);
            }
            NodeKind::Scripts(s) => {
                out.extend(s.base);
                if let Some(v) = &s.sup {
                    out.extend_from_slice(v);
                }
                if let Some(v) = &s.sub {
                    out.extend_from_slice(v);
                }
            }
            NodeKind::LeftRight(l) => {
                for s in &l.segments {
                    out.extend_from_slice(s);
                }
            }
            NodeKind::Conditional(c) => {
                out.extend_from_slice(&c.test);
                for b in &c.branches {
                    out.extend_from_slice(b);
                }
                if let Some(b) = &c.else_branch {
                    out.extend_from_slice(b);
                }
            }
            NodeKind::Definition(d) => {
                for n in d.defaults.iter().flatten() {
                    out.extend_from_slice(n);
                }
                out.extend_from_slice(&d.body);
                if let Some(m) = &d.math_body {
                    out.extend_from_slice(m);
                }
                out.extend_from_slice(&d.end_body);
            }
            NodeKind::Assignment(a) => out.extend_from_slice(&a.value),
            NodeKind::Text(_)
            | NodeKind::Space
            | NodeKind::ParBreak
            | NodeKind::Tilde
            | NodeKind::Comment(_)
            | NodeKind::VerbatimText(_)
            | NodeKind::AlignMark
            | NodeKind::Param { .. }
            | NodeKind::MathChar { .. }
            | NodeKind::MathSymbol { .. }
            | NodeKind::Let(_)
            | NodeKind::Closer(_)
            | NodeKind::BoolValue(_)
            | NodeKind::NoValue => {}
        }
        out
    }

    /// Visits every node reachable from `id` (pre-order), without recursion.
    pub fn walk(&self, id: NodeId, mut f: impl FnMut(NodeId)) {
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            f(n);
            let mut c = self.children(n);
            c.reverse();
            stack.extend(c);
        }
    }

    /// Concatenated text of a node list (`Text`, `Space`, `Tilde`, `MathChar`), or `None`
    /// if it contains anything else.
    pub fn plain_text(&self, ids: &[NodeId]) -> Option<String> {
        let mut s = String::new();
        for &id in ids {
            match self.kind(id) {
                NodeKind::Text(t) => s.push_str(self.str(*t)),
                NodeKind::Space | NodeKind::Tilde => s.push(' '),
                NodeKind::MathChar { ch, .. } => s.push(*ch),
                NodeKind::Comment(_) => {}
                NodeKind::Group(c) => s.push_str(&self.plain_text(c)?),
                _ => return None,
            }
        }
        Some(s)
    }

    /// Formats an assignment value, e.g. `1.5pt plus 1fil` or `0.5\\textwidth`.
    #[allow(clippy::cast_precision_loss)] // display only
    pub fn fmt_value(&self, v: AssignValue) -> String {
        let dimen = |d: Dimen| {
            let f = d.factor as f64 / 65536.0;
            let u = match d.unit {
                Unit::Register(r) => format!("\\{}", self.str(r)),
                Unit::Fil(n) => format!("fi{}", "l".repeat(n as usize)),
                other => other.keyword().unwrap_or_default().to_owned(),
            };
            format!("{f}{u}")
        };
        match v {
            AssignValue::Int(i) => i.to_string(),
            AssignValue::Glue(g) => {
                let mut s = dimen(g.natural);
                if let Some(st) = g.stretch {
                    s.push_str(" plus ");
                    s.push_str(&dimen(st));
                }
                if let Some(sh) = g.shrink {
                    s.push_str(" minus ");
                    s.push_str(&dimen(sh));
                }
                s
            }
        }
    }

    /// A readable, indented dump of the tree (used for snapshot tests). With `spans`,
    /// every line ends with the node's byte range.
    pub fn dump(&self, spans: bool) -> String {
        let mut out = String::new();
        Dumper {
            ast: self,
            spans,
            out: &mut out,
        }
        .node(self.root, 0);
        out
    }

    /// Dump of one subtree.
    pub fn dump_node(&self, id: NodeId, spans: bool) -> String {
        let mut out = String::new();
        Dumper {
            ast: self,
            spans,
            out: &mut out,
        }
        .node(id, 0);
        out
    }
}

struct Dumper<'a> {
    ast: &'a Ast,
    spans: bool,
    out: &'a mut String,
}

impl Dumper<'_> {
    fn line(&mut self, depth: usize, text: &str, id: Option<NodeId>) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        if self.spans {
            if let Some(id) = id {
                let s = self.ast.span(id);
                let _ = write!(self.out, " @{}..{}", s.start, s.end);
            }
        }
        self.out.push('\n');
    }

    fn list(&mut self, label: &str, ids: &[NodeId], depth: usize) {
        if ids.is_empty() {
            self.line(depth, &format!("{label}: []"), None);
            return;
        }
        self.line(depth, &format!("{label}:"), None);
        for &c in ids {
            self.node(c, depth + 1);
        }
    }

    fn args(&mut self, args: &[Arg], depth: usize) {
        for a in args {
            let shape = match a.shape {
                ArgShape::Brace => "{}".to_owned(),
                ArgShape::Bracket => "[]".to_owned(),
                ArgShape::Star => "*".to_owned(),
                ArgShape::Token(c) => format!("t{c}"),
                ArgShape::Delimited(o, c) => format!("{o}{c}"),
                ArgShape::Embellishment(c) => format!("e{c}"),
                ArgShape::Verbatim(c) => format!("v{c}"),
                ArgShape::Until => "u".to_owned(),
            };
            let mode = if a.math { " math" } else { "" };
            match &a.value {
                ArgValue::Absent => self.line(depth, &format!("arg {shape}: absent"), None),
                ArgValue::Bool(b) => self.line(depth, &format!("arg {shape}: {b}"), None),
                ArgValue::Verbatim(s) => {
                    self.line(
                        depth,
                        &format!("arg {shape}: verbatim {:?}", self.ast.str(*s)),
                        None,
                    );
                }
                ArgValue::Nodes(n) => self.list(&format!("arg {shape}{mode}"), n, depth),
            }
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per node kind
    fn node(&mut self, id: NodeId, depth: usize) {
        let ast = self.ast;
        match ast.kind(id) {
            NodeKind::Root(c) => {
                self.line(depth, "Root", Some(id));
                for &n in c {
                    self.node(n, depth + 1);
                }
            }
            NodeKind::Text(t) => self.line(depth, &format!("Text {:?}", ast.str(*t)), Some(id)),
            NodeKind::Space => self.line(depth, "Space", Some(id)),
            NodeKind::ParBreak => self.line(depth, "ParBreak", Some(id)),
            NodeKind::Tilde => self.line(depth, "Tilde", Some(id)),
            NodeKind::Comment(t) => {
                self.line(depth, &format!("Comment {:?}", ast.str(*t)), Some(id));
            }
            NodeKind::Group(c) => {
                self.line(depth, "Group", Some(id));
                for &n in c {
                    self.node(n, depth + 1);
                }
            }
            NodeKind::Command(c) => {
                let unk = if c.known { "" } else { " (unknown)" };
                self.line(
                    depth,
                    &format!("Command \\{}{unk}", ast.str(c.name)),
                    Some(id),
                );
                self.args(&c.args, depth + 1);
            }
            NodeKind::Environment(e) => {
                let mut flags = String::new();
                if !e.known {
                    flags.push_str(" (unknown)");
                }
                if e.math {
                    flags.push_str(" math");
                }
                if e.dangling {
                    flags.push_str(" dangling");
                }
                if e.end_span.is_none() && !e.dangling {
                    flags.push_str(" unclosed");
                }
                self.line(depth, &format!("Env {}{flags}", ast.str(e.name)), Some(id));
                self.args(&e.args, depth + 1);
                self.list("body", &e.body, depth + 1);
            }
            NodeKind::Math(m) => {
                let d = if m.dangling { " dangling" } else { "" };
                self.line(depth, &format!("Math {:?}{d}", m.delim), Some(id));
                for &n in &m.body {
                    self.node(n, depth + 1);
                }
            }
            NodeKind::VerbatimText(t) => {
                self.line(depth, &format!("VerbatimText {:?}", ast.str(*t)), Some(id));
            }
            NodeKind::Rows(r) => {
                self.line(depth, "Rows", Some(id));
                for &n in r {
                    self.node(n, depth + 1);
                }
            }
            NodeKind::Row(r) => {
                self.line(depth, "Row", Some(id));
                for &c in &r.cells {
                    self.node(c, depth + 1);
                }
                if let Some(e) = r.end {
                    self.line(depth + 1, "end:", None);
                    self.node(e, depth + 2);
                }
            }
            NodeKind::Cell(c) => {
                self.line(depth, "Cell", Some(id));
                for &n in c {
                    self.node(n, depth + 1);
                }
            }
            NodeKind::AlignMark => self.line(depth, "AlignMark", Some(id)),
            NodeKind::Param { number, depth: d } => {
                self.line(depth, &format!("Param #{number} depth {d}"), Some(id));
            }
            NodeKind::MathChar { ch, class } => {
                self.line(depth, &format!("Char {ch:?} {}", class.name()), Some(id));
            }
            NodeKind::MathSymbol { name, class } => {
                self.line(
                    depth,
                    &format!("Symbol \\{} {}", ast.str(*name), class.name()),
                    Some(id),
                );
            }
            NodeKind::Scripts(s) => {
                let mut extra = String::new();
                if s.primes > 0 {
                    let _ = write!(extra, " primes={}", s.primes);
                }
                if let Some(l) = s.limits {
                    let _ = write!(extra, " limits={l}");
                }
                self.line(depth, &format!("Scripts{extra}"), Some(id));
                match s.base {
                    Some(b) => {
                        self.line(depth + 1, "base:", None);
                        self.node(b, depth + 2);
                    }
                    None => self.line(depth + 1, "base: none", None),
                }
                if let Some(v) = &s.sup {
                    self.list("sup", v, depth + 1);
                }
                if let Some(v) = &s.sub {
                    self.list("sub", v, depth + 1);
                }
            }
            NodeKind::LeftRight(l) => {
                let right = l.right.as_ref().map_or("<missing>", |d| ast.str(d.text));
                let mids: Vec<&str> = l.middles.iter().map(|d| ast.str(d.text)).collect();
                self.line(
                    depth,
                    &format!("LeftRight {} {:?} {}", ast.str(l.left.text), mids, right),
                    Some(id),
                );
                for (i, s) in l.segments.iter().enumerate() {
                    self.list(&format!("segment {i}"), s, depth + 1);
                }
            }
            NodeKind::Conditional(c) => {
                let closed = if c.closed { "" } else { " unclosed" };
                self.line(
                    depth,
                    &format!("If \\{} {:?}{closed}", ast.str(c.name), c.kind),
                    Some(id),
                );
                if !c.test.is_empty() {
                    self.list("test", &c.test, depth + 1);
                }
                for (i, b) in c.branches.iter().enumerate() {
                    self.list(&format!("branch {i}"), b, depth + 1);
                }
                if let Some(b) = &c.else_branch {
                    self.list("else", b, depth + 1);
                }
            }
            NodeKind::Definition(d) => {
                let mut flags = String::new();
                if d.star {
                    flags.push_str(" *");
                }
                if d.global {
                    flags.push_str(" global");
                }
                if !d.effective {
                    flags.push_str(" ineffective");
                }
                self.line(
                    depth,
                    &format!(
                        "Def {:?} \\{} {} [{}] level {}{flags}",
                        d.form,
                        ast.str(d.cmd),
                        ast.str(d.name),
                        d.signature,
                        d.level
                    ),
                    Some(id),
                );
                for (i, def) in d.defaults.iter().enumerate() {
                    if let Some(n) = def {
                        self.list(&format!("default {}", i + 1), n, depth + 1);
                    }
                }
                self.list("body", &d.body, depth + 1);
                if d.form.is_environment() {
                    self.list("end", &d.end_body, depth + 1);
                }
            }
            NodeKind::Let(l) => {
                let t = match l.target {
                    LetTarget::Command(s) => format!("\\{}", ast.str(s)),
                    LetTarget::Char(c) => format!("{c:?}"),
                };
                let g = if l.global { " global" } else { "" };
                self.line(
                    depth,
                    &format!("Let \\{} = {t}{g}", ast.str(l.name)),
                    Some(id),
                );
            }
            NodeKind::Closer(n) => self.line(depth, &format!("Closer {}", ast.str(*n)), Some(id)),
            NodeKind::Assignment(a) => {
                let parsed = a
                    .parsed
                    .map(|v| format!(" = {}", ast.fmt_value(v)))
                    .unwrap_or_default();
                let g = if a.global { " global" } else { "" };
                self.line(
                    depth,
                    &format!("Assign {:?} {}{g}{parsed}", a.op, ast.str(a.target)),
                    Some(id),
                );
                if !a.value.is_empty() {
                    self.list("value", &a.value, depth + 1);
                }
            }
            NodeKind::BoolValue(b) => self.line(depth, &format!("BoolValue {b}"), Some(id)),
            NodeKind::NoValue => self.line(depth, "NoValue", Some(id)),
        }
    }
}
