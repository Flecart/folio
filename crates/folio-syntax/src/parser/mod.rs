//! The parser (SPEC §3): tokens → [`Ast`].
//!
//! Recursive descent over a token stream with one token of look-ahead. Every list is
//! parsed by [`Parser::parse_seq`], which stops at the tokens its context declares as
//! terminators (`}`, `]`, `$`, `\end`, `&`, `\\`, `\right`, `\fi`, ...). Recovery follows
//! SPEC §10: a construct that is not closed reports an error and lets the enclosing
//! construct see the terminator (braces and `\end` are trusted more than anything else).
//!
//! The parser also maintains the scoped [`SignatureTable`] (§3.2, §4.3): definitions are
//! registered as they are parsed, so a use is parsed with the signature visible at its
//! source position.

mod defs;

use crate::ast::{
    Arg, ArgShape, ArgValue, Ast, AtomClass, Command, Delim, Environment, LeftRight, Math,
    MathDelim, NodeId, NodeKind, Row, Scripts, UnknownUse, UnsupportedHit,
};
use crate::lexer::{LexConfig, LexError, LexState, Lexer, Token, TokenKind};
use crate::signature::ArgKind;
use crate::sigtable::{
    BodyMode, Entry, EntryKind, FxHashMap, Ns, SignatureTable, Unsupported, VerbatimKind,
};
use folio_diag::{codes, DiagSink, Diagnostic, FileId, SourceMap, Span};
use std::sync::Arc;

/// Maximum nesting of groups, environments, math and arguments.
pub const MAX_NESTING: u32 = 96;

/// Options for [`parse_with`].
#[derive(Clone, Debug, Default)]
pub struct ParseOptions {
    /// The signature table to start from (default: the kernel table).
    pub table: Option<SignatureTable>,
    /// Override the initial `@`-letter state (default: on for `.sty`/`.cls`, §2.3).
    pub at_letter: Option<bool>,
}

/// Parses one file with the default options (SPEC §3).
///
/// Returns the AST and the diagnostics. Never panics on any input.
pub fn parse(sources: &SourceMap, file: FileId) -> (Ast, Vec<Diagnostic>) {
    let mut sink = DiagSink::new();
    let ast = parse_with(sources, file, &ParseOptions::default(), &mut sink);
    (ast, sink.into_vec())
}

/// Parses one file, reporting into `sink`.
pub fn parse_with(
    sources: &SourceMap,
    file: FileId,
    options: &ParseOptions,
    sink: &mut DiagSink,
) -> Ast {
    let Some(sf) = sources.get(file) else {
        return Ast::new(file);
    };
    let at_letter = options
        .at_letter
        .unwrap_or_else(|| matches!(sf.extension().as_deref(), Some("sty" | "cls")));
    let table = options.table.clone().unwrap_or_else(SignatureTable::kernel);
    let mut p = Parser::new(sf.text(), file, table, LexConfig { at_letter });
    let mut root = Vec::new();
    loop {
        if p.parse_seq(Ctx::text(), &mut root) == Stop::Eof {
            // a `\begin{document}` that ended the open constructs of the preamble
            if p.lift_root_fence() {
                continue;
            }
            break;
        }
        // Only `\end` can stop the top level early (an `\end` nothing handled).
        if !p.drop_pending_end() {
            break;
        }
    }
    let end = sf.text().len() as u32;
    let root_id = p.ast.root;
    p.ast.node_mut(root_id).span = Span::new(file, 0, end);
    p.ast.node_mut(root_id).kind = NodeKind::Root(root);
    sink.extend(p.diags);
    p.ast
}

/// Why a list ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Eof,
    Brace,
    Close,
    Dollar,
    BracketMath,
    ParenMath,
    Par,
    Right,
    Middle,
    Else,
    Or,
    Fi,
    End,
    Align,
    RowEnd,
    /// A command whose body closes what an opener region's command opened (D-002).
    Closer,
    /// `\egroup` closing a box body opened by `\bgroup` (`@boxspec`).
    Egroup,
}

/// Parse context: mode and terminators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ctx {
    flags: u16,
    close: Option<char>,
}

impl Ctx {
    const MATH: u16 = 1;
    const ALIGN: u16 = 1 << 1;
    const BRACE: u16 = 1 << 2;
    const DOLLAR: u16 = 1 << 3;
    const BRACKET_MATH: u16 = 1 << 4;
    const PAREN_MATH: u16 = 1 << 5;
    const PAR: u16 = 1 << 6;
    const RIGHT: u16 = 1 << 7;
    const COND: u16 = 1 << 8;
    const LENIENT: u16 = 1 << 9;
    /// A `\bgroup`..`\egroup` box body: `\egroup` ends the list.
    const EGROUP: u16 = 1 << 10;

    fn text() -> Ctx {
        Ctx {
            flags: 0,
            close: None,
        }
    }
    fn mode(math: bool, lenient: bool) -> Ctx {
        let mut f = 0;
        if math {
            f |= Ctx::MATH;
        }
        if lenient {
            f |= Ctx::LENIENT;
        }
        Ctx {
            flags: f,
            close: None,
        }
    }
    fn has(self, f: u16) -> bool {
        self.flags & f != 0
    }
    fn with(self, f: u16) -> Ctx {
        Ctx {
            flags: self.flags | f,
            close: self.close,
        }
    }
    fn math(self) -> bool {
        self.has(Ctx::MATH)
    }
    fn lenient(self) -> bool {
        self.has(Ctx::LENIENT)
    }
    /// The same mode, without any terminators.
    fn inner(self) -> Ctx {
        Ctx {
            flags: self.flags & (Ctx::MATH | Ctx::LENIENT),
            close: None,
        }
    }
}

#[derive(Clone, Debug)]
struct OpenEnv {
    name: Box<str>,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingEnd {
    name: Box<str>,
    span: Span,
}

/// An environment or display math left open by a macro body (D-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenInfo {
    pub name: Box<str>,
    pub math: bool,
    pub align: bool,
}

#[derive(Clone, Debug)]
struct TemplateFrame {
    env_base: usize,
    brace_base: u32,
    nparams: u8,
    /// Per parameter: bit 0 = used in text mode, bit 1 = used in math mode, bit 2 = used
    /// in a lenient (label, key-value) argument, bit 3 = used elsewhere, bit 4 = used in
    /// an alignment body (`\begin{pmatrix}#1\end{pmatrix}`).
    param_modes: [u8; 9],
    dangling: Vec<OpenInfo>,
    closers: Vec<Box<str>>,
}

/// An `\expandafter` idiom the next construct belongs to (SPEC §4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Idiom {
    /// The next conditional is `\expandafter\ifx\csname..\endcsname\relax`.
    IfxCsname,
    /// The next definition's name is `\csname literal\endcsname`.
    CsnameName,
}

pub(crate) struct Parser<'s> {
    src: &'s str,
    file: FileId,
    lexer: Lexer<'s>,
    peeked: Option<(Token<'s>, LexState)>,
    pub(crate) ast: Ast,
    pub(crate) table: SignatureTable,
    pub(crate) diags: Vec<Diagnostic>,
    depth: u32,
    brace_depth: u32,
    envs: Vec<OpenEnv>,
    pending_end: Option<PendingEnd>,
    /// The name `\csname X\endcsname` gave an environment's begin or end (§4.4): read
    /// by `read_env_name` instead of a `{name}`.
    csname_env: Option<(String, u32)>,
    template: Vec<TemplateFrame>,
    /// The `\expandafter` idiom whose construct comes next (§4.4).
    idiom: Option<Idiom>,
    /// `\bgroup`/`\begingroup` groups open in the document text (folio does not scope
    /// definitions by them: a delimited `\def` of a defined name inside one stays §9.3).
    open_groups: u32,
    pending_global: bool,
    silent: u32,
    /// Depth of `@foreign` environment bodies: unknown commands are not reported.
    foreign: u32,
    unknown_index: FxHashMap<Box<str>, usize>,
    unknown_env_index: FxHashMap<Box<str>, usize>,
    unknown_pkg_index: FxHashMap<Box<str>, usize>,
    nesting_reported: bool,
    /// Open `\FolioPackage` regions (§5.8): name, offset of the package's first line,
    /// number of skipped constructs reported.
    pkgs: Vec<(Box<str>, u32, u32, u32)>,
    /// A byte offset the lexer may not pass: the end of an optional argument that is
    /// read as LaTeX delimits it (§3.4).
    limit: Option<usize>,
    /// Depth of nested [`Parser::parse_seq`] calls (the root list is 1).
    seq_depth: u32,
    /// Open regions of commands whose body opens environments (`\be`, D-002): the
    /// brace depth and environment count at the use, where the closing command (or an
    /// `\end` of the innermost environment opened) ends it, and that environment.
    openers: Vec<(u32, usize, Box<str>)>,
    /// The `\end` that ended the innermost opener region, as a closer node.
    region_end: Option<NodeId>,
    /// Containment fences (SPEC §10), innermost last: the lexer stops at the innermost.
    fences: Vec<Fence>,
    /// `\begin{document}` has been parsed (or synchronised to).
    doc_begun: bool,
    /// Open `\iffalse` conditionals (their content is never typeset: no sync point).
    false_conds: u32,
    /// Open alternatives: conditional branches and the arguments of test commands
    /// (`\ifthenelse`, `\ifbool`, ...). Only one of them runs, so a `\newcommand` in
    /// each is not a redefinition (§4.1).
    /// Re-parsing an unclosed `\\iffalse`: `\\begin{document}` synchronises inside it.
    pub(crate) force_sync: u32,
    pub(crate) in_branch: u32,
    /// Arguments being parsed (a `\\begin{document}` inside one is not at the root).
    arg_depth: u32,
    /// Arguments of user macros being parsed: a command alone in such an argument's
    /// group may take its argument from the body (`\B{\c}{c}` with `#1{#2}`).
    user_args: u32,
    /// Unknown `\if..` names that turned out not to be conditionals (no `\fi`): parsed
    /// as unknown commands from then on (§3.3).
    not_cond: std::collections::HashSet<Box<str>>,
    /// The outermost unclosed construct reported inside the current package region
    /// (message, span): cited when the region is dropped.
    region_unclosed: Option<(String, Span)>,
}

/// A containment fence (SPEC §10): the region of a spliced package (§5.8) or the
/// preamble before a `\begin{document}` that an open construct would swallow. The
/// lexer stops at `at`, so every construct opened inside ends there, and the list at
/// `level` resumes after it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fence {
    at: usize,
    level: u32,
    /// Lists deeper than `level` that ended at the fence (unclosed constructs).
    deep: u32,
    /// The first such construct's start, for the report.
    first: Option<u32>,
}

fn is_word_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '@')
}

/// Edit distance in characters, capped at `cap + 1` (for "did you mean" suggestions).
///
/// Hot: an unknown name is compared with every known one. One DP row, on the stack
/// for short names, and an early exit once a whole row exceeds `cap` (row minima never
/// decrease, so the result is `cap + 1` either way).
fn edit_distance(a: &str, b: &str, cap: usize) -> usize {
    const STACK: usize = 48;
    // byte lengths are char counts for ASCII names (nearly all): reject without counting
    if a.len().abs_diff(b.len()) > cap && a.is_ascii() && b.is_ascii() {
        return cap + 1;
    }
    let nb = b.chars().count();
    if a.chars().count().abs_diff(nb) > cap {
        return cap + 1;
    }
    let mut stack = [0usize; STACK];
    let mut heap = Vec::new();
    let row: &mut [usize] = if nb < STACK {
        &mut stack[..=nb]
    } else {
        heap.resize(nb + 1, 0);
        &mut heap
    };
    for (j, v) in row.iter_mut().enumerate() {
        *v = j;
    }
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        let mut lo = row[0];
        for (j, cb) in b.chars().enumerate() {
            let up = row[j + 1];
            let v = (diag + usize::from(ca != cb)).min(up + 1).min(row[j] + 1);
            diag = up;
            row[j + 1] = v;
            lo = lo.min(v);
        }
        if lo > cap {
            return cap + 1;
        }
    }
    row[nb].min(cap + 1)
}

impl<'s> Parser<'s> {
    pub(crate) fn new(src: &'s str, file: FileId, table: SignatureTable, cfg: LexConfig) -> Self {
        Parser {
            src,
            file,
            lexer: Lexer::new(src, cfg),
            peeked: None,
            ast: Ast::new(file),
            table,
            diags: Vec::new(),
            depth: 0,
            brace_depth: 0,
            envs: Vec::new(),
            pending_end: None,
            csname_env: None,
            template: Vec::new(),
            idiom: None,
            open_groups: 0,
            pending_global: false,
            silent: 0,
            foreign: 0,
            unknown_index: FxHashMap::default(),
            unknown_env_index: FxHashMap::default(),
            unknown_pkg_index: FxHashMap::default(),
            nesting_reported: false,
            pkgs: Vec::new(),
            limit: None,
            seq_depth: 0,
            openers: Vec::new(),
            region_end: None,
            fences: Vec::new(),
            doc_begun: false,
            false_conds: 0,
            in_branch: 0,
            force_sync: 0,
            arg_depth: 0,
            user_args: 0,
            not_cond: std::collections::HashSet::new(),
            region_unclosed: None,
        }
    }

    // ---- diagnostics -----------------------------------------------------------------

    fn emit(&mut self, d: Diagnostic) {
        if self.silent > 0 {
            return;
        }
        // in executed package code only the subset report is shown (§5.8); the other
        // problems are counted and summarised at the end of the package
        if d.code != codes::PACKAGE_CONSTRUCT_SKIPPED {
            if let Some(p) = self.pkgs.last_mut() {
                p.3 += 1;
                if [
                    codes::UNCLOSED_GROUP,
                    codes::UNCLOSED_CONDITIONAL,
                    codes::UNCLOSED_ENVIRONMENT,
                ]
                .contains(&d.code)
                {
                    if let Some(span) = d.primary_span() {
                        // inner constructs are reported first: keep the outermost
                        self.region_unclosed = Some((d.message.clone(), span));
                    }
                }
                return;
            }
        }
        self.diags.push(d);
    }

    fn sp(&self, start: u32, end: u32) -> Span {
        Span::new(self.file, start, end)
    }

    fn tok_span(&self, t: &Token<'_>) -> Span {
        self.sp(t.start, t.end)
    }

    fn in_template(&self) -> bool {
        !self.template.is_empty()
    }

    fn report_unsupported(&mut self, kind: Unsupported, name: &str, span: Span) {
        let sym = self.ast.intern(name);
        if let Some((pkg, start, count, _)) = self.pkgs.last().cloned() {
            let package = Some(self.ast.intern(&pkg));
            self.ast.stats.unsupported.push(UnsupportedHit {
                kind,
                name: sym,
                span,
                package,
                deferred: false,
            });
            if let Some(p) = self.pkgs.last_mut() {
                p.2 += 1;
            }
            // the first few are reported individually, the rest at the end of the package
            if count < 3 {
                let line = self
                    .src
                    .get(start as usize..span.start as usize)
                    .map_or(0, |t| t.matches('\n').count())
                    + 1;
                self.emit(
                    Diagnostic::new(
                        codes::PACKAGE_CONSTRUCT_SKIPPED,
                        format!(
                            "`\\{name}` in package `{pkg}` (line {line} of its file) is outside \
                             the class-author subset; skipped ({})",
                            kind.describe()
                        ),
                    )
                    .with_primary(span, "")
                    .with_note(
                        "SPEC §5.8: package code outside the subset never needs the fallback",
                    ),
                );
            }
            return;
        }
        // in a macro body: reported when the body is expanded (SPEC §9.3)
        let deferred = self.in_template();
        self.ast.stats.unsupported.push(UnsupportedHit {
            kind,
            name: sym,
            span,
            package: None,
            deferred,
        });
        if deferred {
            return;
        }
        let msg = match kind {
            Unsupported::Catcode if name == "ExplSyntaxOn" || name == "ExplSyntaxOff" => {
                "`\\ExplSyntaxOn` changes catcodes (expl3); this region needs the fallback engine"
                    .to_owned()
            }
            _ => format!("`\\{name}` is not supported ({})", kind.describe()),
        };
        self.emit(
            Diagnostic::new(kind.code(), msg)
                .with_primary(span, "")
                .with_note("SPEC §9.3: with --fallback=auto the document is compiled with an installed pdflatex"),
        );
    }

    fn record_unknown(&mut self, ns: Ns, name: &str, span: Span) {
        // package internals are reported when the document uses them (§5.8)
        if self.in_template() || self.silent > 0 || !self.pkgs.is_empty() {
            return;
        }
        if self.foreign > 0 && ns == Ns::Command {
            return;
        }
        let (index, is_cmd) = match ns {
            Ns::Command => (&mut self.unknown_index, true),
            Ns::Env => (&mut self.unknown_env_index, false),
        };
        if let Some(&i) = index.get(name) {
            let list = if is_cmd {
                &mut self.ast.stats.unknown_commands
            } else {
                &mut self.ast.stats.unknown_environments
            };
            list[i].count += 1;
            return;
        }
        let sym = self.ast.interner.intern(name);
        let list = if is_cmd {
            &mut self.ast.stats.unknown_commands
        } else {
            &mut self.ast.stats.unknown_environments
        };
        index.insert(name.into(), list.len());
        list.push(UnknownUse {
            name: sym,
            first: span,
            count: 1,
        });
        let mut d = if is_cmd {
            Diagnostic::new(
                codes::UNKNOWN_COMMAND,
                format!("unknown command `\\{name}`"),
            )
            .with_primary(span, "no signature is known for this command")
            .with_note("following `[..]` and `{..}` groups are taken as its arguments (SPEC §3.3)")
        } else {
            Diagnostic::new(
                codes::UNKNOWN_ENVIRONMENT,
                format!("unknown environment `{name}`"),
            )
            .with_primary(span, "no signature is known for this environment")
        };
        if let Some(best) = self.suggest(ns, name) {
            let repl = if is_cmd {
                format!("\\{best}")
            } else {
                format!("\\begin{{{best}}}")
            };
            d = d.with_suggestion(format!("a similar name exists: `{repl}`"), span, repl);
        }
        self.emit(d);
    }

    fn suggest(&self, ns: Ns, name: &str) -> Option<String> {
        if name.len() < 4 {
            return None;
        }
        let max = if name.len() >= 6 { 2 } else { 1 };
        let mut best: Option<(usize, &str)> = None;
        for cand in self.table.base_names_near(ns, name.chars().count(), max) {
            let d = edit_distance(name, cand, 2);
            if d <= max && best.is_none_or(|(bd, bc)| d < bd || (d == bd && cand < bc)) {
                best = Some((d, cand));
            }
        }
        best.map(|(_, c)| c.to_owned())
    }

    fn record_unknown_package(&mut self, name: &str, span: Span, class: bool) {
        if self.in_template() || self.silent > 0 {
            return;
        }
        if let Some(&i) = self.unknown_pkg_index.get(name) {
            self.ast.stats.unknown_packages[i].count += 1;
            return;
        }
        let sym = self.ast.intern(name);
        self.unknown_pkg_index
            .insert(name.into(), self.ast.stats.unknown_packages.len());
        self.ast.stats.unknown_packages.push(UnknownUse {
            name: sym,
            first: span,
            count: 1,
        });
        let what = if class { "document class" } else { "package" };
        self.emit(
            Diagnostic::new(codes::UNKNOWN_PACKAGE, format!("unknown {what} `{name}`"))
                .with_primary(span, "no native module; it is ignored (SPEC §5.8)"),
        );
    }

    // ---- tokens -----------------------------------------------------------------------

    fn peek(&mut self) -> Token<'s> {
        if let Some((t, _)) = self.peeked {
            return t;
        }
        let st = self.lexer.state();
        let mut t = self.lexer.next_token();
        if let Some(l) = self.limit {
            let l32 = u32::try_from(l).unwrap_or(u32::MAX);
            if t.start >= l32 {
                // the delimited end of an optional argument (§3.4)
                t = Token {
                    kind: TokenKind::Eof,
                    start: l32,
                    end: l32,
                };
            } else if t.end > l32 {
                if let TokenKind::Text(s) = t.kind {
                    let n = (l32 - t.start) as usize;
                    if s.is_char_boundary(n) {
                        t = Token {
                            kind: TokenKind::Text(&s[..n]),
                            start: t.start,
                            end: l32,
                        };
                    }
                }
            }
        }
        self.peeked = Some((t, st));
        t
    }

    /// The first `close` at brace depth 0 after `from`, skipping comments and escaped
    /// characters: where TeX's delimited argument scanning ends (§3.4).
    fn raw_close(&self, from: usize, close: char) -> Option<usize> {
        let b = &self.src.as_bytes()[..self.lexer.end()];
        let mut i = from;
        let mut depth = 0i32;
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
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                }
                c if depth == 0 && char::from(c) == close => return Some(i),
                _ => {}
            }
            i += 1;
        }
        None
    }

    fn bump(&mut self) -> Token<'s> {
        let t = self.peek();
        self.peeked = None;
        t
    }

    /// Byte position and lexer state of the first unconsumed character.
    fn raw_pos(&self) -> (usize, LexState) {
        match self.peeked {
            Some((t, st)) => (t.start as usize, st),
            None => (self.lexer.pos(), self.lexer.state()),
        }
    }

    fn reset_to(&mut self, pos: usize, prev: LexState) {
        self.peeked = None;
        let st = LexState {
            skip_ws: false,
            line_has_content: true,
            ..prev
        };
        self.lexer.reset(pos, st);
    }

    /// Splits the first `n` bytes off the peeked `Text` token and returns them as a token.
    fn split_text(&mut self, n: usize) -> Token<'s> {
        let Some((t, st)) = self.peeked else {
            return self.bump();
        };
        let TokenKind::Text(s) = t.kind else {
            return self.bump();
        };
        if n >= s.len() {
            self.peeked = None;
            return t;
        }
        let (a, b) = s.split_at(n);
        let mid = t.start + n as u32;
        self.peeked = Some((
            Token {
                kind: TokenKind::Text(b),
                start: mid,
                end: t.end,
            },
            st,
        ));
        Token {
            kind: TokenKind::Text(a),
            start: t.start,
            end: mid,
        }
    }

    /// If the next token is text starting with `c`, consumes `c` and returns its span.
    fn eat_char(&mut self, c: char) -> Option<Span> {
        let t = self.peek();
        if let TokenKind::Text(s) = t.kind {
            if s.starts_with(c) {
                let t = self.split_text(c.len_utf8());
                return Some(self.tok_span(&t));
            }
        }
        None
    }

    /// Skips spaces and comments (before mandatory arguments, §3.4).
    fn skip_spaces(&mut self) {
        while matches!(self.peek().kind, TokenKind::Space | TokenKind::Comment(_)) {
            self.bump();
        }
    }

    /// Skips comments only (before optional arguments: D-003 forbids skipping spaces).
    fn skip_comments(&mut self) {
        while matches!(self.peek().kind, TokenKind::Comment(_)) {
            self.bump();
        }
    }

    fn here(&mut self) -> Span {
        let t = self.peek();
        self.sp(t.start, t.start)
    }

    fn push(&mut self, kind: NodeKind, span: Span) -> NodeId {
        self.ast.push(kind, span)
    }

    fn list_span(&self, ids: &[NodeId], fallback: Span) -> Span {
        match (ids.first(), ids.last()) {
            (Some(&a), Some(&b)) => self.ast.span(a).to(self.ast.span(b)),
            _ => fallback,
        }
    }

    // ---- nesting ----------------------------------------------------------------------

    fn enter(&mut self, span: Span) -> bool {
        if self.depth >= MAX_NESTING {
            if !self.nesting_reported {
                self.nesting_reported = true;
                self.emit(
                    Diagnostic::new(codes::NESTING_TOO_DEEP, "nesting too deep")
                        .with_primary(span, format!("more than {MAX_NESTING} nested constructs")),
                );
            }
            return false;
        }
        self.depth += 1;
        true
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// At maximum nesting: skips a balanced `{..}` (the `{` is already consumed).
    fn skip_balanced(&mut self) -> u32 {
        let mut depth = 1u32;
        loop {
            let t = self.bump();
            match t.kind {
                TokenKind::BeginGroup => depth += 1,
                TokenKind::EndGroup => {
                    depth -= 1;
                    if depth == 0 {
                        return t.end;
                    }
                }
                TokenKind::Eof => return t.end,
                _ => {}
            }
        }
    }

    fn at_template_top(&self) -> bool {
        self.template
            .last()
            .is_some_and(|t| self.brace_depth == t.brace_base)
    }

    // ---- lists ------------------------------------------------------------------------

    /// Parses items into `out` until a terminator of `ctx` (or of an enclosing construct).
    pub(crate) fn parse_seq(&mut self, ctx: Ctx, out: &mut Vec<NodeId>) -> Stop {
        self.seq_depth += 1;
        let start = out.len();
        let stop = self.parse_seq_inner(ctx, out);
        if stop == Stop::Eof {
            let at = self.lexer.end();
            let level = self.seq_depth;
            if let Some(f) = self.fences.last_mut() {
                if f.at == at && level > f.level {
                    // an unclosed construct that the fence contained (SPEC §10)
                    f.deep += 1;
                    if f.first.is_none() {
                        f.first = out.get(start).map(|&n| self.ast.span(n).start);
                    }
                }
            }
        }
        self.seq_depth -= 1;
        stop
    }

    /// Sets a fence at `at` (no further than the current one) for the list at `level`.
    fn push_fence(&mut self, at: usize, level: u32) {
        let at = at.min(self.lexer.end());
        self.fences.push(Fence {
            at,
            level,
            deep: 0,
            first: None,
        });
        let (pos, st) = self.raw_pos();
        self.peeked = None;
        self.lexer.set_end(at);
        self.lexer.reset(pos, st);
    }

    /// Removes the innermost fence; lexing resumes at it.
    fn pop_fence(&mut self) -> Option<Fence> {
        let f = self.fences.pop()?;
        let end = self.fences.last().map_or(self.src.len(), |g| g.at);
        let (pos, st) = match self.peeked.take() {
            Some((t, st)) => (t.start as usize, st),
            None => (self.lexer.pos(), self.lexer.state()),
        };
        self.lexer.set_end(end);
        self.lexer.reset(pos, st);
        Some(f)
    }

    #[allow(clippy::too_many_lines)] // one arm per token kind
    fn parse_seq_inner(&mut self, ctx: Ctx, out: &mut Vec<NodeId>) -> Stop {
        loop {
            if self.pending_end.is_some() {
                return Stop::End;
            }
            let t = self.peek();
            let span = self.tok_span(&t);
            match t.kind {
                TokenKind::Eof => return Stop::Eof,
                TokenKind::EndGroup => {
                    if ctx.has(Ctx::BRACE) || self.brace_depth > 0 {
                        return Stop::Brace;
                    }
                    self.bump();
                    self.emit(
                        Diagnostic::new(codes::UNMATCHED_CLOSE_BRACE, "unmatched `}`")
                            .with_primary(span, "this brace closes nothing")
                            .with_suggestion("remove it", span, ""),
                    );
                }
                TokenKind::BeginGroup => {
                    let g = self.parse_group(ctx);
                    out.push(g);
                }
                TokenKind::Text(s) => {
                    if let Some(c) = ctx.close {
                        if let Some(i) = s.find(c) {
                            if i == 0 {
                                return Stop::Close;
                            }
                            let pre = self.split_text(i);
                            self.text_node(pre, ctx, out);
                            continue;
                        }
                    }
                    self.bump();
                    self.text_node(t, ctx, out);
                }
                TokenKind::Space => {
                    self.bump();
                    if !ctx.math() {
                        out.push(self.push(NodeKind::Space, span));
                    }
                }
                TokenKind::ParBreak => {
                    if ctx.has(Ctx::PAR) {
                        return Stop::Par;
                    }
                    self.bump();
                    if ctx.math() {
                        if !ctx.lenient() && !self.in_template() {
                            self.emit(
                                Diagnostic::new(codes::PAR_IN_MATH, "blank line in display math")
                                    .with_primary(span, "remove this blank line"),
                            );
                        }
                    } else {
                        out.push(self.push(NodeKind::ParBreak, span));
                    }
                }
                TokenKind::Comment(c) => {
                    self.bump();
                    if !ctx.math() {
                        let sym = self.ast.intern(c);
                        out.push(self.push(NodeKind::Comment(sym), span));
                    }
                }
                TokenKind::MathShift => {
                    if ctx.has(Ctx::DOLLAR) {
                        return Stop::Dollar;
                    }
                    if ctx.math() {
                        self.bump();
                        if !ctx.lenient() && !self.in_template() {
                            self.emit(
                                Diagnostic::new(codes::UNEXPECTED_MATH_CLOSE, "`$` inside math")
                                    .with_primary(span, "this `$` does not close the current math"),
                            );
                        }
                        continue;
                    }
                    self.parse_dollar_math(ctx, out);
                }
                TokenKind::AlignTab => {
                    if ctx.has(Ctx::ALIGN) {
                        return Stop::Align;
                    }
                    self.bump();
                    if !ctx.lenient() && !self.in_template() {
                        self.emit(
                            Diagnostic::new(
                                codes::ALIGN_OUTSIDE_ALIGNMENT,
                                "`&` outside an alignment",
                            )
                            .with_primary(span, "not inside tabular, align, array, ...")
                            .with_suggestion(
                                "write a literal ampersand",
                                span,
                                "\\&",
                            ),
                        );
                    }
                    out.push(self.push(NodeKind::AlignMark, span));
                }
                TokenKind::Superscript | TokenKind::Subscript => {
                    self.bump();
                    let sup = t.kind == TokenKind::Superscript;
                    if ctx.math() {
                        self.parse_script(sup, span, ctx, out);
                    } else {
                        if !ctx.lenient() && !self.in_template() {
                            let what = if sup {
                                "superscript `^`"
                            } else {
                                "subscript `_`"
                            };
                            self.emit(
                                Diagnostic::new(
                                    codes::SCRIPT_OUTSIDE_MATH,
                                    format!("{what} outside math"),
                                )
                                .with_primary(span, "only valid in math")
                                .with_note("did you forget a `$`?"),
                            );
                        }
                        let sym = self.ast.intern(if sup { "^" } else { "_" });
                        out.push(self.push(NodeKind::Text(sym), span));
                    }
                }
                TokenKind::Active => {
                    self.bump();
                    out.push(self.push(NodeKind::Tilde, span));
                }
                TokenKind::Param { hashes, digit } => {
                    self.bump();
                    let n = self.param_node(hashes, digit, span, ctx);
                    out.push(n);
                }
                TokenKind::Error(LexError::TrailingBackslash) => {
                    self.bump();
                    self.emit(
                        Diagnostic::new(codes::TRAILING_BACKSLASH, "`\\` at end of input")
                            .with_primary(span, "expected a command name"),
                    );
                }
                TokenKind::ControlWord("egroup") if ctx.has(Ctx::EGROUP) => return Stop::Egroup,
                TokenKind::ControlWord(name) => {
                    if let Err(stop) = self.control(name, t, ctx, out) {
                        return stop;
                    }
                }
                TokenKind::ControlSymbol(c) => {
                    let mut buf = [0u8; 4];
                    let name: &str = c.encode_utf8(&mut buf);
                    let name = name.to_owned();
                    if let Err(stop) = self.control(&name, t, ctx, out) {
                        return stop;
                    }
                }
            }
        }
    }

    fn text_node(&mut self, t: Token<'s>, ctx: Ctx, out: &mut Vec<NodeId>) {
        let TokenKind::Text(s) = t.kind else { return };
        if !ctx.math() {
            let sym = self.ast.intern(s);
            out.push(self.push(NodeKind::Text(sym), self.tok_span(&t)));
            return;
        }
        for (i, ch) in s.char_indices() {
            let start = t.start + i as u32;
            let span = self.sp(start, start + ch.len_utf8() as u32);
            if ch == '\'' {
                self.add_prime(span, out);
            } else {
                out.push(self.push(
                    NodeKind::MathChar {
                        ch,
                        class: AtomClass::of_char(ch),
                    },
                    span,
                ));
            }
        }
    }

    fn param_node(&mut self, hashes: u8, digit: Option<u8>, span: Span, ctx: Ctx) -> NodeId {
        let depth = if hashes.is_power_of_two() {
            Some(hashes.trailing_zeros() as u8)
        } else {
            None
        };
        if let (true, Some(number), Some(depth)) = (self.in_template(), digit, depth) {
            let level = self.template.len() - 1;
            if (depth as usize) <= level {
                let frame = &mut self.template[depth as usize];
                if let Some(m) = frame.param_modes.get_mut(number as usize - 1) {
                    *m |= if ctx.math() { 2 } else { 1 }
                        | if ctx.lenient() { 4 } else { 8 }
                        | if ctx.has(Ctx::ALIGN) { 16 } else { 0 };
                }
                let n = frame.nparams;
                if number > n && self.silent == 0 {
                    self.emit(
                        Diagnostic::new(
                            codes::PARAM_OUT_OF_RANGE,
                            format!("parameter `#{number}` out of range"),
                        )
                        .with_primary(span, format!("the macro has {n} parameter(s)")),
                    );
                }
            }
            self.push(NodeKind::Param { number, depth }, span)
        } else {
            if !ctx.lenient() {
                let msg = if self.in_template() {
                    "`#` must be followed by a parameter number 1..9"
                } else {
                    "`#` outside a macro body"
                };
                self.emit(
                    Diagnostic::new(codes::PARAM_OUTSIDE_MACRO, msg)
                        .with_primary(span, "")
                        .with_suggestion("write a literal hash", span, "\\#"),
                );
            }
            let text = self.src.get(span.range()).unwrap_or("#");
            let sym = self.ast.intern(text);
            self.push(NodeKind::Text(sym), span)
        }
    }

    /// `{..}` as a group item (a scope, §4.3).
    fn parse_group(&mut self, ctx: Ctx) -> NodeId {
        let open = self.bump();
        let ospan = self.tok_span(&open);
        if !self.enter(ospan) {
            let end = self.skip_balanced();
            return self.push(NodeKind::Group(Vec::new()), self.sp(open.start, end));
        }
        self.brace_depth += 1;
        self.table.push_scope();
        let mut body = Vec::new();
        let stop = self.parse_seq(ctx.inner().with(Ctx::BRACE), &mut body);
        self.table.pop_scope();
        self.brace_depth -= 1;
        self.leave();
        let end = self.close_brace(stop, ospan, &body);
        self.push(NodeKind::Group(body), self.sp(open.start, end))
    }

    /// Consumes the `}` that ended a group, or reports the unclosed `{`. Returns the end
    /// offset of the group.
    fn close_brace(&mut self, stop: Stop, open: Span, body: &[NodeId]) -> u32 {
        if stop == Stop::Brace {
            let c = self.bump();
            return c.end;
        }
        let end = self.list_span(body, open).end;
        self.emit(
            Diagnostic::new(codes::UNCLOSED_GROUP, "unclosed `{`")
                .with_primary(open, "this group is never closed")
                .with_note("braces must balance within a file (SPEC §2.2)"),
        );
        end
    }

    // ---- control sequences ------------------------------------------------------------

    /// Handles a control word/symbol at the head of the stream. `Err(stop)` means the
    /// token terminates the current list and was not consumed.
    #[allow(clippy::too_many_lines)] // one arm per entry kind
    fn control(
        &mut self,
        name: &str,
        t: Token<'s>,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) -> Result<(), Stop> {
        let span = self.tok_span(&t);
        if !self.in_template() {
            match name {
                "bgroup" | "begingroup" => self.open_groups += 1,
                "egroup" | "endgroup" => self.open_groups = self.open_groups.saturating_sub(1),
                _ => {}
            }
        }
        if name == "expandafter" && self.pkgs.is_empty() && self.expandafter_idiom(ctx, out) {
            return Ok(());
        }
        // math delimiters (fixed, §3.1)
        if let TokenKind::ControlSymbol(c @ ('[' | ']' | '(' | ')')) = t.kind {
            return self.math_delim(c, span, ctx, out);
        }
        let entry = self.table.command(name).cloned();
        if entry.is_none() && self.in_template() {
            // the command form of an environment in a definition (wrapfig's
            // `\newenvironment{mywrapfig}{\wrapfigure[#1]{r}{#2}..}{..\endwrapfigure}`):
            // `\X` is `\begin{X}` and `\endX` its `\end{X}` (D-002, SPEC §4.2)
            if self.table.environment(name).is_some() {
                self.bump();
                let end = t.start + u32::try_from(name.len() + 1).unwrap_or(0);
                self.parse_environment_named(t, name, end, ctx, out);
                return Ok(());
            }
            if let Some(env) = name.strip_prefix("end") {
                if self.table.environment(env).is_some() {
                    if self.envs.last().is_some_and(|e| *e.name == *env) {
                        // the end code's closer of the begin code's open environment
                        self.bump();
                        self.pending_end = Some(PendingEnd {
                            name: env.into(),
                            span,
                        });
                        return Err(Stop::End);
                    }
                    if let Some(f) = self.template.last() {
                        if self.envs.len() <= f.env_base {
                            self.bump();
                            let sym = self.ast.intern(env);
                            if let Some(f) = self.template.last_mut() {
                                f.closers.push(env.into());
                            }
                            out.push(self.push(NodeKind::Closer(sym), span));
                            return Ok(());
                        }
                    }
                }
            }
        }
        let Some(entry) = entry else {
            self.bump();
            if name.len() > 2
                && name.starts_with("if")
                && is_word_name(name)
                && !self.not_cond.contains(name)
                && self.try_unknown_conditional(name, span, ctx, out)
            {
                // decided by the expander if a `\newif` declares it later (§4.4)
                return Ok(());
            }
            self.record_unknown(Ns::Command, name, span);
            let args = self.greedy_args(ctx);
            let node = self.command_node(name, args, false, false, span);
            out.push(node);
            return Ok(());
        };
        match &entry.kind {
            EntryKind::End => {
                return self.handle_end(span, out);
            }
            EntryKind::Else | EntryKind::Or | EntryKind::Fi => {
                if ctx.has(Ctx::COND) {
                    return Err(match entry.kind {
                        EntryKind::Else => Stop::Else,
                        EntryKind::Or => Stop::Or,
                        _ => Stop::Fi,
                    });
                }
                self.bump();
                if !self.in_template() && !ctx.lenient() && entry.unsupported.is_none() {
                    self.emit(
                        Diagnostic::new(
                            codes::STRAY_CONDITIONAL,
                            format!("`\\{name}` without `\\if`"),
                        )
                        .with_primary(span, "no conditional is open here"),
                    );
                }
                if let Some(u) = entry.unsupported {
                    self.report_unsupported(u, name, span);
                }
                out.push(self.command_node(name, Vec::new(), true, false, span));
                return Ok(());
            }
            EntryKind::Right | EntryKind::Middle if ctx.math() => {
                if ctx.has(Ctx::RIGHT) {
                    return Err(if entry.kind == EntryKind::Right {
                        Stop::Right
                    } else {
                        Stop::Middle
                    });
                }
                self.bump();
                let (code, msg) = if entry.kind == EntryKind::Right {
                    (codes::UNBALANCED_LEFT_RIGHT, "`\\right` without `\\left`")
                } else {
                    (
                        codes::MIDDLE_OUTSIDE_LEFT_RIGHT,
                        "`\\middle` outside `\\left..\\right`",
                    )
                };
                self.emit(Diagnostic::new(code, msg).with_primary(span, ""));
                let _ = self.read_delim(span);
                return Ok(());
            }
            EntryKind::RowEnd if ctx.has(Ctx::ALIGN) => return Err(Stop::RowEnd),
            EntryKind::Command if !entry.closes.is_empty() && self.at_opener_level() => {
                return Err(Stop::Closer);
            }
            _ => {}
        }
        if name == "csname" {
            if let Some(r) = self.csname_environment(t, ctx, out) {
                return r;
            }
        }
        if let Some(u) = entry.unsupported {
            self.report_unsupported(u, name, span);
        }
        match entry.kind.clone() {
            EntryKind::Begin => {
                if self.document_sync(span) {
                    return Ok(());
                }
                self.bump();
                self.parse_environment(t, ctx, out);
            }
            EntryKind::Conditional(crate::sigtable::CondKind::False) if !self.doc_begun => {
                self.bump();
                self.parse_iffalse(name, span, ctx, out);
            }
            EntryKind::Conditional(kind) => {
                self.bump();
                self.parse_conditional(name, span, kind, ctx, out);
            }
            EntryKind::Definer(form) => {
                self.bump();
                self.parse_definition(form, name, span, ctx, out);
            }
            EntryKind::Global => {
                self.bump();
                self.skip_spaces();
                let next = self.peek();
                if let TokenKind::ControlWord(n) = next.kind {
                    if matches!(
                        self.table.command(n).map(|e| &e.kind),
                        Some(EntryKind::Definer(_))
                    ) {
                        self.pending_global = true;
                        let r = self.control(n, next, ctx, out);
                        self.pending_global = false;
                        return r;
                    }
                }
                out.push(self.command_node(name, Vec::new(), true, false, span));
            }
            EntryKind::Left if ctx.math() => {
                self.bump();
                self.parse_left_right(span, ctx, out);
            }
            EntryKind::Limits(b) if ctx.math() => {
                self.bump();
                self.apply_limits(b, span, name, out);
            }
            EntryKind::MathSymbol(class) if ctx.math() => {
                self.bump();
                let sym = self.ast.intern(name);
                out.push(self.push(NodeKind::MathSymbol { name: sym, class }, span));
            }
            _ => {
                self.bump();
                let node = self.normal_command(name, span, &entry, ctx);
                out.push(node);
                self.after_command(&entry, node);
                if !entry.opens.is_empty() && (entry.body.math || entry.body.align) {
                    return self.opener_region(&entry, ctx, out);
                }
                if name == "FolioPackage" || name == "FolioEndPackage" {
                    self.package_marker(name, node);
                    if name == "FolioPackage" {
                        self.package_region(out);
                    }
                } else if name == "FolioRegion" {
                    self.file_region(node, out);
                }
            }
        }
        Ok(())
    }

    /// The material after a command whose body leaves a math or alignment environment
    /// open (`\newcommand\be{\begin{eqnarray}}`): parsed in that environment's mode up
    /// to the command that closes it (`\ee`), which stays in `out` (D-002). The expander
    /// moves the material into the environment.
    fn opener_region(
        &mut self,
        entry: &Entry,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) -> Result<(), Stop> {
        if self.in_template() {
            return Ok(());
        }
        let bctx = Ctx::mode(entry.body.math, ctx.lenient());
        let inner = entry.opens.last().cloned().unwrap_or_default();
        self.openers
            .push((self.brace_depth, self.envs.len(), inner));
        let stop = if entry.body.align {
            let (rows, stop) = self.parse_rows(bctx);
            out.push(rows);
            stop
        } else {
            self.parse_seq(bctx, out)
        };
        self.openers.pop();
        out.extend(self.region_end.take());
        match stop {
            Stop::Closer => Ok(()),
            other => Err(other),
        }
    }

    /// At the brace and environment depth of the innermost opener region.
    fn at_opener_level(&self) -> bool {
        self.openers
            .last()
            .is_some_and(|o| o.0 == self.brace_depth && o.1 == self.envs.len())
    }

    /// `\FolioPackage{name}{options}` / `\FolioEndPackage{name}` (§5.8).
    fn package_marker(&mut self, name: &str, node: NodeId) {
        if name == "FolioEndPackage" {
            if let Some((pkg, _, count, other)) = self.pkgs.pop() {
                if other > 0 {
                    let span = self.ast.span(node);
                    self.emit(
                        Diagnostic::new(
                            codes::PACKAGE_CONSTRUCT_SKIPPED,
                            format!(
                                "{other} parse problem(s) in package `{pkg}` were ignored \
                                 (package code is outside the document's diagnostics, §5.8)"
                            ),
                        )
                        .with_primary(span, "end of the package"),
                    );
                }
                if count > 3 {
                    let span = self.ast.span(node);
                    self.emit(
                        Diagnostic::new(
                            codes::PACKAGE_CONSTRUCT_SKIPPED,
                            format!(
                                "{} more constructs in package `{pkg}` are outside the \
                                 class-author subset; skipped",
                                count - 3
                            ),
                        )
                        .with_primary(span, "end of the package"),
                    );
                }
            }
            return;
        }
        let NodeKind::Command(c) = self.ast.kind(node) else {
            return;
        };
        let pkg = c
            .args
            .first()
            .and_then(Arg::nodes)
            .and_then(|n| self.ast.plain_text(n))
            .unwrap_or_default();
        // the package's first line follows the marker's `%` and line end
        let start = self.ast.span(node).end + 2;
        self.pkgs.push((pkg.trim().into(), start, 0, 0));
    }

    /// `\begin{document}` is a synchronisation point (SPEC §10): met inside a construct
    /// of the preamble that is still open (an unclosed group or definition body, a
    /// conditional without `\fi`), it sets a fence there so that every open construct
    /// ends before it and the root list parses the document. Not inside `\iffalse`
    /// (commented-out text) or a package region. Returns `true` if it did.
    fn document_sync(&mut self, span: Span) -> bool {
        if self.doc_begun {
            return false;
        }
        let (pos, _) = self.raw_pos();
        let after = self.lexer.skip_blanks_raw(span.end as usize);
        let is_doc = self
            .src
            .get(after..self.lexer.end())
            .is_some_and(|t| t.starts_with("{document}"));
        if !is_doc {
            return false;
        }
        if (self.false_conds > 0 && self.force_sync == 0)
            || self.silent > 0
            || !self.pkgs.is_empty()
        {
            return false;
        }
        if self.seq_depth <= 1 && self.arg_depth == 0 && self.template.is_empty() {
            self.doc_begun = true;
            return false;
        }
        if self.fences.iter().any(|f| f.level == 1) {
            return false;
        }
        let _ = pos;
        self.emit(
            Diagnostic::new(
                codes::DOCUMENT_SYNC,
                "`\\begin{document}` inside a construct of the preamble that is still open",
            )
            .with_primary(span, "the open constructs end here")
            .with_note(
                "SPEC §10: `\\begin{document}` is a synchronisation point; the unclosed \
                 constructs are reported separately",
            ),
        );
        self.push_fence(span.start as usize, 1);
        true
    }

    /// `t` is the `\begin` of the document's `\begin{document}` (not yet parsed): it is
    /// never taken as a command name or an argument (SPEC §10).
    pub(crate) fn is_document_begin(&self, t: &Token<'_>) -> bool {
        if self.doc_begun || t.kind != TokenKind::ControlWord("begin") {
            return false;
        }
        let after = self.lexer.skip_blanks_raw(t.end as usize);
        self.src
            .get(after..self.lexer.end())
            .is_some_and(|r| r.starts_with("{document}"))
    }

    /// `name` is a built-in the parser's grammar depends on (`\begin`, `\end`, `\fi`,
    /// the definition forms, ...): a definition of it is not registered, so that no
    /// package or preamble can break the parse of the document (SPEC §4.1, §10).
    pub(crate) fn is_structural(&self, name: &str) -> bool {
        self.table.command(name).is_some_and(|e| {
            matches!(e.origin, crate::sigtable::Origin::Builtin(_))
                && matches!(
                    e.kind,
                    EntryKind::Begin
                        | EntryKind::End
                        | EntryKind::Else
                        | EntryKind::Or
                        | EntryKind::Fi
                        | EntryKind::Left
                        | EntryKind::Right
                        | EntryKind::Middle
                        | EntryKind::Global
                        | EntryKind::Definer(_)
                        | EntryKind::UsePackage
                        | EntryKind::DocumentClass
                        | EntryKind::Conditional(_)
                )
        })
    }

    /// Lifts a `\begin{document}` fence the root list has reached (SPEC §10).
    fn lift_root_fence(&mut self) -> bool {
        if self
            .fences
            .last()
            .is_some_and(|f| f.level == 1 && f.at == self.lexer.end())
        {
            self.pop_fence();
            return true;
        }
        false
    }

    /// `\FolioRegion{name}`: a spliced file of document text (the `.bbl`, §7.1) up to
    /// its `\FolioEndRegion{name}`, parsed as a contained region (SPEC §10) like a
    /// package's, but kept whatever it contains.
    fn file_region(&mut self, node: NodeId, out: &mut Vec<NodeId>) {
        let NodeKind::Command(c) = self.ast.kind(node) else {
            return;
        };
        let name = c
            .args
            .first()
            .and_then(Arg::nodes)
            .and_then(|n| self.ast.plain_text(n))
            .unwrap_or_default();
        let needle = format!("\\FolioEndRegion{{{}}}", name.trim());
        let (pos, _) = self.raw_pos();
        let limit = self.lexer.end();
        let end = self
            .src
            .get(pos..limit)
            .and_then(|t| t.find(&needle))
            .map_or(limit, |i| pos + i);
        let envs = std::mem::take(&mut self.envs);
        let braces = std::mem::replace(&mut self.brace_depth, 0);
        let pending = self.pending_end.take();
        self.push_fence(end, self.seq_depth + 1);
        loop {
            match self.parse_seq(Ctx::text(), out) {
                Stop::Eof => break,
                _ => {
                    if !self.drop_pending_end() {
                        self.bump();
                    }
                }
            }
        }
        self.pop_fence();
        self.envs = envs;
        self.brace_depth = braces;
        self.pending_end = pending;
    }

    /// Parses the text of a spliced package (§5.8), up to its `\FolioEndPackage`, as a
    /// contained region (SPEC §10): the lexer stops at the end marker, so a construct the
    /// package leaves open ends there instead of swallowing the document, and terminators
    /// of constructs open outside (`}`, `\end`, `\fi`) do not close them. A package with
    /// such an unclosed construct is dropped as a whole (its definitions are undone, its
    /// code is not executed) with a `W0113` warning: a package folio cannot read never
    /// makes the document worse than ignoring the package.
    fn package_region(&mut self, out: &mut Vec<NodeId>) {
        let Some((pkg, first_line, _, _)) = self.pkgs.last().cloned() else {
            return;
        };
        let needle = format!("\\FolioEndPackage{{{pkg}}}");
        let (pos, _) = self.raw_pos();
        let limit = self.lexer.end();
        let end = self
            .src
            .get(pos..limit)
            .and_then(|t| t.find(&needle))
            .map_or(limit, |i| pos + i);
        let envs = std::mem::take(&mut self.envs);
        let braces = std::mem::replace(&mut self.brace_depth, 0);
        let pending = self.pending_end.take();
        let unclosed = self.region_unclosed.take();
        let cp = self.table.checkpoint();
        let saved = (self.diags.len(), self.ast.stats.unsupported.len());
        self.push_fence(end, self.seq_depth + 1);
        let mut nodes = Vec::new();
        loop {
            match self.parse_seq(Ctx::text(), &mut nodes) {
                Stop::Eof => break,
                _ => {
                    if !self.drop_pending_end() {
                        self.bump();
                    }
                }
            }
        }
        let fence = self.pop_fence();
        self.envs = envs;
        self.brace_depth = braces;
        self.pending_end = pending;
        let what = std::mem::replace(&mut self.region_unclosed, unclosed);
        if fence.is_some_and(|f| f.deep > 0) {
            self.table.rollback(cp);
            // what was reported about the package's constructs no longer applies
            self.diags.truncate(saved.0);
            self.ast.stats.unsupported.truncate(saved.1);
            if let Some(p) = self.pkgs.last_mut() {
                p.2 = 0;
                p.3 = 0;
            }
            let (msg, span) = what.unwrap_or_else(|| {
                (
                    "a construct is never closed".into(),
                    self.sp(end as u32, end as u32),
                )
            });
            let line = self
                .src
                .get(first_line as usize..span.start as usize)
                .map_or(0, |t| t.matches('\n').count())
                + 1;
            self.emit(
                Diagnostic::new(
                    codes::PACKAGE_CONSTRUCT_SKIPPED,
                    format!(
                        "package `{pkg}` cannot be read ({msg}, line {line} of its file); \
                         the package is ignored"
                    ),
                )
                .with_primary(span, "never closed in the package")
                .with_note(
                    "SPEC §5.8/§10: a package whose code folio cannot read is dropped as a \
                     whole; the document is compiled without it",
                ),
            );
        } else {
            self.table.release(cp);
            out.extend(nodes);
        }
    }

    fn command_node(
        &mut self,
        name: &str,
        args: Vec<Arg>,
        known: bool,
        transparent: bool,
        span: Span,
    ) -> NodeId {
        let end = args
            .iter()
            .filter_map(|a| a.span)
            .map(|s| s.end)
            .max()
            .unwrap_or(span.end);
        let sym = self.ast.intern(name);
        let span = self.sp(span.start, end.max(span.end));
        self.push(
            NodeKind::Command(Box::new(Command {
                name: sym,
                args,
                known,
                transparent,
            })),
            span,
        )
    }

    fn normal_command(&mut self, name: &str, span: Span, entry: &Arc<Entry>, ctx: Ctx) -> NodeId {
        let test = entry.transparent
            && (name.starts_with("if") || name.starts_with("If") || name.starts_with("@if"));
        self.in_branch += u32::from(test);
        let args = self.parse_args(entry, ctx, span);
        self.in_branch -= u32::from(test);
        let name = entry.alias.as_deref().unwrap_or(name);
        self.command_node(name, args, true, entry.transparent, span)
    }

    fn math_delim(
        &mut self,
        c: char,
        span: Span,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) -> Result<(), Stop> {
        match c {
            ']' if ctx.has(Ctx::BRACKET_MATH) => return Err(Stop::BracketMath),
            ')' if ctx.has(Ctx::PAREN_MATH) => return Err(Stop::ParenMath),
            '[' | '(' if !ctx.math() => {
                self.bump();
                let delim = if c == '[' {
                    MathDelim::Bracket
                } else {
                    MathDelim::Paren
                };
                self.parse_math(delim, span, ctx, out);
                return Ok(());
            }
            _ => {}
        }
        self.bump();
        if c == ']' {
            if let Some(f) = self.template.last() {
                if self.envs.len() <= f.env_base {
                    let sym = self.ast.intern("\\[");
                    if let Some(f) = self.template.last_mut() {
                        f.closers.push("\\[".into());
                    }
                    out.push(self.push(NodeKind::Closer(sym), span));
                    return Ok(());
                }
            }
        }
        if !ctx.lenient() && !self.in_template() {
            self.emit(
                Diagnostic::new(codes::UNEXPECTED_MATH_CLOSE, format!("unexpected `\\{c}`"))
                    .with_primary(
                        span,
                        if ctx.math() {
                            "already in math"
                        } else {
                            "no math to close"
                        },
                    ),
            );
        }
        let name = c.to_string();
        out.push(self.command_node(&name, Vec::new(), true, false, span));
        Ok(())
    }

    /// Reports and discards a pending `\end{..}` that no construct claimed. Returns
    /// `false` if there was none.
    pub(crate) fn drop_pending_end(&mut self) -> bool {
        let Some(pe) = self.pending_end.take() else {
            return false;
        };
        self.emit(
            Diagnostic::new(
                codes::UNMATCHED_END,
                format!("`\\end{{{}}}` does not close anything here", pe.name),
            )
            .with_primary(pe.span, "no matching `\\begin`")
            .with_suggestion("remove it", pe.span, ""),
        );
        true
    }

    /// `\csname X\endcsname` and `\csname endX\endcsname` with a literal environment
    /// name `X`: LaTeX's `\begin{X}` and `\end{X}` without the group (§4.4), as class
    /// and preamble wrappers write them (`\newenvironment{eq*}{\csname
    /// equation*\endcsname}{\csname endequation*\endcsname}`). `None`: not this form.
    fn csname_environment(
        &mut self,
        t: Token<'s>,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) -> Option<Result<(), Stop>> {
        let (pos, st) = self.raw_pos();
        let text = self.src.get(pos..self.lexer.end())?;
        let rest = text.strip_prefix("\\csname")?;
        let end = rest.find("\\endcsname")?;
        let name = rest[..end].trim();
        if name.is_empty() || name.contains(['\\', '#', '{', '}', '%', '\n', ' ']) {
            return None;
        }
        let after = pos + "\\csname".len() + end + "\\endcsname".len();
        // an environment now, or one a later package defines (amsmath's, starred)
        let is_env = |p: &Self, e: &str| {
            p.table.environment(e).is_some()
                || (p.table.command(e).is_none()
                    && e.chars().all(|c| c.is_ascii_alphabetic() || c == '*')
                    && (e.ends_with('*') || AMS_ENVIRONMENTS.contains(&e)))
        };
        let (is_end, env) = match name.strip_prefix("end") {
            Some(e) if is_env(self, e) => (true, e),
            _ if is_env(self, name) => (false, name),
            _ => return None,
        };
        let env = env.to_owned();
        if self.table.environment(&env).is_none() {
            // amsmath's environment before amsmath: its signature (math, alignment)
            let entry = crate::manifest::lookup("amsmath")
                .and_then(|p| p.sig)
                .and_then(|sig| crate::sigtable::parse_sig_file("amsmath", sig.text).ok())
                .and_then(|v| {
                    v.into_iter()
                        .find(|(ns, n, _)| *ns == Ns::Env && **n == *env)
                        .and_then(|(_, _, e)| e)
                });
            if let Some(e) = entry {
                self.table.define(Ns::Env, &env, Some(Arc::new(e)), true);
            }
        }
        let span = self.tok_span(&t);
        self.reset_to(after, st);
        self.csname_env = Some((env.clone(), u32::try_from(after).unwrap_or(u32::MAX)));
        if is_end {
            self.csname_env = None;
            return Some(self.end_named(span, env, u32::try_from(after).unwrap_or(u32::MAX), out));
        }
        self.parse_environment(t, ctx, out);
        self.csname_env = None;
        Some(Ok(()))
    }

    fn handle_end(&mut self, span: Span, out: &mut Vec<NodeId>) -> Result<(), Stop> {
        self.bump();
        let Some((name, end)) = self.read_env_name() else {
            self.emit(
                Diagnostic::new(
                    codes::MISSING_ENV_NAME,
                    "`\\end` without an environment name",
                )
                .with_primary(span, "expected `{name}`"),
            );
            out.push(self.command_node("end", Vec::new(), true, false, span));
            return Ok(());
        };
        self.end_named(span, name, end, out)
    }

    /// `\end{name}` read up to `end`.
    fn end_named(
        &mut self,
        span: Span,
        name: String,
        end: u32,
        out: &mut Vec<NodeId>,
    ) -> Result<(), Stop> {
        let full = self.sp(span.start, end);
        if self.at_opener_level() && self.openers.last().is_some_and(|o| *o.2 == *name) {
            // `\be .. \end{eqnarray}`: the environment's own end closes the region
            let sym = self.ast.intern(&name);
            self.region_end = Some(self.push(NodeKind::Closer(sym), full));
            return Err(Stop::Closer);
        }
        if let Some(f) = self.template.last() {
            if self.envs.len() <= f.env_base {
                // closes an environment opened outside the body (D-002)
                let sym = self.ast.intern(&name);
                if let Some(f) = self.template.last_mut() {
                    f.closers.push(name.into());
                }
                out.push(self.push(NodeKind::Closer(sym), full));
                return Ok(());
            }
        }
        if self.envs.is_empty() {
            self.emit(
                Diagnostic::new(
                    codes::UNMATCHED_END,
                    format!("`\\end{{{name}}}` without `\\begin{{{name}}}`"),
                )
                .with_primary(full, "no environment is open here")
                .with_suggestion("remove it", full, ""),
            );
            return Ok(());
        }
        // SPEC §3.1/§10: an `\end{x}` that matches no open environment closes the
        // innermost one (a typo) only if that environment's own `\end` does not follow
        // later; otherwise it is reported and ignored, so a stray `\end{tikzpicture}`
        // cannot close the figure (and then `\end{figure}` the document) around it
        let base = self.template.last().map_or(0, |f| f.env_base);
        let open_match = self.envs[base.min(self.envs.len())..]
            .iter()
            .any(|e| *e.name == *name);
        if !open_match {
            if let Some(inner) = self.envs.last().map(|e| e.name.clone()) {
                let own = format!("\\end{{{inner}}}");
                let later = self
                    .src
                    .get(full.end as usize..self.lexer.end())
                    .is_some_and(|t| t.contains(&own));
                if later {
                    self.emit(
                        Diagnostic::new(
                            codes::UNMATCHED_END,
                            format!("`\\end{{{name}}}` matches no open environment"),
                        )
                        .with_primary(full, format!("`{inner}` is open here; this is ignored"))
                        .with_suggestion("remove it", full, ""),
                    );
                    return Ok(());
                }
            }
        }
        self.pending_end = Some(PendingEnd {
            name: name.into(),
            span: full,
        });
        Err(Stop::End)
    }

    /// Reads `{name}` after `\begin`/`\end` (raw, so any characters are allowed).
    fn read_env_name(&mut self) -> Option<(String, u32)> {
        if let Some(n) = self.csname_env.take() {
            return Some(n);
        }
        self.skip_spaces();
        if self.peek().kind != TokenKind::BeginGroup {
            return None;
        }
        let (pos, st) = self.raw_pos();
        let r = self.lexer.read_raw_arg(pos, true);
        let name = self
            .src
            .get(r.body.0..r.body.1)
            .unwrap_or("")
            .trim()
            .to_owned();
        if !self.doc_begun && name.contains("\\begin{document}") {
            // an unclosed environment name never swallows the document (SPEC §10)
            self.reset_to(pos, st);
            return None;
        }
        self.reset_to(r.end, st);
        if r.error.is_some() || name.is_empty() {
            return None;
        }
        Some((name, r.end as u32))
    }

    // ---- arguments --------------------------------------------------------------------

    pub(crate) fn parse_args(&mut self, entry: &Entry, ctx: Ctx, cmd_span: Span) -> Vec<Arg> {
        self.arg_depth += 1;
        let user = matches!(entry.origin, crate::sigtable::Origin::User(_));
        self.user_args += u32::from(user);
        let args = self.parse_args_inner(entry, ctx, cmd_span);
        self.user_args -= u32::from(user);
        self.arg_depth -= 1;
        args
    }

    fn parse_args_inner(&mut self, entry: &Entry, ctx: Ctx, cmd_span: Span) -> Vec<Arg> {
        if entry.box_spec {
            if let Some(args) = self.box_args(entry, ctx, cmd_span) {
                return args;
            }
        }
        let at_spec = if entry.at_spec { self.at_spec() } else { None };
        let mut args = self.parse_sig_args(entry, ctx, cmd_span);
        if let Some(spec) = at_spec {
            let sym = self.ast.intern(&spec);
            args.push(Arg {
                shape: ArgShape::Bracket,
                value: ArgValue::Verbatim(sym),
                math: false,
                span: None,
            });
        }
        args
    }

    /// xy-pic's setup before a body (`@atspec`, SPEC §3.2): `\xymatrix@C=1pc@!R{..}`
    /// gives `@C=1pc@!R`, and the parser continues at the `{`. `None` (nothing consumed)
    /// when no `@` follows.
    fn at_spec(&mut self) -> Option<String> {
        let (pos, st) = self.raw_pos();
        let s = self.src.get(pos..self.lexer.end())?;
        let t = s.trim_start_matches([' ', '\t', '\r', '\n']);
        if !t.starts_with('@') {
            return None;
        }
        let lead = s.len() - t.len();
        let stop = t.find('{')?;
        let spec = &t[..stop];
        if spec.len() > 80 || spec.contains(['}', '$', '#', '%']) {
            return None;
        }
        let spec = spec.trim().to_string();
        self.reset_to(pos + lead + stop, st);
        Some(spec)
    }

    /// The arguments of `entry`'s signature, in order.
    #[allow(clippy::too_many_lines)] // one arm per argument kind
    fn parse_sig_args(&mut self, entry: &Entry, ctx: Ctx, cmd_span: Span) -> Vec<Arg> {
        let mut args = Vec::with_capacity(entry.sig.args.len());
        let specs = &entry.sig.args;
        let mut i = 0;
        let scoped = !entry.transparent;
        while i < specs.len() {
            let math = entry.arg_mode(i).unwrap_or(ctx.math());
            let lenient = entry.lenient_args & (1u64 << i.min(63)) != 0;
            let actx = Ctx::mode(math, ctx.lenient() || lenient);
            match &specs[i].kind {
                ArgKind::Mandatory => {
                    if entry.name_arg == Some(i) {
                        args.push(self.parse_name_arg(actx));
                    } else if entry.align_args & (1u64 << i.min(63)) != 0 && {
                        self.skip_spaces();
                        self.peek().kind == TokenKind::BeginGroup
                    } {
                        let (nodes, span) = self.brace_rows(actx, scoped);
                        args.push(Arg {
                            shape: ArgShape::Brace,
                            value: ArgValue::Nodes(nodes),
                            math,
                            span: Some(span),
                        });
                    } else {
                        args.push(self.parse_mandatory(actx, scoped, cmd_span));
                    }
                }
                ArgKind::Optional { .. } if entry.name_arg == Some(i) => {
                    args.push(self.parse_name_opt(actx));
                }
                ArgKind::Optional { .. } => {
                    if entry.opt_space {
                        self.skip_spaces(); // not a paragraph break
                    }
                    args.push(self.parse_optional('[', ']', ArgShape::Bracket, actx, scoped));
                }
                ArgKind::Star => args.push(self.parse_flag('*', ArgShape::Star)),
                ArgKind::Token(c) => args.push(self.parse_flag(*c, ArgShape::Token(*c))),
                ArgKind::Delimited {
                    open,
                    close,
                    required,
                    ..
                } => {
                    if *required {
                        self.skip_spaces();
                    }
                    let a = self.parse_optional(
                        *open,
                        *close,
                        ArgShape::Delimited(*open, *close),
                        actx,
                        scoped,
                    );
                    if *required && a.value == ArgValue::Absent {
                        self.emit(
                            Diagnostic::new(
                                codes::MISSING_ARGUMENT,
                                format!("missing `{open}..{close}` argument"),
                            )
                            .with_primary(cmd_span, "this command requires it"),
                        );
                    }
                    args.push(a);
                }
                ArgKind::Embellishment { .. } => {
                    let mut j = i;
                    let mut chars = Vec::new();
                    while let Some(ArgKind::Embellishment { ch, .. }) =
                        specs.get(j).map(|s| &s.kind)
                    {
                        chars.push(*ch);
                        j += 1;
                    }
                    args.extend(self.parse_embellishments(&chars, actx, scoped, cmd_span));
                    i = j;
                    continue;
                }
                ArgKind::OptionalGroup { .. } => {
                    self.skip_comments();
                    if self.peek().kind == TokenKind::BeginGroup {
                        args.push(self.parse_mandatory(actx, scoped, cmd_span));
                    } else {
                        args.push(Arg {
                            shape: ArgShape::Brace,
                            value: ArgValue::Absent,
                            math,
                            span: None,
                        });
                    }
                }
                ArgKind::Verbatim => args.push(self.parse_verbatim_arg()),
                ArgKind::Body => {}
                ArgKind::Until { lead, delim } => {
                    args.push(self.parse_until_arg(lead, delim, actx, cmd_span));
                }
            }
            i += 1;
        }
        args
    }

    /// A TeX delimited parameter (`ArgKind::Until`, SPEC §4.1): the material up to
    /// `delim` at brace depth 0 (comments and escaped braces skipped), parsed inside a
    /// fence at the delimiter, which is then consumed. Not found: absent, `E0107`.
    fn parse_until_arg(&mut self, lead: &str, delim: &str, ctx: Ctx, cmd_span: Span) -> Arg {
        let (pos, st) = self.raw_pos();
        let limit = self.lexer.end();
        let text = self.src.get(pos..limit).unwrap_or("");
        // the spaces after the command word are not part of the argument (§2.4)
        let mut start = if st.skip_ws {
            text.len() - text.trim_start_matches([' ', '\t']).len()
        } else {
            0
        };
        if !lead.is_empty() {
            let t = text.trim_start_matches([' ', '\t', '\r', '\n']);
            if t.starts_with(lead) {
                start = text.len() - t.len() + lead.len();
            }
        }
        let Some(at) = find_delimiter(&text[start..], delim) else {
            if self.in_template() {
                // in a macro body the delimiter may come from an argument at the use
                // (`\def\do##1{\@match##1}`): §9.3 when the body is expanded
                let name = self
                    .src
                    .get(cmd_span.range())
                    .unwrap_or("")
                    .trim_start_matches('\\')
                    .to_owned();
                self.report_unsupported(Unsupported::DelimitedDef, &name, cmd_span);
                return Arg {
                    shape: ArgShape::Until,
                    value: ArgValue::Absent,
                    math: ctx.math(),
                    span: None,
                };
            }
            self.emit(
                Diagnostic::new(
                    codes::MISSING_ARGUMENT,
                    format!("missing the delimiter `{delim}` of this macro's argument"),
                )
                .with_primary(cmd_span, "its definition reads up to it"),
            );
            return Arg {
                shape: ArgShape::Until,
                value: ArgValue::Absent,
                math: ctx.math(),
                span: None,
            };
        };
        let (from, to) = (pos + start, pos + start + at);
        self.reset_to(from, st);
        let envs = std::mem::take(&mut self.envs);
        let braces = std::mem::replace(&mut self.brace_depth, 0);
        let pending = self.pending_end.take();
        self.push_fence(to, self.seq_depth + 1);
        let mut nodes = Vec::new();
        loop {
            match self.parse_seq(ctx, &mut nodes) {
                Stop::Eof => break,
                _ => {
                    if !self.drop_pending_end() {
                        self.bump();
                    }
                }
            }
        }
        self.pop_fence();
        self.envs = envs;
        self.brace_depth = braces;
        self.pending_end = pending;
        let (_, st) = self.raw_pos();
        let after = to + delim.len();
        let cs = delim.starts_with('\\')
            && delim[1..].starts_with(|c: char| c.is_alphabetic() || c == '@');
        self.peeked = None;
        self.lexer.reset(
            after,
            LexState {
                skip_ws: cs,
                line_has_content: true,
                ..st
            },
        );
        Arg {
            shape: ArgShape::Until,
            value: ArgValue::Nodes(nodes),
            math: ctx.math(),
            span: Some(self.sp(from as u32, to as u32)),
        }
    }

    /// `\hbox to <dim>{..}`, `\hbox spread <dim>\bgroup..\egroup` (`@boxspec`, SPEC §3.2):
    /// the body, then the specification (`to 2cm`) as a `[..]` argument. `None` (and
    /// nothing consumed) without a specification or `\bgroup`.
    fn box_args(&mut self, entry: &Entry, ctx: Ctx, cmd_span: Span) -> Option<Vec<Arg>> {
        let (pos, st) = self.raw_pos();
        let s = self.src.get(pos..)?;
        let t = s.trim_start();
        let lead = s.len() - t.len();
        let kw = ["to", "spread"].into_iter().find(|k| {
            t.starts_with(k) && !t[k.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
        });
        let after = kw.map_or(0, str::len);
        let rest = &t[after..];
        let brace = rest.find('{');
        // only a `\bgroup` before the first brace counts: never scan the whole rest
        let bgroup = rest[..brace.unwrap_or(rest.len())].find("\\bgroup");
        let stop = match (brace, bgroup) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return None,
        };
        let dim = rest[..stop].trim();
        let is_bgroup = bgroup == Some(stop);
        if kw.is_none() && !(is_bgroup && dim.is_empty()) {
            return None;
        }
        if kw.is_some() && (dim.is_empty() || dim.len() > 60 || dim.contains(['}', '$', '#'])) {
            return None;
        }
        let spec = kw.map(|k| format!("{k} {dim}"));
        self.reset_to(pos + lead + after + stop, st);
        let math = entry.arg_mode(0).unwrap_or(ctx.math());
        let actx = Ctx::mode(math, ctx.lenient());
        let body = if is_bgroup {
            let open = self.bump();
            let start = open.start;
            self.table.push_scope();
            let mut nodes = Vec::new();
            let stop = self.parse_seq(actx.with(Ctx::EGROUP), &mut nodes);
            self.table.pop_scope();
            let end = if stop == Stop::Egroup {
                let t = self.bump();
                t.start + 7
            } else {
                self.raw_pos().0 as u32
            };
            Arg {
                shape: ArgShape::Brace,
                value: ArgValue::Nodes(nodes),
                math,
                span: Some(self.sp(start, end)),
            }
        } else {
            self.parse_mandatory(actx, !entry.transparent, cmd_span)
        };
        let mut args = vec![body];
        if let Some(spec) = spec {
            let sym = self.ast.intern(&spec);
            args.push(Arg {
                shape: ArgShape::Bracket,
                value: ArgValue::Verbatim(sym),
                math: false,
                span: None,
            });
        }
        Some(args)
    }

    /// Greedy arguments of an unknown command (§3.3).
    fn greedy_args(&mut self, ctx: Ctx) -> Vec<Arg> {
        let actx = Ctx::mode(ctx.math(), true);
        let mut args = Vec::new();
        loop {
            let t = self.peek();
            match t.kind {
                TokenKind::BeginGroup => {
                    let span = self.tok_span(&t);
                    args.push(self.parse_mandatory(actx, true, span));
                }
                TokenKind::Text(s) if s.starts_with('[') => {
                    args.push(self.parse_optional('[', ']', ArgShape::Bracket, actx, true));
                }
                _ => break,
            }
        }
        args
    }

    fn parse_mandatory(&mut self, ctx: Ctx, scoped: bool, cmd_span: Span) -> Arg {
        self.skip_spaces();
        let t = self.peek();
        let math = ctx.math();
        if t.kind == TokenKind::BeginGroup {
            let (nodes, span) = self.brace_content(ctx, scoped);
            return Arg {
                shape: ArgShape::Brace,
                value: ArgValue::Nodes(nodes),
                math,
                span: Some(span),
            };
        }
        // a single-item argument is a scope like a braced one (§4.3)
        if scoped {
            self.table.push_scope();
        }
        let single = self.parse_single(ctx);
        if scoped {
            self.table.pop_scope();
        }
        if let Some((nodes, span)) = single {
            return Arg {
                shape: ArgShape::Brace,
                value: ArgValue::Nodes(nodes),
                math,
                span: Some(span),
            };
        }
        let here = self.here();
        // `\def\x{\textbf}`: at the end of a macro body the arguments come from the
        // text after the use, which is TeX's semantics, not an error
        // In a lenient (key, label, name) argument a command alone in its group is
        // passed on, not called (`\setsecheadstyle{\scshape\MakeUppercase}`: the class
        // applies it to the title)
        if !((self.at_template_top() || ctx.lenient() || self.user_args > 0)
            && self.peek().kind == TokenKind::EndGroup)
        {
            self.emit(
                Diagnostic::new(codes::MISSING_ARGUMENT, "missing argument")
                    .with_primary(here, "expected `{..}` or a single token")
                    .with_secondary(cmd_span, "required by this command"),
            );
        }
        Arg {
            shape: ArgShape::Brace,
            value: ArgValue::Nodes(Vec::new()),
            math,
            span: None,
        }
    }

    /// Parses `{..}` (the `{` is next) and returns its content and full span.
    fn brace_content(&mut self, ctx: Ctx, scoped: bool) -> (Vec<NodeId>, Span) {
        let open = self.bump();
        let ospan = self.tok_span(&open);
        if !self.enter(ospan) {
            let end = self.skip_balanced();
            return (Vec::new(), self.sp(open.start, end));
        }
        self.brace_depth += 1;
        if scoped {
            self.table.push_scope();
        }
        let mut body = Vec::new();
        let stop = self.parse_seq(ctx.inner().with(Ctx::BRACE), &mut body);
        if scoped {
            self.table.pop_scope();
        }
        self.brace_depth -= 1;
        self.leave();
        let end = self.close_brace(stop, ospan, &body);
        (body, self.sp(open.start, end))
    }

    /// Parses `{..}` (the `{` is next) as an alignment body: the content is a single
    /// [`NodeKind::Rows`] node (`@alignarg`, e.g. `\\substack`).
    fn brace_rows(&mut self, ctx: Ctx, scoped: bool) -> (Vec<NodeId>, Span) {
        let open = self.bump();
        let ospan = self.tok_span(&open);
        if !self.enter(ospan) {
            let end = self.skip_balanced();
            return (Vec::new(), self.sp(open.start, end));
        }
        self.brace_depth += 1;
        if scoped {
            self.table.push_scope();
        }
        let (rows, stop) = self.parse_rows(ctx.inner());
        if scoped {
            self.table.pop_scope();
        }
        self.brace_depth -= 1;
        self.leave();
        let body = [rows];
        let end = self.close_brace(stop, ospan, &body);
        (body.to_vec(), self.sp(open.start, end))
    }

    /// A single item as an argument (§3.4): one character, or a control sequence together
    /// with its own arguments.
    fn parse_single(&mut self, ctx: Ctx) -> Option<(Vec<NodeId>, Span)> {
        let t = self.peek();
        match t.kind {
            TokenKind::Text(s) => {
                let c = s.chars().next()?;
                let tok = self.split_text(c.len_utf8());
                let span = self.tok_span(&tok);
                let node = if ctx.math() {
                    self.push(
                        NodeKind::MathChar {
                            ch: c,
                            class: AtomClass::of_char(c),
                        },
                        span,
                    )
                } else {
                    let sym = self.ast.intern(&s[..c.len_utf8()]);
                    self.push(NodeKind::Text(sym), span)
                };
                Some((vec![node], span))
            }
            TokenKind::ControlWord(_) | TokenKind::ControlSymbol(_) => {
                let mut tmp = Vec::new();
                let name = match t.kind {
                    TokenKind::ControlWord(n) => n.to_owned(),
                    TokenKind::ControlSymbol(c) => c.to_string(),
                    _ => return None,
                };
                match self.control(&name, t, ctx.inner(), &mut tmp) {
                    Ok(()) => {
                        let span = self.list_span(&tmp, self.tok_span(&t));
                        Some((tmp, span))
                    }
                    Err(_) => None,
                }
            }
            TokenKind::Active => {
                self.bump();
                let span = self.tok_span(&t);
                Some((vec![self.push(NodeKind::Tilde, span)], span))
            }
            TokenKind::Param { hashes, digit } => {
                self.bump();
                let span = self.tok_span(&t);
                let n = self.param_node(hashes, digit, span, ctx);
                Some((vec![n], span))
            }
            _ => None,
        }
    }

    /// `[..]` or another delimited optional argument; absent if `open` is not next.
    fn parse_optional(
        &mut self,
        open: char,
        close: char,
        shape: ArgShape,
        ctx: Ctx,
        scoped: bool,
    ) -> Arg {
        self.skip_comments();
        let math = ctx.math();
        let Some(ospan) = self.eat_char(open) else {
            return Arg {
                shape,
                value: ArgValue::Absent,
                math,
                span: None,
            };
        };
        if !self.enter(ospan) {
            return Arg {
                shape,
                value: ArgValue::Nodes(Vec::new()),
                math,
                span: Some(ospan),
            };
        }
        // state to come back to if the argument turns out to be unclosed
        let (start_pos, start_st) = self.raw_pos();
        let saved = (
            self.diags.len(),
            self.envs.clone(),
            self.pending_end.clone(),
            self.brace_depth,
        );
        if scoped {
            self.table.push_scope();
        }
        let mut body = Vec::new();
        let mut stop = self.parse_seq(
            Ctx {
                close: Some(close),
                ..ctx.inner()
            },
            &mut body,
        );
        if scoped {
            self.table.pop_scope();
        }
        let mut delimited = false;
        if stop != Stop::Close && self.limit.is_none() {
            if let Some(p) = self.raw_close(start_pos, close) {
                // §3.4: an unclosed `[` ends at the first `]` at brace level 0, as TeX
                // scans a delimited argument (`\twocolumn[..\newcommand{\x}[1]..`)
                self.diags.truncate(saved.0);
                self.envs = saved.1;
                self.pending_end = saved.2;
                self.brace_depth = saved.3;
                self.reset_to(start_pos, start_st);
                body.clear();
                self.limit = Some(p);
                if scoped {
                    self.table.push_scope();
                }
                let _ = self.parse_seq(
                    Ctx {
                        close: Some(close),
                        ..ctx.inner()
                    },
                    &mut body,
                );
                if scoped {
                    self.table.pop_scope();
                }
                self.limit = None;
                self.reset_to(p, start_st);
                stop = Stop::Close;
                delimited = true;
                self.emit(
                    Diagnostic::new(
                        codes::UNCLOSED_OPTIONAL,
                        format!("`{open}` is closed by the first `{close}` at brace level 0"),
                    )
                    .with_severity(folio_diag::Severity::Warning)
                    .with_primary(ospan, "an optional argument nested in this one ends it")
                    .with_note("TeX delimits an optional argument at the first `]` outside braces (SPEC §3.4)"),
                );
            }
        }
        self.leave();
        let end = if stop == Stop::Close {
            let _ = delimited;
            let t = self.split_text(close.len_utf8());
            t.end
        } else {
            self.emit(
                Diagnostic::new(codes::UNCLOSED_OPTIONAL, format!("unclosed `{open}`"))
                    .with_primary(ospan, format!("expected a matching `{close}`"))
                    .with_note(
                        "`]` inside an optional argument is only allowed inside braces (SPEC §3.4)",
                    ),
            );
            self.list_span(&body, ospan).end
        };
        Arg {
            shape,
            value: ArgValue::Nodes(body),
            math,
            span: Some(self.sp(ospan.start, end)),
        }
    }

    fn parse_flag(&mut self, c: char, shape: ArgShape) -> Arg {
        self.skip_comments();
        match self.eat_char(c) {
            Some(span) => Arg {
                shape,
                value: ArgValue::Bool(true),
                math: false,
                span: Some(span),
            },
            None => Arg {
                shape,
                value: ArgValue::Bool(false),
                math: false,
                span: None,
            },
        }
    }

    fn parse_embellishments(
        &mut self,
        chars: &[char],
        ctx: Ctx,
        scoped: bool,
        cmd_span: Span,
    ) -> Vec<Arg> {
        let mut found: Vec<Option<Arg>> = vec![None; chars.len()];
        loop {
            let t = self.peek();
            let c = match t.kind {
                TokenKind::Superscript => '^',
                TokenKind::Subscript => '_',
                TokenKind::Text(s) => s.chars().next().unwrap_or('\0'),
                _ => break,
            };
            let Some(i) = chars.iter().position(|&x| x == c) else {
                break;
            };
            if found[i].is_some() {
                break;
            }
            let start = if matches!(t.kind, TokenKind::Text(_)) {
                self.split_text(c.len_utf8()).start
            } else {
                self.bump().start
            };
            let mut a = self.parse_mandatory(ctx, scoped, cmd_span);
            a.shape = ArgShape::Embellishment(c);
            a.span = Some(self.sp(start, a.span.map_or(start + 1, |s| s.end)));
            found[i] = Some(a);
        }
        found
            .into_iter()
            .zip(chars)
            .map(|(a, &c)| {
                a.unwrap_or(Arg {
                    shape: ArgShape::Embellishment(c),
                    value: ArgValue::Absent,
                    math: ctx.math(),
                    span: None,
                })
            })
            .collect()
    }

    fn parse_verbatim_arg(&mut self) -> Arg {
        let (pos, st) = self.raw_pos();
        let pos = self.lexer.skip_blanks_raw(pos);
        let mut r = self.lexer.read_raw_arg(pos, true);
        if !self.doc_begun
            && self
                .src
                .get(pos..r.end)
                .is_some_and(|t| t.contains("\\begin{document}"))
        {
            // a verbatim argument never swallows the document (SPEC §10)
            r.error = Some(crate::lexer::RawError::BadDelimiter);
            r.open = '\0';
        }
        let span = self.sp(pos as u32, r.end as u32);
        match r.error {
            Some(crate::lexer::RawError::BadDelimiter) => {
                let at = self.sp(pos as u32, (pos + 1).min(self.lexer.end()) as u32);
                if self.at_template_top() && r.open == '}' {
                    // at the end of a macro body: the argument follows the use (TeX)
                } else if r.open == '}' || r.open == '\0' {
                    // `{\href }`: the group ends where the argument should be; the `}`
                    // is left for the group (as TeX reports a missing argument there)
                    self.emit(
                        Diagnostic::new(codes::MISSING_ARGUMENT, "missing argument")
                            .with_primary(at, "a verbatim argument is expected here"),
                    );
                } else {
                    self.emit(
                        Diagnostic::new(codes::BAD_VERB_DELIMITER, "invalid verbatim delimiter")
                            .with_primary(at, "expected `{` or a non-letter delimiter"),
                    );
                }
                self.reset_to(pos, st);
                let sym = self.ast.intern("");
                return Arg {
                    shape: ArgShape::Verbatim('|'),
                    value: ArgValue::Verbatim(sym),
                    math: false,
                    span: None,
                };
            }
            Some(crate::lexer::RawError::Unterminated) => {
                self.emit(
                    Diagnostic::new(codes::UNTERMINATED_VERB, "unterminated verbatim argument")
                        .with_primary(
                            self.sp(pos as u32, (pos + r.open.len_utf8()) as u32),
                            format!("no closing `{}`", if r.open == '{' { '}' } else { r.open }),
                        ),
                );
            }
            None => {}
        }
        let body = self.src.get(r.body.0..r.body.1).unwrap_or("");
        let sym = self.ast.intern(body);
        self.reset_to(r.end, st);
        Arg {
            shape: ArgShape::Verbatim(r.open),
            value: ArgValue::Verbatim(sym),
            math: false,
            span: Some(span),
        }
    }

    /// An optional argument that names a command (titlesec's `\titleclass{..}{..}[\subsection]`):
    /// `[\name]` read without lookup, so the named command takes no arguments.
    fn parse_name_opt(&mut self, ctx: Ctx) -> Arg {
        self.skip_comments();
        let Some(ospan) = self.eat_char('[') else {
            return Arg {
                shape: ArgShape::Bracket,
                value: ArgValue::Absent,
                math: ctx.math(),
                span: None,
            };
        };
        self.skip_spaces();
        let n = self.peek();
        let name = match n.kind {
            _ if self.is_document_begin(&n) => None,
            TokenKind::ControlWord(w) => Some(w.to_owned()),
            TokenKind::ControlSymbol(c) => Some(c.to_string()),
            _ => None,
        };
        let mut nodes = Vec::new();
        let mut end = ospan.end;
        if let Some(name) = name {
            self.bump();
            let span = self.tok_span(&n);
            end = span.end;
            nodes.push(self.command_node(&name, Vec::new(), true, false, span));
        }
        self.skip_spaces();
        if let Some(c) = self.eat_char(']') {
            end = c.end;
        }
        Arg {
            shape: ArgShape::Bracket,
            value: ArgValue::Nodes(nodes),
            math: ctx.math(),
            span: Some(self.sp(ospan.start, end)),
        }
    }

    /// An argument that names a command (`\newlength{\x}`): no lookup, no warnings.
    fn parse_name_arg(&mut self, ctx: Ctx) -> Arg {
        self.skip_spaces();
        let t = self.peek();
        let braced = t.kind == TokenKind::BeginGroup;
        let start = t.start;
        if braced {
            self.bump();
            self.skip_spaces();
        }
        let n = self.peek();
        let name = match n.kind {
            _ if self.is_document_begin(&n) => None,
            TokenKind::ControlWord(w) => Some(w.to_owned()),
            TokenKind::ControlSymbol(c) => Some(c.to_string()),
            _ => None,
        };
        let mut nodes = Vec::new();
        if let Some(name) = name {
            self.bump();
            let span = self.tok_span(&n);
            nodes.push(self.command_node(&name, Vec::new(), true, false, span));
        }
        let mut end = n.end;
        if braced {
            self.brace_depth += 1;
            // the rest of a named command is a name too (`\cmd{\label}`, `\cmd{\x*}`):
            // lenient, so a parameter used here makes a user macro's argument lenient
            let stop = self.parse_seq(ctx.inner().with(Ctx::BRACE | Ctx::LENIENT), &mut nodes);
            self.brace_depth -= 1;
            end = self.close_brace(stop, self.sp(start, start + 1), &nodes);
        } else if nodes.is_empty() {
            return self.parse_mandatory(ctx, true, self.sp(start, start));
        }
        Arg {
            shape: ArgShape::Brace,
            value: ArgValue::Nodes(nodes),
            math: ctx.math(),
            span: Some(self.sp(start, end)),
        }
    }

    /// Post-processing after a known command: package loading and "defines" hooks.
    fn after_command(&mut self, entry: &Entry, node: NodeId) {
        let NodeKind::Command(cmd) = self.ast.kind(node) else {
            return;
        };
        let args = cmd.args.clone();
        match entry.kind {
            EntryKind::UsePackage | EntryKind::DocumentClass => {
                let class = entry.kind == EntryKind::DocumentClass;
                let Some(arg) = args.iter().find(|a| a.shape == ArgShape::Brace) else {
                    return;
                };
                let Some(nodes) = arg.nodes() else { return };
                let Some(text) = self.ast.plain_text(nodes) else {
                    return;
                };
                let span = arg.span.unwrap_or_else(|| self.ast.span(node));
                for name in text.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    if !self.table.load_package(name) {
                        self.record_unknown_package(name, span, class);
                    }
                }
            }
            _ => {}
        }
        if let Some(hook) = &entry.defines {
            let Some(arg) = args.get(hook.arg) else {
                return;
            };
            let Some(nodes) = arg.nodes() else { return };
            let name = match nodes.first().map(|&n| self.ast.kind(n)) {
                Some(NodeKind::Command(c)) if nodes.len() == 1 => self.ast.str(c.name).to_owned(),
                _ => match self.ast.plain_text(nodes) {
                    Some(t) => t.trim().to_owned(),
                    None => return,
                },
            };
            if name.is_empty() {
                return;
            }
            let span = arg.span.unwrap_or_else(|| self.ast.span(node));
            let sig = match hook.newcommand_args {
                Some((na, da)) => {
                    let n = args
                        .get(na)
                        .and_then(|a| a.nodes())
                        .and_then(|n| self.ast.plain_text(n))
                        .and_then(|t| t.trim().parse::<usize>().ok())
                        .unwrap_or(0)
                        .min(9);
                    // the default's source text, without its brackets
                    let default = args
                        .get(da)
                        .filter(|a| a.nodes().is_some())
                        .and_then(|a| a.span)
                        .map(|sp| {
                            let r = sp.range();
                            let t = self
                                .src
                                .get(r.start + 1..r.end.saturating_sub(1))
                                .unwrap_or("");
                            crate::signature::Default {
                                text: t.into(),
                                range: (0, t.len() as u32),
                            }
                        });
                    crate::signature::Signature::newcommand(n, default)
                }
                None => hook.sig.clone(),
            };
            let e = Entry::command(sig, crate::sigtable::Origin::User(span));
            if hook.env {
                self.table.define(Ns::Env, &name, Some(Arc::new(e)), true);
            } else {
                let full = format!("{}{name}", hook.prefix);
                self.table
                    .define(Ns::Command, &full, Some(Arc::new(e)), true);
            }
        }
    }

    // ---- environments -----------------------------------------------------------------

    fn parse_environment(&mut self, begin: Token<'s>, ctx: Ctx, out: &mut Vec<NodeId>) {
        let bspan = self.tok_span(&begin);
        let Some((name, name_end)) = self.read_env_name() else {
            self.emit(
                Diagnostic::new(
                    codes::MISSING_ENV_NAME,
                    "`\\begin` without an environment name",
                )
                .with_primary(bspan, "expected `{name}`"),
            );
            out.push(self.command_node("begin", Vec::new(), true, false, bspan));
            return;
        };
        self.parse_environment_named(begin, &name, name_end, ctx, out);
    }

    /// [`Self::parse_environment`] after the name was read (`\begin{name}`, or the
    /// command form `\name` of a definition, which ends at `name_end`).
    fn parse_environment_named(
        &mut self,
        begin: Token<'s>,
        name: &str,
        name_end: u32,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) {
        let begin_span = self.sp(begin.start, name_end);
        let sym = self.ast.intern(name);
        let entry = self.table.environment(name).cloned();
        if entry.is_none() {
            self.record_unknown(Ns::Env, name, begin_span);
        }
        let known = entry.is_some();
        let args = match &entry {
            Some(e) => self.parse_args(e, ctx, begin_span),
            None => self.greedy_args(ctx),
        };
        let args_end = args
            .iter()
            .filter_map(|a| a.span)
            .map(|s| s.end)
            .max()
            .unwrap_or(name_end);
        if let Some(vk) = entry.as_ref().and_then(|e| e.verbatim) {
            self.verbatim_env(name, sym, vk, args, begin_span, known, out);
            return;
        }
        let mode = entry.as_ref().map_or(
            BodyMode {
                inherit: true,
                ..BodyMode::default()
            },
            |e| e.body,
        );
        let math = if mode.inherit { ctx.math() } else { mode.math };
        let lenient = ctx.lenient() || !known || mode.foreign;
        if !self.enter(begin_span) {
            let node = Environment {
                name: sym,
                args,
                body: Vec::new(),
                math,
                known,
                begin_span,
                end_span: None,
                dangling: false,
            };
            out.push(self.push(
                NodeKind::Environment(Box::new(node)),
                self.sp(begin.start, args_end),
            ));
            return;
        }
        self.envs.push(OpenEnv { name: name.into() });
        self.table.push_scope();
        let bctx = Ctx::mode(math, lenient);
        let mut body = Vec::new();
        if mode.foreign {
            self.table.enter_body(name);
        }
        self.foreign += u32::from(mode.foreign);
        let stop = if mode.align {
            let (rows, stop) = self.parse_rows(bctx);
            body.push(rows);
            stop
        } else {
            self.parse_seq(bctx, &mut body)
        };
        self.foreign -= u32::from(mode.foreign);
        self.table.pop_scope();
        self.envs.pop();
        self.leave();
        let (end_span, dangling) = self.finish_container(name, begin_span, stop, math, mode.align);
        let end = end_span.map_or_else(
            || self.list_span(&body, begin_span).end.max(args_end),
            |s| s.end,
        );
        let node = Environment {
            name: sym,
            args,
            body,
            math,
            known,
            begin_span,
            end_span,
            dangling,
        };
        out.push(self.push(
            NodeKind::Environment(Box::new(node)),
            self.sp(begin.start, end),
        ));
    }

    /// Decides how an environment (or display math) ended. Returns its end span (if it was
    /// properly closed) and whether it is left dangling in a macro body.
    fn finish_container(
        &mut self,
        name: &str,
        begin_span: Span,
        stop: Stop,
        math: bool,
        align: bool,
    ) -> (Option<Span>, bool) {
        match stop {
            Stop::End => {
                let Some(pe) = self.pending_end.take() else {
                    return (None, false);
                };
                if &*pe.name == name {
                    return (Some(pe.span), false);
                }
                if self.envs.iter().any(|e| e.name == pe.name) {
                    self.emit(
                        Diagnostic::new(
                            codes::UNCLOSED_ENVIRONMENT,
                            format!("environment `{name}` is not closed"),
                        )
                        .with_primary(begin_span, "opened here")
                        .with_secondary(pe.span, "an enclosing environment ends here")
                        .with_suggestion(
                            "close it first",
                            Span::empty(self.file, pe.span.start),
                            format!("\\end{{{name}}}"),
                        ),
                    );
                    self.pending_end = Some(pe);
                    return (None, false);
                }
                let ename = pe.name.clone();
                self.emit(
                    Diagnostic::new(
                        codes::MISMATCHED_END,
                        format!("`\\end{{{ename}}}` does not match `\\begin{{{name}}}`"),
                    )
                    .with_primary(pe.span, format!("expected `\\end{{{name}}}`"))
                    .with_secondary(begin_span, "environment opened here")
                    .with_suggestion(
                        "close the open environment",
                        pe.span,
                        format!("\\end{{{name}}}"),
                    ),
                );
                (Some(pe.span), false)
            }
            Stop::Brace if self.at_template_top() => {
                if let Some(f) = self.template.last_mut() {
                    f.dangling.push(OpenInfo {
                        name: name.into(),
                        math,
                        align,
                    });
                }
                (None, true)
            }
            _ => {
                let at = if stop == Stop::Eof {
                    Span::empty(self.file, self.lexer.end() as u32)
                } else {
                    self.here()
                };
                let closer = if name == "\\[" {
                    "\\]".to_owned()
                } else {
                    format!("\\end{{{name}}}")
                };
                self.emit(
                    Diagnostic::new(
                        codes::UNCLOSED_ENVIRONMENT,
                        format!(
                            "`{}` is never closed",
                            if name == "\\[" {
                                "\\[".to_owned()
                            } else {
                                format!("\\begin{{{name}}}")
                            }
                        ),
                    )
                    .with_primary(begin_span, "opened here")
                    .with_suggestion("close it", at, closer),
                );
                (None, false)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn verbatim_env(
        &mut self,
        name: &str,
        sym: crate::ast::Sym,
        kind: VerbatimKind,
        args: Vec<Arg>,
        begin_span: Span,
        known: bool,
        out: &mut Vec<NodeId>,
    ) {
        let (pos, st) = self.raw_pos();
        let (body_end, end_span, resume) = if let Some((a, b)) = if kind == VerbatimKind::Opaque {
            self.lexer.find_nested_end(pos, name)
        } else {
            self.lexer.find_verbatim_end(pos, name)
        } {
            (a, Some(self.sp(a as u32, b as u32)), b)
        } else {
            self.emit(
                Diagnostic::new(
                    codes::UNTERMINATED_VERBATIM_ENV,
                    format!("verbatim environment `{name}` is never closed"),
                )
                .with_primary(
                    begin_span,
                    format!("expected `\\end{{{name}}}` later in the file"),
                ),
            );
            // it ends where the preamble or the document ends (SPEC §10)
            let stop = if self.doc_begun {
                "\\end{document}"
            } else {
                "\\begin{document}"
            };
            let end = self
                .src
                .get(pos..self.lexer.end())
                .and_then(|t| t.find(stop))
                .map_or(self.lexer.end(), |i| pos + i);
            (end, None, end)
        };
        let text = self.src.get(pos..body_end).unwrap_or("");
        let tsym = self.ast.intern(text);
        let tnode = self.push(
            NodeKind::VerbatimText(tsym),
            self.sp(pos as u32, body_end as u32),
        );
        let mut body = vec![tnode];
        if kind == VerbatimKind::Echo {
            // the body is written to a file that the end code reads back with `\input`
            // (D-082): it is parsed as material too, in a contained region
            self.reset_to(pos, st);
            let envs = std::mem::take(&mut self.envs);
            let braces = std::mem::replace(&mut self.brace_depth, 0);
            let pending = self.pending_end.take();
            self.push_fence(body_end, self.seq_depth + 1);
            self.table.push_scope();
            let mut parsed = Vec::new();
            loop {
                match self.parse_seq(Ctx::text(), &mut parsed) {
                    Stop::Eof => break,
                    _ => {
                        if !self.drop_pending_end() {
                            self.bump();
                        }
                    }
                }
            }
            self.table.pop_scope();
            self.pop_fence();
            self.envs = envs;
            self.brace_depth = braces;
            self.pending_end = pending;
            let span = self.sp(pos as u32, body_end as u32);
            body.push(self.push(NodeKind::Group(parsed), span));
        }
        self.reset_to(resume, st);
        let node = Environment {
            name: sym,
            args,
            body,
            math: false,
            known,
            begin_span,
            end_span,
            dangling: false,
        };
        out.push(self.push(
            NodeKind::Environment(Box::new(node)),
            self.sp(begin_span.start, resume as u32),
        ));
    }

    /// Parses an alignment body into a [`NodeKind::Rows`] node.
    fn parse_rows(&mut self, ctx: Ctx) -> (NodeId, Stop) {
        let start = self.here();
        let mut rows = Vec::new();
        loop {
            let mut cells = Vec::new();
            let row_start = self.here();
            loop {
                let cell_start = self.here();
                self.table.push_scope();
                let mut items = Vec::new();
                let stop = self.parse_seq(ctx.inner().with(Ctx::ALIGN), &mut items);
                self.table.pop_scope();
                let cspan = self.list_span(&items, cell_start);
                cells.push(self.push(NodeKind::Cell(items), cspan));
                match stop {
                    Stop::Align => {
                        self.bump();
                    }
                    Stop::RowEnd => {
                        let t = self.bump();
                        let span = self.tok_span(&t);
                        let name = match t.kind {
                            TokenKind::ControlWord(n) => n.to_owned(),
                            TokenKind::ControlSymbol(c) => c.to_string(),
                            _ => "\\".to_owned(),
                        };
                        let end = match self.table.command(&name).cloned() {
                            Some(e) => self.normal_command(&name, span, &e, ctx.inner()),
                            None => self.command_node(&name, Vec::new(), true, false, span),
                        };
                        let rspan = row_start.to(self.ast.span(end));
                        rows.push(self.push(
                            NodeKind::Row(Box::new(Row {
                                cells,
                                end: Some(end),
                            })),
                            rspan,
                        ));
                        break;
                    }
                    other => {
                        let rspan = self.list_span(&cells, row_start);
                        rows.push(
                            self.push(NodeKind::Row(Box::new(Row { cells, end: None })), rspan),
                        );
                        let span = self.list_span(&rows, start);
                        return (self.push(NodeKind::Rows(rows), span), other);
                    }
                }
            }
        }
    }

    // ---- math -------------------------------------------------------------------------

    fn parse_dollar_math(&mut self, _ctx: Ctx, out: &mut Vec<NodeId>) {
        let open = self.bump();
        let display = self.peek().kind == TokenKind::MathShift;
        let mut ospan = self.tok_span(&open);
        if display {
            let second = self.bump();
            ospan = self.sp(open.start, second.end);
            if !self.in_template() {
                self.emit(
                    Diagnostic::new(codes::DOUBLE_DOLLAR, "`$$` display math is deprecated")
                        .with_primary(ospan, "treated as `\\[` (D-006)")
                        .with_suggestion("use `\\[ .. \\]`", ospan, "\\["),
                );
            }
        }
        let delim = if display {
            MathDelim::DoubleDollar
        } else {
            MathDelim::Dollar
        };
        if !self.enter(ospan) {
            let sym = self.ast.intern("$");
            out.push(self.push(NodeKind::Text(sym), ospan));
            return;
        }
        self.table.push_scope();
        let mut f = Ctx::MATH | Ctx::DOLLAR;
        if !display {
            f |= Ctx::PAR;
        }
        let mut body = Vec::new();
        let stop = self.parse_seq(
            Ctx {
                flags: f,
                close: None,
            },
            &mut body,
        );
        self.table.pop_scope();
        self.leave();
        let end = if stop == Stop::Dollar {
            let c = self.bump();
            if display {
                if self.peek().kind == TokenKind::MathShift {
                    self.bump().end
                } else {
                    self.emit(
                        Diagnostic::new(codes::UNCLOSED_MATH, "`$$` closed by a single `$`")
                            .with_primary(self.tok_span(&c), "expected `$$`")
                            .with_secondary(ospan, "display math opened here"),
                    );
                    c.end
                }
            } else {
                c.end
            }
        } else {
            let mut d = Diagnostic::new(codes::UNCLOSED_MATH, "unclosed math")
                .with_primary(ospan, "math opened here is never closed");
            if stop == Stop::Par {
                d = d.with_note("inline math ends at the end of the paragraph");
            }
            let at = self.list_span(&body, ospan).end;
            d = d.with_suggestion(
                "close it",
                Span::empty(self.file, at),
                if display { "$$" } else { "$" },
            );
            self.emit(d);
            at
        };
        let node = Math {
            delim,
            body,
            dangling: false,
        };
        out.push(self.push(NodeKind::Math(Box::new(node)), self.sp(open.start, end)));
    }

    fn parse_math(&mut self, delim: MathDelim, ospan: Span, _ctx: Ctx, out: &mut Vec<NodeId>) {
        if !self.enter(ospan) {
            let sym = self.ast.intern(if delim == MathDelim::Bracket {
                "\\["
            } else {
                "\\("
            });
            out.push(self.push(NodeKind::Text(sym), ospan));
            return;
        }
        let (name, f) = match delim {
            MathDelim::Paren => ("\\(", Ctx::MATH | Ctx::PAREN_MATH | Ctx::PAR),
            _ => ("\\[", Ctx::MATH | Ctx::BRACKET_MATH),
        };
        self.envs.push(OpenEnv { name: name.into() });
        self.table.push_scope();
        let mut body = Vec::new();
        let stop = self.parse_seq(
            Ctx {
                flags: f,
                close: None,
            },
            &mut body,
        );
        self.table.pop_scope();
        self.envs.pop();
        self.leave();
        let mut dangling = false;
        if stop == Stop::End {
            let outer = self
                .pending_end
                .as_ref()
                .is_some_and(|pe| self.envs.iter().any(|e| e.name == pe.name));
            if !outer {
                self.drop_pending_end();
            }
        }
        let end = match (delim, stop) {
            (MathDelim::Paren, Stop::ParenMath) | (MathDelim::Bracket, Stop::BracketMath) => {
                self.bump().end
            }
            (MathDelim::Bracket, Stop::Brace) if self.at_template_top() => {
                if let Some(f) = self.template.last_mut() {
                    f.dangling.push(OpenInfo {
                        name: "\\[".into(),
                        math: true,
                        align: false,
                    });
                }
                dangling = true;
                self.list_span(&body, ospan).end
            }
            _ => {
                let close = if delim == MathDelim::Paren {
                    "\\)"
                } else {
                    "\\]"
                };
                let at = self.list_span(&body, ospan).end;
                self.emit(
                    Diagnostic::new(codes::UNCLOSED_MATH, "unclosed math")
                        .with_primary(ospan, "math opened here is never closed")
                        .with_suggestion("close it", Span::empty(self.file, at), close),
                );
                at
            }
        };
        let node = Math {
            delim,
            body,
            dangling,
        };
        out.push(self.push(NodeKind::Math(Box::new(node)), self.sp(ospan.start, end)));
    }

    fn attachable(&self, id: NodeId) -> bool {
        !matches!(
            self.ast.kind(id),
            NodeKind::Space | NodeKind::ParBreak | NodeKind::Comment(_) | NodeKind::Closer(_)
        )
    }

    fn parse_script(&mut self, sup: bool, span: Span, ctx: Ctx, out: &mut Vec<NodeId>) {
        while matches!(self.peek().kind, TokenKind::Space | TokenKind::Comment(_)) {
            self.bump();
        }
        let sctx = Ctx::mode(true, ctx.lenient());
        let (operand, end) = if self.peek().kind == TokenKind::BeginGroup {
            let (nodes, s) = self.brace_content(sctx, true);
            (nodes, s.end)
        } else if let Some((nodes, s)) = {
            self.table.push_scope();
            let single = self.parse_single(sctx);
            self.table.pop_scope();
            single
        } {
            (nodes, s.end)
        } else {
            self.emit(
                Diagnostic::new(
                    codes::MISSING_ARGUMENT,
                    if sup {
                        "missing superscript"
                    } else {
                        "missing subscript"
                    },
                )
                .with_primary(span, "expected `{..}` or a single token"),
            );
            (Vec::new(), span.end)
        };
        self.attach_script(sup, Some(operand), 0, span, end, out);
    }

    fn add_prime(&mut self, span: Span, out: &mut Vec<NodeId>) {
        self.attach_script(true, None, 1, span, span.end, out);
    }

    /// Attaches a superscript/subscript (or a prime when `operand` is `None`) to the last
    /// node of `out`.
    fn attach_script(
        &mut self,
        sup: bool,
        operand: Option<Vec<NodeId>>,
        primes: u8,
        span: Span,
        end: u32,
        out: &mut Vec<NodeId>,
    ) {
        if let Some(&last) = out.last() {
            if let NodeKind::Scripts(s) = self.ast.kind(last) {
                let free = match &operand {
                    None => s.sup.is_none(),
                    Some(_) if sup => s.sup.is_none(),
                    Some(_) => s.sub.is_none(),
                };
                if free {
                    let node = self.ast.node_mut(last);
                    node.span.end = node.span.end.max(end);
                    if let NodeKind::Scripts(s) = &mut node.kind {
                        match operand {
                            None => s.primes = s.primes.saturating_add(primes),
                            Some(o) if sup => s.sup = Some(o),
                            Some(o) => s.sub = Some(o),
                        }
                    }
                    return;
                }
                self.emit(
                    Diagnostic::new(
                        codes::DOUBLE_SCRIPT,
                        if sup {
                            "double superscript"
                        } else {
                            "double subscript"
                        },
                    )
                    .with_primary(span, "this base already has one")
                    .with_note("use braces, e.g. `{x^a}^b`"),
                );
            } else if self.attachable(last) {
                out.pop();
                let base_span = self.ast.span(last);
                let s = Self::scripts(Some(last), sup, operand, primes);
                out.push(self.push(
                    NodeKind::Scripts(Box::new(s)),
                    self.sp(base_span.start, end),
                ));
                return;
            }
        }
        let s = Self::scripts(None, sup, operand, primes);
        out.push(self.push(NodeKind::Scripts(Box::new(s)), self.sp(span.start, end)));
    }

    fn scripts(
        base: Option<NodeId>,
        sup: bool,
        operand: Option<Vec<NodeId>>,
        primes: u8,
    ) -> Scripts {
        let mut s = Scripts {
            base,
            sup: None,
            sub: None,
            primes: 0,
            limits: None,
        };
        match operand {
            None => s.primes = primes,
            Some(o) if sup => s.sup = Some(o),
            Some(o) => s.sub = Some(o),
        }
        s
    }

    fn apply_limits(&mut self, limits: bool, span: Span, name: &str, out: &mut Vec<NodeId>) {
        if let Some(&last) = out.last() {
            if let NodeKind::Scripts(_) = self.ast.kind(last) {
                let node = self.ast.node_mut(last);
                node.span.end = node.span.end.max(span.end);
                if let NodeKind::Scripts(s) = &mut node.kind {
                    s.limits = Some(limits);
                }
                return;
            }
            if self.attachable(last) {
                out.pop();
                let base_span = self.ast.span(last);
                let s = Scripts {
                    base: Some(last),
                    sup: None,
                    sub: None,
                    primes: 0,
                    limits: Some(limits),
                };
                out.push(self.push(NodeKind::Scripts(Box::new(s)), base_span.to(span)));
                return;
            }
        }
        out.push(self.command_node(name, Vec::new(), true, false, span));
    }

    fn read_delim(&mut self, after: Span) -> Delim {
        self.skip_spaces();
        let t = self.peek();
        match t.kind {
            TokenKind::Text(s) => {
                let c = s.chars().next().unwrap_or('.');
                let tok = self.split_text(c.len_utf8());
                let sym = self.ast.intern(&s[..c.len_utf8()]);
                Delim {
                    text: sym,
                    span: self.tok_span(&tok),
                }
            }
            TokenKind::ControlWord(_) | TokenKind::ControlSymbol(_) => {
                self.bump();
                let text = self
                    .src
                    .get(t.start as usize..t.end as usize)
                    .unwrap_or("\\relax");
                let text = text.trim_end().to_owned();
                let sym = self.ast.intern(&text);
                Delim {
                    text: sym,
                    span: self.tok_span(&t),
                }
            }
            _ => {
                self.emit(
                    Diagnostic::new(codes::MISSING_DELIMITER, "missing delimiter")
                        .with_primary(after, "expected a delimiter such as `(`, `.` or `\\langle`"),
                );
                let sym = self.ast.intern(".");
                Delim {
                    text: sym,
                    span: Span::empty(self.file, after.end),
                }
            }
        }
    }

    fn parse_left_right(&mut self, lspan: Span, ctx: Ctx, out: &mut Vec<NodeId>) {
        let left = self.read_delim(lspan);
        if !self.enter(lspan) {
            out.push(self.command_node("left", Vec::new(), true, false, lspan));
            return;
        }
        self.table.push_scope();
        let mut segments = Vec::new();
        let mut middles = Vec::new();
        let mut right = None;
        // math terminators of the enclosing formula still end the segment (recovery)
        let keep = Ctx::DOLLAR | Ctx::BRACKET_MATH | Ctx::PAREN_MATH | Ctx::PAR | Ctx::LENIENT;
        let sctx = Ctx {
            flags: (ctx.flags & keep) | Ctx::MATH | Ctx::RIGHT,
            close: None,
        };
        loop {
            let mut seg = Vec::new();
            let stop = self.parse_seq(sctx, &mut seg);
            segments.push(seg);
            match stop {
                Stop::Middle => {
                    let t = self.bump();
                    let s = self.tok_span(&t);
                    middles.push(self.read_delim(s));
                }
                Stop::Right => {
                    let t = self.bump();
                    let s = self.tok_span(&t);
                    right = Some(self.read_delim(s));
                    break;
                }
                _ => {
                    let here = self.here();
                    self.emit(
                        Diagnostic::new(codes::UNBALANCED_LEFT_RIGHT, "`\\left` without `\\right`")
                            .with_primary(lspan, "this `\\left` is never closed")
                            .with_suggestion("close it", here, "\\right."),
                    );
                    break;
                }
            }
        }
        self.table.pop_scope();
        self.leave();
        let end = right.as_ref().map_or_else(
            || {
                segments
                    .last()
                    .map_or(left.span.end, |s| self.list_span(s, left.span).end)
            },
            |d| d.span.end,
        );
        let node = LeftRight {
            left,
            middles,
            right,
            segments,
        };
        out.push(self.push(
            NodeKind::LeftRight(Box::new(node)),
            self.sp(lspan.start, end),
        ));
    }
}

/// The byte offset in `text` of the parameter delimiter `delim` (a control word `\\x`,
/// a control symbol, or characters) at brace depth 0, skipping comments and escaped
/// characters (SPEC §4.1). `None` if it does not occur before an unmatched `}`.
pub(crate) fn find_delimiter(text: &str, delim: &str) -> Option<usize> {
    let b = text.as_bytes();
    let d = delim.as_bytes();
    let cs_word = d.len() > 1 && d[0] == b'\\' && (d[1].is_ascii_alphabetic() || d[1] == b'@');
    let letter = |c: u8| c.is_ascii_alphabetic() || (c == b'@' && delim.contains('@'));
    let mut depth = 0u32;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            b'\\' => {
                let mut j = i + 1;
                if j < b.len() && letter(b[j]) {
                    while j < b.len() && letter(b[j]) {
                        j += 1;
                    }
                } else {
                    j = (j + 1).min(b.len());
                    while j < b.len() && !text.is_char_boundary(j) {
                        j += 1;
                    }
                }
                // never across the document's synchronisation points (SPEC §10)
                if matches!(&b[i..j], b"\\begin" | b"\\end") && b[j..].starts_with(b"{document}") {
                    return None;
                }
                if depth == 0 && &b[i..j] == d {
                    return Some(i);
                }
                if depth == 0 && !cs_word && b[i..].starts_with(d) {
                    return Some(i);
                }
                i = j;
                continue;
            }
            _ => {}
        }
        if depth == 0 && !cs_word && !d.is_empty() && b[i..].starts_with(d) {
            return Some(i);
        }
        if depth == 0 && d == b" " && b[i].is_ascii_whitespace() {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// amsmath's display environments, which `\csname X\endcsname` may name before the
/// package is loaded (§4.4).
const AMS_ENVIRONMENTS: &[&str] = &[
    "equation", "multline", "gather", "align", "alignat", "flalign", "split", "aligned",
    "gathered", "cases",
];

#[cfg(test)]
mod tests {
    use super::edit_distance;

    #[test]
    fn edit_distance_works() {
        assert_eq!(edit_distance("section", "sectoin", 2), 2);
        assert_eq!(edit_distance("sectio", "section", 2), 1);
        assert_eq!(edit_distance("a", "abcdef", 2), 3);
        assert_eq!(edit_distance("abcdef", "uvwxyz", 2), 3);
        assert_eq!(edit_distance("", "ab", 2), 2);
        let long = "x".repeat(60);
        assert_eq!(edit_distance(&long, &format!("{long}y"), 2), 1);
    }
}
