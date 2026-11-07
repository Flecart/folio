//! The layered, scoped signature table (SPEC §3.2, §4.3, §5.8).
//!
//! Layers, from the bottom:
//! 1. the **base**: the built-in kernel signatures (`signatures/kernel.sig`) plus every
//!    package or class signature file loaded so far (`\usepackage` loads them, §5.8);
//! 2. the **scope frames** for user definitions: frame 0 is document level; every group,
//!    environment, math formula, alignment cell and (non-transparent) command argument
//!    pushes a frame (§4.3). `\global` definitions go to frame 0 and remove shadowing
//!    entries from the frames above.
//!
//! # Signature files
//!
//! Each `signatures/*.sig` file declares the commands and environments of one package (or
//! the kernel). They are compiled in with `include_str!` (the package manifest,
//! [`crate::manifest::PACKAGES`]) and parsed when a
//! table is built; `\usepackage{name}` loads `name`'s file. One entry per line; `#` at the
//! start of a line or after whitespace begins a comment:
//!
//! ```text
//! \name [\name2 ...]   [signature]   [@flags ...]
//! {envname} [{env2}..] [signature]   [@flags ...]
//! ```
//!
//! Names are `\word`, `\` plus one character, or `{env}`. The signature is xparse notation
//! ([`Signature::parse`]); `-` or nothing means no arguments. Flags:
//!
//! | flag | meaning |
//! |---|---|
//! | `@ord @op @bin @rel @open @close @punct @inner` | zero-argument math symbol of that atom class |
//! | `@math` | only meaningful in math (informational) |
//! | `@targ=1,2` / `@targ=all` | these (1-based) arguments are parsed in text mode |
//! | `@marg=...` | these arguments are parsed in math mode |
//! | `@alignarg=...` | these braced arguments are alignment bodies (rows split at `\\`) |
//! | `@transparent` | arguments do not open a definition scope (§4.3) |
//! | `@lenient` | arguments are key-value/code strings: no §2.2 mode errors inside |
//! | `@larg=1,2` | only these (1-based) arguments are such strings (labels, keys) |
//! | `@name=N` | argument N is a command name (parsed without lookup) |
//! | `@mathenv` / `@align` | environment body is math / an alignment |
//! | `@verbatim` / `@comment` | environment body is read raw (§2.5) |
//! | `@optspace` | blanks before optional arguments are skipped (`\@ifnextchar[`) |
//! | `@boxspec` | `to <dim>`/`spread <dim>` before the body, which may be `\bgroup..\egroup`; the spec is appended as a `[..]` argument (`\hbox`) |
//! | `@atspec` | xy-pic setup `@C=1pc@!` before the body (`\xymatrix`); appended as a `[..]` argument |
//! | `@opaque` | as `@comment`, but nested `\begin`/`\end` of the same name balance |
//! | `@in=ENV` | the command exists only in the bodies of `@foreign` environment `ENV` (TikZ's `\path`, which shadows url's there) |
//! | `@foreign` | environment body is code of its own language (TikZ): no §2.2 mode errors, unknown commands not reported |
//! | `@unsupported=KIND` | §9.3 construct: `catcode expandafter csname edef noexpand delimiteddef primitiveif output box loop primitive` |
//! | `@def=FORM` | a §4.1 definition form, parsed structurally |
//! | `@kind=K` | `begin end else or fi left right middle rowend global limits nolimits usepackage documentclass iftrue iffalse ifprim ifmode ifdefined ifcsname ifx` |
//! | `@defenv=N:SIG` | argument N names a new environment with signature SIG (no spaces); SIG `newcommand(A,D)` takes `\newcommand`'s signature from `[n]` in argument A and `[default]` in argument D |
//! | `@if=EXPR` | a boolean conditional set when the class/package loads: `EXPR` is `true`, `false`, or alternatives `a\|b` of `+`-joined options, `!` negating (`!conference+!technote`) |
//! | `@defcmd=N:PREFIX:SIG` | argument N names a new command `\PREFIXname` with signature SIG |
//! | `@undefined` | the class does not define this kernel name: loading the file removes it (`book`: `{abstract}`) |

use crate::ast::AtomClass;
use crate::signature::{ArgKind, Signature};
use folio_diag::Span;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock};

/// A small, fast, non-cryptographic hasher (`FxHash`) for the name maps.
#[derive(Clone, Copy, Debug, Default)]
pub struct FxHasher {
    hash: u64,
}

const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut v = [0u8; 8];
            v[..chunk.len()].copy_from_slice(chunk);
            self.hash = (self.hash.rotate_left(5) ^ u64::from_le_bytes(v)).wrapping_mul(SEED);
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.hash = (self.hash.rotate_left(5) ^ u64::from(i)).wrapping_mul(SEED);
    }
    fn write_u32(&mut self, i: u32) {
        self.hash = (self.hash.rotate_left(5) ^ u64::from(i)).wrapping_mul(SEED);
    }
    fn write_usize(&mut self, i: usize) {
        self.hash = (self.hash.rotate_left(5) ^ i as u64).wrapping_mul(SEED);
    }
    fn finish(&self) -> u64 {
        self.hash
    }
}

/// `HashMap` with [`FxHasher`].
pub type FxHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// The definition forms of SPEC §4.1 that the parser handles structurally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DefForm {
    /// `\newcommand`
    NewCommand,
    /// `\renewcommand`
    RenewCommand,
    /// `\providecommand`
    ProvideCommand,
    /// `\DeclareRobustCommand`
    DeclareRobustCommand,
    /// `\NewDocumentCommand`
    NewDocumentCommand,
    /// `\RenewDocumentCommand`
    RenewDocumentCommand,
    /// `\ProvideDocumentCommand`
    ProvideDocumentCommand,
    /// `\DeclareDocumentCommand`
    DeclareDocumentCommand,
    /// `\newenvironment`
    NewEnvironment,
    /// `\renewenvironment`
    RenewEnvironment,
    /// `\NewDocumentEnvironment`
    NewDocumentEnvironment,
    /// `\RenewDocumentEnvironment`
    RenewDocumentEnvironment,
    /// `\ProvideDocumentEnvironment`
    ProvideDocumentEnvironment,
    /// `\DeclareDocumentEnvironment`
    DeclareDocumentEnvironment,
    /// url's `\urldef{\cmd}\url{text}`: `\cmd` stands for the `\url`
    UrlDef,
    /// environ's `\NewEnviron`: the body is `\BODY`
    NewEnviron,
    /// environ's `\RenewEnviron`
    RenewEnviron,
    /// `\def`
    Def,
    /// `\gdef`
    Gdef,
    /// `\edef` (§9.3; treated as `\def`)
    Edef,
    /// `\xdef` (§9.3; treated as `\gdef`)
    Xdef,
    /// `\let`
    Let,
    /// `\DeclareMathOperator`
    MathOperator,
    /// `\newif`
    NewIf,
}

impl DefForm {
    fn from_name(s: &str) -> Option<DefForm> {
        Some(match s {
            "newcommand" => DefForm::NewCommand,
            "renewcommand" => DefForm::RenewCommand,
            "providecommand" => DefForm::ProvideCommand,
            "robustcommand" => DefForm::DeclareRobustCommand,
            "newdoccommand" => DefForm::NewDocumentCommand,
            "renewdoccommand" => DefForm::RenewDocumentCommand,
            "providedoccommand" => DefForm::ProvideDocumentCommand,
            "declaredoccommand" => DefForm::DeclareDocumentCommand,
            "newenvironment" => DefForm::NewEnvironment,
            "renewenvironment" => DefForm::RenewEnvironment,
            "newenviron" => DefForm::NewEnviron,
            "urldef" => DefForm::UrlDef,
            "renewenviron" => DefForm::RenewEnviron,
            "newdocenv" => DefForm::NewDocumentEnvironment,
            "renewdocenv" => DefForm::RenewDocumentEnvironment,
            "providedocenv" => DefForm::ProvideDocumentEnvironment,
            "declaredocenv" => DefForm::DeclareDocumentEnvironment,
            "def" => DefForm::Def,
            "gdef" => DefForm::Gdef,
            "edef" => DefForm::Edef,
            "xdef" => DefForm::Xdef,
            "let" => DefForm::Let,
            "mathop" => DefForm::MathOperator,
            "newif" => DefForm::NewIf,
            _ => return None,
        })
    }

    /// `true` for the environment-defining forms.
    pub fn is_environment(self) -> bool {
        matches!(
            self,
            DefForm::NewEnvironment
                | DefForm::RenewEnvironment
                | DefForm::NewDocumentEnvironment
                | DefForm::RenewDocumentEnvironment
                | DefForm::ProvideDocumentEnvironment
                | DefForm::DeclareDocumentEnvironment
                | DefForm::NewEnviron
                | DefForm::RenewEnviron
        )
    }

    /// `true` for the xparse (`\NewDocument..`) forms.
    pub fn is_xparse(self) -> bool {
        matches!(
            self,
            DefForm::NewDocumentCommand
                | DefForm::RenewDocumentCommand
                | DefForm::ProvideDocumentCommand
                | DefForm::DeclareDocumentCommand
                | DefForm::NewDocumentEnvironment
                | DefForm::RenewDocumentEnvironment
                | DefForm::ProvideDocumentEnvironment
                | DefForm::DeclareDocumentEnvironment
        )
    }

    /// How the form treats an existing definition.
    pub fn existence(self) -> Existence {
        match self {
            DefForm::NewCommand
            | DefForm::NewDocumentCommand
            | DefForm::NewEnvironment
            | DefForm::NewDocumentEnvironment
            | DefForm::NewEnviron => Existence::MustNotExist,
            DefForm::RenewCommand
            | DefForm::RenewEnviron
            | DefForm::RenewDocumentCommand
            | DefForm::RenewEnvironment
            | DefForm::RenewDocumentEnvironment => Existence::MustExist,
            DefForm::ProvideCommand
            | DefForm::ProvideDocumentCommand
            | DefForm::ProvideDocumentEnvironment => Existence::IfUndefined,
            _ => Existence::Any,
        }
    }
}

/// Existence rule of a definition form (SPEC §4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existence {
    /// Error if already defined; the definition is ignored.
    MustNotExist,
    /// Error if not defined; the definition still takes effect.
    MustExist,
    /// Defines only if undefined, silently.
    IfUndefined,
    /// Always defines.
    Any,
}

/// Kinds of conditionals (SPEC §4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CondKind {
    /// Declared by `\newif`: a boolean known to the expander.
    Declared,
    /// `\iftrue`
    True,
    /// `\iffalse`
    False,
    /// A TeX primitive conditional on tokens or numbers (`\ifnum`, `\if`, ...): §9.3.
    Primitive,
    /// `\ifmmode`, `\ifhmode`, `\ifvmode`: decided by the expander from the mode where
    /// the conditional is expanded; text material counts as horizontal mode (§4.4, D-090).
    Mode,
    /// `\ifdefined\cs`, decided structurally (§4.4).
    Defined,
    /// `\ifcsname name\endcsname`, decided structurally (§4.4).
    Csname,
    /// `\ifx A B` on characters and macro meanings, decided structurally (§4.4).
    Ifx,
    /// A control word starting with `if` that has no signature: treated as a conditional
    /// so that its `\fi` matches, and reported as unsupported (§4.4).
    Unknown,
}

/// The §9.3 unsupported constructs, each with its own diagnostic code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Unsupported {
    /// Catcode changes (`\catcode`, `\ExplSyntaxOn`, `\obeyspaces`, ...).
    Catcode,
    /// `\expandafter`
    Expandafter,
    /// `\csname`
    Csname,
    /// `\edef`, `\xdef`
    Edef,
    /// `\noexpand`
    Noexpand,
    /// `\def` with delimited parameter text.
    DelimitedDef,
    /// Primitive `\if..` on tokens.
    PrimitiveIf,
    /// `\output`
    Output,
    /// `\vsplit`, `\lastbox`
    BoxPrimitive,
    /// `\loop..\repeat`
    Loop,
    /// A command body that opens/closes environments without balancing them.
    UnbalancedBody,
    /// Other token-level primitives.
    Primitive,
}

impl Unsupported {
    fn from_name(s: &str) -> Option<Unsupported> {
        Some(match s {
            "catcode" => Unsupported::Catcode,
            "expandafter" => Unsupported::Expandafter,
            "csname" => Unsupported::Csname,
            "edef" => Unsupported::Edef,
            "noexpand" => Unsupported::Noexpand,
            "delimiteddef" => Unsupported::DelimitedDef,
            "primitiveif" => Unsupported::PrimitiveIf,
            "output" => Unsupported::Output,
            "box" => Unsupported::BoxPrimitive,
            "loop" => Unsupported::Loop,
            "unbalanced" => Unsupported::UnbalancedBody,
            "primitive" => Unsupported::Primitive,
            _ => return None,
        })
    }

    /// The diagnostic code for this construct.
    pub fn code(self) -> folio_diag::Code {
        use folio_diag::codes;
        match self {
            Unsupported::Catcode => codes::UNSUPPORTED_CATCODE,
            Unsupported::Expandafter => codes::UNSUPPORTED_EXPANDAFTER,
            Unsupported::Csname => codes::UNSUPPORTED_CSNAME,
            Unsupported::Edef => codes::UNSUPPORTED_EDEF,
            Unsupported::Noexpand => codes::UNSUPPORTED_NOEXPAND,
            Unsupported::DelimitedDef => codes::UNSUPPORTED_DELIMITED_DEF,
            Unsupported::PrimitiveIf => codes::UNSUPPORTED_PRIMITIVE_IF,
            Unsupported::Output => codes::UNSUPPORTED_OUTPUT,
            Unsupported::BoxPrimitive => codes::UNSUPPORTED_BOX_PRIMITIVE,
            Unsupported::Loop => codes::UNSUPPORTED_LOOP,
            Unsupported::UnbalancedBody => codes::UNSUPPORTED_UNBALANCED_BODY,
            Unsupported::Primitive => codes::UNSUPPORTED_PRIMITIVE,
        }
    }

    /// A short human-readable name.
    pub fn describe(self) -> &'static str {
        match self {
            Unsupported::Catcode => "catcode change",
            Unsupported::Expandafter => "\\expandafter",
            Unsupported::Csname => "\\csname",
            Unsupported::Edef => "\\edef/\\xdef",
            Unsupported::Noexpand => "\\noexpand",
            Unsupported::DelimitedDef => "delimited \\def",
            Unsupported::PrimitiveIf => "primitive \\if",
            Unsupported::Output => "\\output",
            Unsupported::BoxPrimitive => "\\vsplit/\\lastbox",
            Unsupported::Loop => "\\loop..\\repeat",
            Unsupported::UnbalancedBody => "unbalanced macro body",
            Unsupported::Primitive => "token-level primitive",
        }
    }
}

/// What a command means to the parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// An ordinary command: arguments by signature.
    Command,
    /// A math symbol with a TeX atom class (zero arguments). In text mode it is an
    /// ordinary command.
    MathSymbol(AtomClass),
    /// A definition form (§4.1), parsed structurally.
    Definer(DefForm),
    /// `\begin`
    Begin,
    /// `\end`
    End,
    /// A conditional opener.
    Conditional(CondKind),
    /// `\else`
    Else,
    /// `\or`
    Or,
    /// `\fi` (also `\repeat`, which closes the `\if` inside a `\loop`)
    Fi,
    /// `\left`
    Left,
    /// `\right`
    Right,
    /// `\middle`
    Middle,
    /// Row terminator inside alignments (`\\`, `\tabularnewline`, `\cr`).
    RowEnd,
    /// `\global`
    Global,
    /// `\limits` (`true`) / `\nolimits` (`false`)
    Limits(bool),
    /// `\usepackage`, `\RequirePackage`: loads package signature files.
    UsePackage,
    /// `\documentclass`: loads the class signature file.
    DocumentClass,
}

/// Mode of an environment body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // independent body flags
pub struct BodyMode {
    /// The body is math.
    pub math: bool,
    /// The body is an alignment (`&` and `\\` separate cells and rows).
    pub align: bool,
    /// The body's mode is inherited from the context (unknown environments).
    pub inherit: bool,
    /// The body is code in a language of its own (`tikzpicture`, `@foreign`): no §2.2
    /// mode errors, and unknown commands in it are not reported (the package module
    /// reports what it does not understand).
    pub foreign: bool,
}

/// How an environment body is read (§2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerbatimKind {
    /// Raw text, kept.
    Raw,
    /// Raw text, discarded (`comment`).
    Comment,
    /// Raw text, discarded, in which the environment nests: the body ends at the
    /// `\end` that balances it (`tikzpicture`, §3.1).
    Opaque,
    /// Raw text, kept, and also parsed as material: a user environment whose begin code
    /// writes its verbatim body to a file (`\openout`) that its end code reads back
    /// (`\verbatiminput`, `\input`; lshort's `example`, D-082).
    Echo,
}

/// A "defines something" hook: after the command is parsed, argument `arg` names a new
/// command (`prefix` + name) or environment with signature `sig`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefineHook {
    /// 0-based argument index holding the name.
    pub arg: usize,
    /// `true`: defines an environment; `false`: a command.
    pub env: bool,
    /// Prefix for command names (`the` for `\newcounter`).
    pub prefix: Box<str>,
    /// The signature of the defined thing.
    pub sig: Signature,
    /// `newcommand(N,D)`: the signature is `\newcommand`'s, with the number of
    /// arguments in argument `N` and the optional first argument's default in argument
    /// `D` (0-based indices), as `\newtcolorbox{name}[n][default]` (SPEC §5.8).
    pub newcommand_args: Option<(usize, usize)>,
}

/// Where an entry came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A built-in signature file (package name).
    Builtin(Arc<str>),
    /// A user definition at this span.
    User(Span),
}

/// One signature-table entry (a command or an environment).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent signature flags
pub struct Entry {
    /// How the parser treats it.
    pub kind: EntryKind,
    /// Argument signature.
    pub sig: Signature,
    /// Bit `i` set: argument `i` is parsed in text mode.
    pub text_args: u64,
    /// Bit `i` set: argument `i` is parsed in math mode.
    pub math_args: u64,
    /// Bit `i` set: a braced argument `i` is an alignment body (`&` and `\\` separate
    /// cells and rows), parsed into a single [`NodeKind::Rows`](crate::NodeKind::Rows) node.
    pub align_args: u64,
    /// Arguments do not open a scope (`\AtBeginDocument`, `\ifthenelse`, ...).
    pub transparent: bool,
    /// Blanks (and one line end) before an optional argument are skipped, as LaTeX's
    /// `\@ifnextchar` does for `\ProvidesPackage{x}` + line end + `[date]` (§3.4).
    pub opt_space: bool,
    /// TeX's box specification: `\hbox to 2cm{..}`, `\vbox spread 1pt{..}`, and a body
    /// in `\bgroup..\egroup` (`@boxspec`). The spec becomes a last `[..]` argument.
    pub box_spec: bool,
    /// xy-pic's setup before the body: `\xymatrix@C=1pc@!R{..}` (`@atspec`). The `@..`
    /// text up to the `{` becomes a last `[..]` argument.
    pub at_spec: bool,
    /// Only meaningful in math (informational for later stages).
    pub math_only: bool,
    /// Bit `i` set: argument `i` is a key-value, label or code string, in which the mode
    /// errors of §2.2 (`&`, `#`, `^`, `_` out of place) are not reported (`@lenient`: all
    /// arguments, `@larg=..`: these; for user macros, the parameters used only in such
    /// arguments, §4.2).
    pub lenient_args: u64,
    /// §9.3 construct reported on use.
    pub unsupported: Option<Unsupported>,
    /// Environment body mode.
    pub body: BodyMode,
    /// Environment is verbatim (§2.5).
    pub verbatim: Option<VerbatimKind>,
    /// Defines a command or environment named by an argument.
    pub defines: Option<DefineHook>,
    /// Argument index that is a command *name* (parsed without lookup).
    pub name_arg: Option<usize>,
    /// For user environments and commands: the environments the begin code (the body)
    /// leaves open (outermost first), see D-002. Empty for ordinary entries.
    pub opens: Vec<Box<str>>,
    /// For user commands: the environments the body closes without opening them
    /// (`\newcommand\ee{\end{equation}}`, D-002).
    pub closes: Vec<Box<str>>,
    /// For a user command whose body is another command without its arguments
    /// (`\renewcommand\cite{\citep}`, `\def\m{\mathbf}`): that command. A use is parsed
    /// with its signature and stands for it (§4.2).
    pub alias: Option<Box<str>>,
    /// `@if=EXPR`: a boolean conditional of a class or package, declared at its load
    /// with the value of `EXPR` over the class options (see [`option_value`]).
    pub option_if: Option<Box<str>>,
    /// `@in=ENV`: the command is defined only in the body of the `@foreign`
    /// environment `ENV`.
    pub inside: Option<Box<str>>,
    /// Where it came from.
    pub origin: Origin,
}

impl Entry {
    /// A plain command entry with the given signature.
    pub fn command(sig: Signature, origin: Origin) -> Entry {
        Entry {
            kind: EntryKind::Command,
            sig,
            text_args: 0,
            math_args: 0,
            align_args: 0,
            transparent: false,
            opt_space: false,
            box_spec: false,
            at_spec: false,
            math_only: false,
            lenient_args: 0,
            unsupported: None,
            body: BodyMode::default(),
            verbatim: None,
            defines: None,
            name_arg: None,
            opens: Vec::new(),
            closes: Vec::new(),
            alias: None,
            option_if: None,
            inside: None,
            origin,
        }
    }

    /// The mode for argument `i`: `Some(true)` math, `Some(false)` text, `None` inherit.
    pub fn arg_mode(&self, i: usize) -> Option<bool> {
        let bit = 1u64 << i.min(63);
        if self.text_args & bit != 0 {
            Some(false)
        } else if self.math_args & bit != 0 {
            Some(true)
        } else {
            None
        }
    }

    /// The user-definition span, if user-defined.
    pub fn user_span(&self) -> Option<Span> {
        match self.origin {
            Origin::User(s) => Some(s),
            Origin::Builtin(_) => None,
        }
    }
}

/// Namespace of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ns {
    /// Commands (`\name`).
    Command,
    /// Environments (`\begin{name}`).
    Env,
}

/// The `@in=ENV` commands of one environment: (name, entry).
type Locals = Vec<(Box<str>, Arc<Entry>)>;

/// Names with their length in characters, sorted by it.
type NamesByLen = Vec<(usize, Box<str>)>;

#[derive(Clone, Debug, Default)]
struct Layer {
    cmds: FxHashMap<Box<str>, Option<Arc<Entry>>>,
    envs: FxHashMap<Box<str>, Option<Arc<Entry>>>,
    /// `@in=ENV` commands, by environment (base layer only).
    locals: FxHashMap<Box<str>, Locals>,
    /// Per namespace, the names sorted by their length in characters, built on first
    /// use ([`SignatureTable::base_names_near`]) and dropped by any change.
    by_len: [OnceLock<NamesByLen>; 2],
}

impl Layer {
    /// The names of `ns` whose length in characters is within `d` of `len`.
    fn names_near(&self, ns: Ns, len: usize, d: usize) -> impl Iterator<Item = &str> {
        let sorted = self.by_len[ns as usize].get_or_init(|| {
            let mut v: Vec<(usize, Box<str>)> = self
                .map(ns)
                .keys()
                .map(|k| (k.chars().count(), k.clone()))
                .collect();
            v.sort_unstable();
            v
        });
        let lo = sorted.partition_point(|(l, _)| *l < len.saturating_sub(d));
        let hi = sorted.partition_point(|(l, _)| *l <= len + d);
        sorted[lo..hi].iter().map(|(_, n)| &**n)
    }

    fn map(&self, ns: Ns) -> &FxHashMap<Box<str>, Option<Arc<Entry>>> {
        match ns {
            Ns::Command => &self.cmds,
            Ns::Env => &self.envs,
        }
    }
    fn map_mut(&mut self, ns: Ns) -> &mut FxHashMap<Box<str>, Option<Arc<Entry>>> {
        self.by_len[ns as usize] = OnceLock::new();
        match ns {
            Ns::Command => &mut self.cmds,
            Ns::Env => &mut self.envs,
        }
    }
}

/// An error in a signature file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigFileError {
    /// The file (package) name.
    pub file: String,
    /// 1-based line.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

impl std::fmt::Display for SigFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.sig:{}: {}", self.file, self.line, self.message)
    }
}

fn parse_index_list(v: &str) -> Result<u64, String> {
    if v == "all" {
        return Ok(u64::MAX);
    }
    let mut bits = 0u64;
    for p in v.split(',') {
        let i: usize = p.parse().map_err(|_| format!("bad argument index `{p}`"))?;
        if i == 0 || i > 64 {
            return Err(format!("argument index `{i}` out of range (1-based)"));
        }
        bits |= 1 << (i - 1);
    }
    Ok(bits)
}

#[allow(clippy::too_many_lines)] // one arm per flag
fn parse_flags(entry: &mut Entry, flags: &[&str]) -> Result<(), String> {
    for f in flags {
        let (key, val) = f.split_once('=').unwrap_or((f, ""));
        match key {
            "@ord" | "@op" | "@bin" | "@rel" | "@open" | "@close" | "@punct" | "@inner" => {
                let class = match key {
                    "@ord" => AtomClass::Ord,
                    "@op" => AtomClass::Op,
                    "@bin" => AtomClass::Bin,
                    "@rel" => AtomClass::Rel,
                    "@open" => AtomClass::Open,
                    "@close" => AtomClass::Close,
                    "@punct" => AtomClass::Punct,
                    _ => AtomClass::Inner,
                };
                if !entry.sig.is_empty() {
                    return Err("math symbols take no arguments".into());
                }
                entry.kind = EntryKind::MathSymbol(class);
                entry.math_only = true;
            }
            "@if" => {
                if val.is_empty() {
                    return Err("`@if` needs an option expression".into());
                }
                entry.kind = EntryKind::Conditional(CondKind::Declared);
                entry.option_if = Some(val.into());
            }
            "@math" => entry.math_only = true,
            "@targ" => entry.text_args = parse_index_list(val)?,
            "@marg" => entry.math_args = parse_index_list(val)?,
            "@alignarg" => entry.align_args = parse_index_list(val)?,
            "@transparent" => entry.transparent = true,
            "@optspace" => entry.opt_space = true,
            "@boxspec" => entry.box_spec = true,
            "@atspec" => entry.at_spec = true,
            "@lenient" => entry.lenient_args = u64::MAX,
            "@larg" => entry.lenient_args = parse_index_list(val)?,
            "@mathenv" => entry.body.math = true,
            "@align" => entry.body.align = true,
            "@foreign" => entry.body.foreign = true,
            "@in" => entry.inside = Some(val.into()),
            "@verbatim" => entry.verbatim = Some(VerbatimKind::Raw),
            "@comment" => entry.verbatim = Some(VerbatimKind::Comment),
            "@opaque" => entry.verbatim = Some(VerbatimKind::Opaque),
            "@name" => {
                entry.name_arg = Some(parse_index_list(val)?.trailing_zeros() as usize);
            }
            "@unsupported" => {
                entry.unsupported = Some(
                    Unsupported::from_name(val)
                        .ok_or_else(|| format!("unknown construct `{val}`"))?,
                );
            }
            "@def" => {
                entry.kind = EntryKind::Definer(
                    DefForm::from_name(val)
                        .ok_or_else(|| format!("unknown definition form `{val}`"))?,
                );
            }
            "@kind" => {
                entry.kind = match val {
                    "begin" => EntryKind::Begin,
                    "end" => EntryKind::End,
                    "else" => EntryKind::Else,
                    "or" => EntryKind::Or,
                    "fi" => EntryKind::Fi,
                    "left" => EntryKind::Left,
                    "right" => EntryKind::Right,
                    "middle" => EntryKind::Middle,
                    "rowend" => EntryKind::RowEnd,
                    "global" => EntryKind::Global,
                    "limits" => EntryKind::Limits(true),
                    "nolimits" => EntryKind::Limits(false),
                    "usepackage" => EntryKind::UsePackage,
                    "documentclass" => EntryKind::DocumentClass,
                    "iftrue" => EntryKind::Conditional(CondKind::True),
                    "iffalse" => EntryKind::Conditional(CondKind::False),
                    "ifprim" => EntryKind::Conditional(CondKind::Primitive),
                    "ifmode" => EntryKind::Conditional(CondKind::Mode),
                    "ifdefined" => EntryKind::Conditional(CondKind::Defined),
                    "ifcsname" => EntryKind::Conditional(CondKind::Csname),
                    "ifx" => EntryKind::Conditional(CondKind::Ifx),
                    other => return Err(format!("unknown kind `{other}`")),
                };
            }
            "@defenv" | "@defcmd" => {
                // @defenv=N:SIG   @defcmd=N:PREFIX:SIG
                let mut parts = val.splitn(3, ':');
                let n: usize = parts
                    .next()
                    .and_then(|p| p.parse().ok())
                    .filter(|&n| n >= 1)
                    .ok_or("bad argument index in define hook")?;
                let env = key == "@defenv";
                let prefix = if env { "" } else { parts.next().unwrap_or("") };
                let sig_text = parts.next().unwrap_or("");
                let newcommand_args = sig_text
                    .strip_prefix("newcommand(")
                    .and_then(|r| r.strip_suffix(')'))
                    .and_then(|r| r.split_once(','))
                    .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
                    .filter(|&(a, b)| a >= 1 && b >= 1)
                    .map(|(a, b)| (a - 1, b - 1));
                let sig = if newcommand_args.is_some() {
                    Signature::default()
                } else {
                    Signature::parse(sig_text).map_err(|e| e.to_string())?
                };
                entry.defines = Some(DefineHook {
                    arg: n - 1,
                    env,
                    prefix: prefix.into(),
                    sig,
                    newcommand_args,
                });
                if !env {
                    entry.name_arg = Some(n - 1);
                }
            }
            other => return Err(format!("unknown flag `{other}`")),
        }
    }
    Ok(())
}

/// The `@if=` booleans of the signature file of a native class or package: (name
/// without backslash, expression).
pub fn option_booleans(package: &str) -> Vec<(String, String)> {
    let Some(sig) = crate::manifest::lookup(package).and_then(|p| p.sig) else {
        return Vec::new();
    };
    parse_sig_file(sig.file, sig.text)
        .map(|entries| {
            entries
                .into_iter()
                .filter_map(|(_, n, e)| e?.option_if.map(|x| (n.into(), x.into())))
                .collect()
        })
        .unwrap_or_default()
}

/// The value of an `@if=` expression over the given options: `true`, `false`, or
/// alternatives separated by `|`, each a `+`-joined list of options (`!o`: not given).
pub fn option_value(expr: &str, options: &[String]) -> bool {
    expr.split('|').any(|alt| {
        alt.split('+').all(|lit| match lit.trim() {
            "true" => true,
            "false" => false,
            l => match l.strip_prefix('!') {
                Some(o) => !options.iter().any(|x| x == o),
                None => options.iter().any(|x| x == l),
            },
        })
    })
}

/// Parses one signature file into `(namespace, name, entry)` triples; the entry is `None`
/// for a name the file marks `@undefined` (a class that does not define a kernel name).
///
/// Format: one entry per line; `#` starts a comment. A line holds one or more names
/// (`\cmd` for commands, `{env}` for environments), then an optional xparse signature
/// (`-` for none), then `@flags`. See the module docs.
#[allow(clippy::type_complexity)]
pub fn parse_sig_file(
    file: &str,
    text: &str,
) -> Result<Vec<(Ns, Box<str>, Option<Entry>)>, SigFileError> {
    let origin: Arc<str> = Arc::from(file);
    let mut out = Vec::new();
    for (lineno, raw) in text.lines().enumerate() {
        let err = |message: String| SigFileError {
            file: file.into(),
            line: lineno + 1,
            message,
        };
        let line = match raw.find(" #") {
            Some(i) => &raw[..i],
            None if raw.trim_start().starts_with('#') => "",
            None => raw,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut rest = line;
        let mut names: Vec<(Ns, &str)> = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix('\\') {
                // command name: letters (and @), or one non-letter character
                let n = r
                    .char_indices()
                    .find(|(_, c)| !(c.is_ascii_alphabetic() || *c == '@'))
                    .map_or(r.len(), |(i, _)| i);
                let n = if n == 0 {
                    r.chars().next().map_or(0, char::len_utf8)
                } else {
                    n
                };
                if n == 0 {
                    return Err(err("empty command name".into()));
                }
                names.push((Ns::Command, &r[..n]));
                rest = &r[n..];
            } else if let Some(r) = rest.strip_prefix('{') {
                let close = r.find('}').ok_or_else(|| err("unclosed `{`".into()))?;
                names.push((Ns::Env, &r[..close]));
                rest = &r[close + 1..];
            } else {
                break;
            }
        }
        if names.is_empty() {
            return Err(err(format!("expected a name, found `{rest}`")));
        }
        let (sig_text, flags_text) = match rest.find('@') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let sig_text = sig_text.trim();
        let sig_text = if sig_text == "-" { "" } else { sig_text };
        let sig = Signature::parse(sig_text).map_err(|e| err(e.to_string()))?;
        let mut entry = Entry::command(sig, Origin::Builtin(origin.clone()));
        let mut flags: Vec<&str> = flags_text.split_whitespace().collect();
        let undefined = flags.iter().any(|f| *f == "@undefined");
        flags.retain(|f| *f != "@undefined");
        parse_flags(&mut entry, &flags).map_err(err)?;
        if entry.sig.args.iter().any(|a| a.kind == ArgKind::Body)
            && names.iter().any(|n| n.0 == Ns::Command)
        {
            return Err(err("`b` arguments are only allowed for environments".into()));
        }
        for (ns, name) in names {
            out.push((ns, name.into(), (!undefined).then(|| entry.clone())));
        }
    }
    Ok(out)
}

/// The scoped signature table.
#[derive(Clone, Debug)]
pub struct SignatureTable {
    /// The built-in signatures. Shared copy-on-write: every table starts as a clone of
    /// one cached kernel table ([`SignatureTable::kernel`]), and only a table that loads
    /// a package or registers an environment pays for its own copy. Sub-documents
    /// (labels, index entries) parse with a fresh kernel table each, so this is hot.
    base: Arc<Layer>,
    loaded: Vec<Box<str>>,
    frames: Vec<Layer>,
    /// Undo records of the definitions made since the outermost open checkpoint
    /// ([`SignatureTable::checkpoint`]); empty when none is open.
    journal: Vec<Undo>,
    checkpoints: u32,
}

/// One undone change: frame index, namespace, name, the previous value (`None`: absent).
#[derive(Clone, Debug)]
struct Undo {
    frame: usize,
    ns: Ns,
    name: Box<str>,
    #[allow(clippy::option_option)] // absent vs. present-as-undefined (`None`)
    old: Option<Option<Arc<Entry>>>,
}

/// A position in the definition journal (see [`SignatureTable::checkpoint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    mark: usize,
    depth: usize,
}

impl Default for SignatureTable {
    fn default() -> Self {
        SignatureTable::kernel()
    }
}

impl SignatureTable {
    /// A table with no entries at all (not even the kernel).
    pub fn empty() -> Self {
        SignatureTable {
            base: Arc::default(),
            loaded: Vec::new(),
            frames: vec![Layer::default()],
            journal: Vec::new(),
            checkpoints: 0,
        }
    }

    /// A table with the built-in kernel signatures loaded.
    pub fn kernel() -> Self {
        static KERNEL: OnceLock<SignatureTable> = OnceLock::new();
        KERNEL
            .get_or_init(|| {
                let mut t = SignatureTable::empty();
                t.load_package("kernel");
                t
            })
            .clone()
    }

    /// Loads a built-in package/class signature file (and what it requires) into the
    /// base layer. Returns `false` if the manifest has no native entry for `name`.
    pub fn load_package(&mut self, name: &str) -> bool {
        if self.loaded.iter().any(|n| &**n == name) {
            return true;
        }
        let Some(spec) = crate::manifest::lookup(name).filter(|p| p.is_native()) else {
            return false;
        };
        self.loaded.push(name.into());
        for req in spec.requires {
            self.load_package(req);
        }
        // Built-in files are checked by a unit test; a broken one is skipped, not fatal.
        if let Some(sig) = spec.sig {
            if let Ok(entries) = parse_sig_file(spec.name, sig.text) {
                for (ns, n, e) in entries {
                    self.insert_base(ns, n, e);
                }
            }
        }
        true
    }

    /// Adds entries from signature-file text (for package modules and tests).
    pub fn load_sig_text(&mut self, name: &str, text: &str) -> Result<(), SigFileError> {
        for (ns, n, e) in parse_sig_file(name, text)? {
            self.insert_base(ns, n, e);
        }
        Ok(())
    }

    /// `None` (a `.sig` `@undefined` line) removes the name from the base layer.
    fn insert_base(&mut self, ns: Ns, n: Box<str>, e: Option<Entry>) {
        let base = Arc::make_mut(&mut self.base);
        match e {
            Some(e) => match e.inside.clone() {
                Some(env) => base.locals.entry(env).or_default().push((n, Arc::new(e))),
                None => {
                    base.map_mut(ns).insert(n, Some(Arc::new(e)));
                }
            },
            None => {
                base.map_mut(ns).insert(n, None);
            }
        }
    }

    /// Defines the `@in=env` commands of environment `env` in the current scope (the
    /// parser calls it at the start of a `@foreign` body).
    pub fn enter_body(&mut self, env: &str) {
        let Some(list) = self.base.locals.get(env) else {
            return;
        };
        let list = list.clone();
        for (n, e) in list {
            self.define(Ns::Command, &n, Some(e), false);
        }
    }

    /// Registers a verbatim environment (§2.5) with the given argument signature.
    pub fn register_verbatim_env(&mut self, name: &str, sig: Signature) {
        let mut e = Entry::command(sig, Origin::Builtin(Arc::from("user")));
        e.verbatim = Some(VerbatimKind::Raw);
        Arc::make_mut(&mut self.base)
            .map_mut(Ns::Env)
            .insert(name.into(), Some(Arc::new(e)));
    }

    /// Names of the loaded packages, in load order.
    pub fn loaded_packages(&self) -> impl Iterator<Item = &str> {
        self.loaded.iter().map(|s| &**s)
    }

    /// Looks a name up through the scope frames, then the base.
    pub fn lookup(&self, ns: Ns, name: &str) -> Option<&Arc<Entry>> {
        for f in self.frames.iter().rev() {
            if let Some(e) = f.map(ns).get(name) {
                return e.as_ref();
            }
        }
        self.base.map(ns).get(name).and_then(Option::as_ref)
    }

    /// Looks up a command.
    pub fn command(&self, name: &str) -> Option<&Arc<Entry>> {
        self.lookup(Ns::Command, name)
    }

    /// Looks up an environment.
    pub fn environment(&self, name: &str) -> Option<&Arc<Entry>> {
        self.lookup(Ns::Env, name)
    }

    /// Defines (or, with `None`, undefines) a name in the current scope, or document-wide
    /// when `global` (§4.3).
    pub fn define(&mut self, ns: Ns, name: &str, entry: Option<Arc<Entry>>, global: bool) {
        let journal = self.checkpoints > 0;
        if global {
            for (i, f) in self.frames.iter_mut().enumerate().skip(1) {
                let old = f.map_mut(ns).remove(name);
                if journal && old.is_some() {
                    self.journal.push(Undo {
                        frame: i,
                        ns,
                        name: name.into(),
                        old,
                    });
                }
            }
            let old = self.frames[0].map_mut(ns).insert(name.into(), entry);
            if journal {
                self.journal.push(Undo {
                    frame: 0,
                    ns,
                    name: name.into(),
                    old,
                });
            }
        } else if let Some(f) = self.frames.last_mut() {
            let old = f.map_mut(ns).insert(name.into(), entry);
            if journal {
                let frame = self.frames.len() - 1;
                self.journal.push(Undo {
                    frame,
                    ns,
                    name: name.into(),
                    old,
                });
            }
        }
    }

    /// Opens a checkpoint: the definitions made from now on can be undone with
    /// [`SignatureTable::rollback`] (used when the parser abandons a region it parsed:
    /// a broken package, a speculative conditional; SPEC §10). Every checkpoint is
    /// closed by exactly one `rollback` or `release`, innermost first, at the scope
    /// depth it was opened at.
    pub fn checkpoint(&mut self) -> Checkpoint {
        self.checkpoints += 1;
        Checkpoint {
            mark: self.journal.len(),
            depth: self.frames.len(),
        }
    }

    /// Undoes the definitions made since `cp` and closes it. Definitions in scopes
    /// that were opened after `cp` are gone with their scopes.
    pub fn rollback(&mut self, cp: Checkpoint) {
        while self.journal.len() > cp.mark {
            let Some(u) = self.journal.pop() else { break };
            if u.frame >= cp.depth.min(self.frames.len()) {
                continue;
            }
            let m = self.frames[u.frame].map_mut(u.ns);
            match u.old {
                Some(e) => {
                    m.insert(u.name, e);
                }
                None => {
                    m.remove(&u.name);
                }
            }
        }
        self.release_inner();
    }

    /// Keeps the definitions made since `cp` and closes it.
    pub fn release(&mut self, cp: Checkpoint) {
        let _ = cp;
        self.release_inner();
    }

    fn release_inner(&mut self) {
        self.checkpoints = self.checkpoints.saturating_sub(1);
        if self.checkpoints == 0 {
            self.journal.clear();
        }
    }

    /// Opens a scope.
    pub fn push_scope(&mut self) {
        self.frames.push(Layer::default());
    }

    /// Closes the innermost scope (the document-level frame is never removed).
    pub fn pop_scope(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    /// Current scope depth (1 = document level).
    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    /// Iterates over the base-layer names of one namespace (for tooling and tests).
    pub fn base_names(&self, ns: Ns) -> impl Iterator<Item = &str> {
        self.base
            .map(ns)
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| &**k)
    }

    /// The base-layer names of `ns` whose length in characters is within `d` of `len`
    /// (the candidates of a "did you mean" suggestion, from an index shared by all
    /// tables that share the base).
    pub fn base_names_near(&self, ns: Ns, len: usize, d: usize) -> impl Iterator<Item = &str> {
        self.base.names_near(ns, len, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_2_builtin_signature_files_parse() {
        for p in crate::manifest::PACKAGES {
            if let Some(sig) = p.sig {
                if let Err(e) = parse_sig_file(p.name, sig.text) {
                    panic!("{e}");
                }
            }
        }
    }

    #[test]
    fn s4_3_scopes_and_global() {
        let mut t = SignatureTable::kernel();
        let e = Arc::new(Entry::command(
            Signature::parse("m").expect("valid"),
            Origin::Builtin("t".into()),
        ));
        t.push_scope();
        t.define(Ns::Command, "foo", Some(e.clone()), false);
        assert!(t.command("foo").is_some());
        t.pop_scope();
        assert!(t.command("foo").is_none());
        t.push_scope();
        t.push_scope();
        t.define(Ns::Command, "bar", Some(e.clone()), false);
        t.define(Ns::Command, "bar", Some(e), true);
        t.pop_scope();
        t.pop_scope();
        assert!(t.command("bar").is_some());
        // undefine shadows the base
        t.push_scope();
        t.define(Ns::Command, "section", None, false);
        assert!(t.command("section").is_none());
        t.pop_scope();
        assert!(t.command("section").is_some());
    }

    #[test]
    fn s5_8_packages_layer_in() {
        let mut t = SignatureTable::kernel();
        assert!(t.command("eqref").is_none());
        assert!(t.load_package("amsmath"));
        assert!(t.command("eqref").is_some());
        assert!(t.command("text").is_some(), "amsmath requires amstext");
        assert!(!t.load_package("no-such-package"));
    }

    #[test]
    fn sig_file_syntax() {
        let e = parse_sig_file(
            "t",
            "\\a \\b  s o m  @targ=1,3 # comment\n{x} - @mathenv @align\n\\alpha - @ord\n",
        )
        .expect("valid");
        assert_eq!(e.len(), 4);
        let entry = |i: usize| e[i].2.as_ref().expect("defined");
        assert_eq!(entry(0).text_args, 0b101);
        assert_eq!(e[2].0, Ns::Env);
        assert!(entry(2).body.math && entry(2).body.align);
        assert_eq!(entry(3).kind, EntryKind::MathSymbol(AtomClass::Ord));
        let u = parse_sig_file("t", "{abstract} @undefined\n").expect("valid");
        assert!(u[0].2.is_none(), "@undefined removes the name");
        assert!(parse_sig_file("t", "\\x @bogus").is_err());
        assert!(parse_sig_file("t", "\\x q").is_err());
        assert!(parse_sig_file("t", "nonsense").is_err());
    }
}
