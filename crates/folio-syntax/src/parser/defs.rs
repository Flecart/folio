//! Definition forms (SPEC §4.1), conditionals (§4.4) and macro-body ("template") parsing.

use super::{Ctx, OpenEnv, OpenInfo, Parser, Stop, TemplateFrame};
use crate::ast::{ArgValue, Conditional, Definition, LetDef, LetTarget, NodeId, NodeKind};
use crate::lexer::{LexState, Lexer, TokenKind};
use crate::signature::{Default as SigDefault, Signature};
use crate::sigtable::{
    BodyMode, CondKind, DefForm, Entry, EntryKind, Existence, Ns, Origin, Unsupported,
};
use folio_diag::{codes, Diagnostic, Span};
use std::sync::Arc;

/// Which kind of body a template is.
enum TemplateKind<'a> {
    /// A command body, parsed in text (or math) mode.
    Command { math: bool },
    /// Environment begin code.
    EnvBegin,
    /// Environment end code: the begin code left `chain` open (outermost first).
    EnvEnd { chain: &'a [OpenInfo] },
}

/// A parsed macro body.
pub(crate) struct Template {
    pub nodes: Vec<NodeId>,
    pub param_modes: [u8; 9],
    pub end: u32,
    pub dangling: Vec<OpenInfo>,
    pub closers: Vec<Box<str>>,
}

impl Parser<'_> {
    /// The template's top level calls `\verbatim` (or fancyvrb's `\Verbatim`).
    fn calls_verbatim(&self, nodes: &[NodeId]) -> bool {
        nodes.iter().any(|&id| match self.ast.kind(id) {
            crate::ast::NodeKind::Command(c) => {
                matches!(
                    self.ast.str(c.name),
                    "verbatim" | "Verbatim" | "VerbatimEnvironment"
                )
            }
            _ => false,
        })
    }

    /// `true` if `nodes` (not looking inside groups) call one of `names`.
    fn calls(&self, nodes: &[NodeId], names: &[&str]) -> bool {
        nodes.iter().any(|&id| match self.ast.kind(id) {
            crate::ast::NodeKind::Command(c) => names.contains(&self.ast.str(c.name)),
            _ => false,
        })
    }

    fn invalid_def(&mut self, span: Span, msg: &str) {
        self.emit(
            Diagnostic::new(codes::INVALID_DEFINITION, msg.to_owned()).with_primary(span, ""),
        );
    }

    /// The defined command name: `\x` or `{\x}`.
    fn parse_def_name(&mut self) -> Option<(String, Span)> {
        self.skip_spaces();
        let t = self.peek();
        let braced = t.kind == TokenKind::BeginGroup;
        if braced {
            self.bump();
            self.skip_spaces();
        }
        let n = self.peek();
        let name = match n.kind {
            _ if self.is_document_begin(&n) => {
                self.invalid_def(self.tok_span(&n), "expected a command name");
                return None;
            }
            TokenKind::ControlWord(w) => w.to_owned(),
            TokenKind::ControlSymbol(c) => c.to_string(),
            _ => {
                if braced {
                    // skip to the closing brace
                    self.brace_depth += 1;
                    let mut junk = Vec::new();
                    let stop =
                        self.parse_seq(Ctx::text().with(Ctx::BRACE).with(Ctx::LENIENT), &mut junk);
                    self.brace_depth -= 1;
                    if stop == Stop::Brace {
                        self.bump();
                    }
                }
                return None;
            }
        };
        self.bump();
        let span = self.tok_span(&n);
        if braced {
            self.skip_spaces();
            if self.peek().kind == TokenKind::EndGroup {
                self.bump();
            } else {
                self.emit(
                    Diagnostic::new(
                        codes::INVALID_DEFINITION,
                        "expected `}` after the command name",
                    )
                    .with_primary(span, "only one command name is allowed here"),
                );
                self.brace_depth += 1;
                let mut junk = Vec::new();
                let stop =
                    self.parse_seq(Ctx::text().with(Ctx::BRACE).with(Ctx::LENIENT), &mut junk);
                self.brace_depth -= 1;
                if stop == Stop::Brace {
                    self.bump();
                }
            }
        }
        Some((name, span))
    }

    /// A raw braced argument (environment name, xparse signature): `(text, body_start, end)`.
    fn raw_braced(&mut self) -> Option<(String, usize, u32)> {
        self.skip_spaces();
        if self.peek().kind != TokenKind::BeginGroup {
            return None;
        }
        let (pos, st) = self.raw_pos();
        let r = self.lexer.read_raw_arg(pos, true);
        let text = self.src.get(r.body.0..r.body.1).unwrap_or("").to_owned();
        if !self.doc_begun && text.contains("\\begin{document}") {
            // never swallow the document (SPEC §10): the `{` is parsed as a group
            self.reset_to(pos, st);
            return None;
        }
        self.reset_to(r.end, st);
        if r.error.is_some() {
            return None;
        }
        Some((text, r.body.0, r.end as u32))
    }

    /// `[n]` of `\newcommand`.
    fn parse_nargs(&mut self, span: Span) -> Option<u8> {
        self.skip_comments();
        let o = self.eat_char('[')?;
        self.skip_spaces();
        let t = self.peek();
        let mut n = None;
        if let TokenKind::Text(s) = t.kind {
            let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                self.split_text(digits.len());
                n = digits.parse::<u8>().ok();
            }
        }
        self.skip_spaces();
        if self.eat_char(']').is_none() {
            self.invalid_def(o, "expected `[n]` with a number of arguments 0..9");
            // recover: skip to `]`
            let mut junk = Vec::new();
            let stop = self.parse_seq(
                Ctx {
                    flags: Ctx::LENIENT,
                    close: Some(']'),
                },
                &mut junk,
            );
            if stop == Stop::Close {
                self.split_text(1);
            }
            return Some(0);
        }
        match n {
            Some(v) if v <= 9 => Some(v),
            _ => {
                self.invalid_def(span, "a macro can have at most 9 arguments");
                Some(9)
            }
        }
    }

    /// `[default]` (parsed as ordinary content). Returns the nodes and the raw text.
    fn parse_default(&mut self) -> Option<(Vec<NodeId>, SigDefault)> {
        self.skip_comments();
        let t = self.peek();
        if !matches!(t.kind, TokenKind::Text(s) if s.starts_with('[')) {
            return None;
        }
        let a = self.parse_optional('[', ']', crate::ast::ArgShape::Bracket, Ctx::text(), true);
        let span = a.span?;
        let inner = Span::new(
            self.file,
            span.start + 1,
            span.end.saturating_sub(1).max(span.start + 1),
        );
        let text = self.src.get(inner.range()).unwrap_or("");
        let nodes = match a.value {
            ArgValue::Nodes(n) => n,
            _ => Vec::new(),
        };
        Some((
            nodes,
            SigDefault {
                text: text.into(),
                range: (inner.start, inner.end),
            },
        ))
    }

    /// Parses a macro body (`{..}` or a single item) in template mode.
    fn parse_template(&mut self, nparams: u8, kind: &TemplateKind<'_>, cmd_span: Span) -> Template {
        self.skip_spaces();
        let math = matches!(kind, TemplateKind::Command { math: true });
        let ctx = Ctx::mode(math, false);
        if self.peek().kind != TokenKind::BeginGroup {
            // at the end of an enclosing macro body the body follows the use (TeX)
            let deferred = self.at_template_top() && self.peek().kind == TokenKind::EndGroup;
            // single-item body (`\newcommand\x y`)
            self.template.push(TemplateFrame {
                env_base: self.envs.len(),
                brace_base: self.brace_depth,
                nparams,
                param_modes: [0; 9],
                dangling: Vec::new(),
                closers: Vec::new(),
            });
            let single = self.parse_single(ctx);
            let frame = self.template.pop();
            let (nodes, end) = if let Some((n, s)) = single {
                (n, s.end)
            } else {
                if !deferred {
                    self.emit(
                        Diagnostic::new(codes::MISSING_ARGUMENT, "missing macro body")
                            .with_primary(cmd_span, "expected `{..}`"),
                    );
                }
                (Vec::new(), cmd_span.end)
            };
            let frame = frame.unwrap_or(TemplateFrame {
                env_base: 0,
                brace_base: 0,
                nparams,
                param_modes: [0; 9],
                dangling: Vec::new(),
                closers: Vec::new(),
            });
            return Template {
                nodes,
                end,
                param_modes: frame.param_modes,
                dangling: frame.dangling,
                closers: frame.closers,
            };
        }
        let open = self.bump();
        let ospan = self.tok_span(&open);
        if !self.enter(ospan) {
            let end = self.skip_balanced();
            return Template {
                nodes: Vec::new(),
                end,
                param_modes: [0; 9],
                dangling: Vec::new(),
                closers: Vec::new(),
            };
        }
        self.brace_depth += 1;
        self.table.push_scope();
        self.template.push(TemplateFrame {
            env_base: self.envs.len(),
            brace_base: self.brace_depth,
            nparams,
            param_modes: [0; 9],
            dangling: Vec::new(),
            closers: Vec::new(),
        });
        let mut nodes = Vec::new();
        let stop = match *kind {
            TemplateKind::EnvEnd { chain } if !chain.is_empty() => {
                self.parse_end_code(chain, &mut nodes)
            }
            _ => self.parse_seq(ctx.with(Ctx::BRACE), &mut nodes),
        };
        let mut stop = stop;
        while stop == Stop::End && self.drop_pending_end() {
            stop = self.parse_seq(ctx.with(Ctx::BRACE), &mut nodes);
        }
        let frame = self.template.pop();
        self.table.pop_scope();
        self.brace_depth -= 1;
        self.leave();
        let end = self.close_brace(stop, ospan, &nodes);
        let mut frame = frame.unwrap_or(TemplateFrame {
            env_base: 0,
            brace_base: 0,
            nparams,
            param_modes: [0; 9],
            dangling: Vec::new(),
            closers: Vec::new(),
        });
        frame.dangling.reverse();
        Template {
            nodes,
            end,
            param_modes: frame.param_modes,
            dangling: frame.dangling,
            closers: frame.closers,
        }
    }

    /// End code of an environment whose begin code left `chain` open: each segment is
    /// parsed in the mode of the innermost container still open, up to its closer.
    fn parse_end_code(&mut self, chain: &[OpenInfo], out: &mut Vec<NodeId>) -> Stop {
        let base = self.envs.len();
        for c in chain {
            self.envs.push(OpenEnv {
                name: c.name.clone(),
            });
        }
        let mut stop = Stop::Brace;
        for c in chain.iter().rev() {
            let mut ctx = Ctx::mode(c.math, false).with(Ctx::BRACE);
            if &*c.name == "\\[" {
                ctx = ctx.with(Ctx::BRACKET_MATH);
            }
            // `\end{..}` for the current virtual container must reach this loop
            let current = self.envs.len().saturating_sub(1);
            if let Some(f) = self.template.last_mut() {
                f.env_base = current;
            }
            let s = if c.align {
                let (rows, s) = self.parse_rows(ctx);
                out.push(rows);
                s
            } else {
                self.parse_seq(ctx, out)
            };
            stop = s;
            let closer_span;
            match s {
                Stop::End => {
                    let Some(pe) = self.pending_end.take() else {
                        break;
                    };
                    closer_span = pe.span;
                    if pe.name != c.name {
                        self.emit(
                            Diagnostic::new(
                                codes::ENV_TEMPLATE_MISMATCH,
                                format!("end code closes `{}` but `{}` is open", pe.name, c.name),
                            )
                            .with_primary(pe.span, format!("expected `\\end{{{}}}`", c.name)),
                        );
                    }
                }
                Stop::BracketMath => {
                    let t = self.bump();
                    closer_span = self.tok_span(&t);
                }
                _ => break,
            }
            let sym = self.ast.intern(&c.name);
            out.push(self.push(NodeKind::Closer(sym), closer_span));
            if let Some(f) = self.template.last_mut() {
                f.closers.push(c.name.clone());
            }
            self.envs.pop();
            stop = Stop::Brace;
        }
        if stop == Stop::Brace && self.envs.len() == base {
            if let Some(f) = self.template.last_mut() {
                f.env_base = base;
            }
            stop = self.parse_seq(Ctx::text().with(Ctx::BRACE), out);
        }
        self.envs.truncate(base);
        stop
    }

    /// Parses the math-mode version of a command body that was just parsed in text mode
    /// (§4.2): rewinds to `start`, parses silently, and restores the position after.
    fn reparse_math_body(
        &mut self,
        start: (usize, LexState),
        nparams: u8,
        span: Span,
    ) -> (Vec<NodeId>, [u8; 9]) {
        let after = self.raw_pos();
        let saved_unsup = self.ast.stats.unsupported.len();
        self.reset_raw(start);
        self.silent += 1;
        let t = self.parse_template(nparams, &TemplateKind::Command { math: true }, span);
        self.silent -= 1;
        self.ast.stats.unsupported.truncate(saved_unsup);
        self.reset_raw(after);
        (t.nodes, t.param_modes)
    }

    fn reset_raw(&mut self, (pos, st): (usize, LexState)) {
        self.peeked = None;
        self.lexer.reset(pos, st);
    }

    fn existence_check(&mut self, form: DefForm, ns: Ns, name: &str, span: Span) -> bool {
        let existing = self.table.lookup(ns, name).cloned();
        let what = if ns == Ns::Env {
            format!("environment `{name}`")
        } else {
            format!("`\\{name}`")
        };
        match form.existence() {
            // which option code runs is decided when the package is expanded (§5.8)
            // in a conditional branch: the other branch may define it instead (§4.1)
            Existence::MustNotExist if !self.pkgs.is_empty() || self.in_branch > 0 => true,
            Existence::MustNotExist => {
                if let Some(e) = existing {
                    let mut d = Diagnostic::new(
                        codes::ALREADY_DEFINED,
                        format!("{what} is already defined"),
                    )
                    .with_primary(span, "this definition is ignored");
                    if let Some(prev) = e.user_span() {
                        d = d.with_secondary(prev, "previously defined here");
                    }
                    d = d.with_note("use \\renewcommand (or \\renewenvironment) to redefine it");
                    self.emit(d);
                    return false;
                }
                true
            }
            Existence::MustExist => {
                // counter representations (`\thetheorem`, hyperref's `\theHsection`) and
                // internal macros (`\@makefntext`) come from code folio does not run as
                // TeX (\newtheorem, native classes and packages): their redefinition is
                // no error (§4.1)
                let internal = ns == Ns::Command && (name.starts_with("the") || name.contains('@'));
                // inside a macro body the redefinition runs when the macro is used, by
                // which time the name may exist (Inkscape's `\providecommand\transparent
                // [1]{..\renewcommand\transparent[1]{}}`)
                if existing.is_none() && !internal && !self.in_template() {
                    self.emit(
                        Diagnostic::new(codes::NOT_DEFINED, format!("{what} is not defined"))
                            .with_primary(span, "defined anyway")
                            .with_note("use \\newcommand (or \\newenvironment) to define it"),
                    );
                }
                true
            }
            Existence::IfUndefined => existing.is_none(),
            Existence::Any => true,
        }
    }

    fn warn_defined_after_use(&mut self, name: &str, span: Span) {
        if self.in_template() || self.silent > 0 {
            return;
        }
        if let Some(&i) = self.unknown_index.get(name) {
            let first = self.ast.stats.unknown_commands[i].first;
            self.emit(
                Diagnostic::new(
                    codes::DEFINED_AFTER_USE,
                    format!("`\\{name}` is defined after it is used"),
                )
                .with_primary(span, "defined here")
                .with_secondary(first, "used here, before the definition")
                .with_note("a definition is visible from its source position onward (SPEC §4.3)"),
            );
        }
    }

    fn def_node(&mut self, d: Definition, start: u32, end: u32) -> NodeId {
        self.push(
            NodeKind::Definition(Box::new(d)),
            Span::new(self.file, start, end),
        )
    }

    /// Parses a definition form (§4.1); the command token is consumed.
    pub(crate) fn parse_definition(
        &mut self,
        form: DefForm,
        cmd: &str,
        span: Span,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) {
        let global = std::mem::take(&mut self.pending_global)
            || matches!(form, DefForm::Gdef | DefForm::Xdef);
        let level = self.template.len() as u8;
        let cmd_sym = self.ast.intern(cmd);
        match form {
            DefForm::Let => self.parse_let(cmd_sym, global, span, out),
            DefForm::NewIf => self.parse_newif(cmd_sym, span, out),
            DefForm::UrlDef => self.parse_urldef(cmd_sym, global, span, level, out),
            DefForm::MathOperator => self.parse_mathop(cmd_sym, global, span, level, out),
            DefForm::Def | DefForm::Gdef | DefForm::Edef | DefForm::Xdef => {
                self.parse_def(form, cmd_sym, global, span, level, out);
            }
            DefForm::NewCommand
            | DefForm::RenewCommand
            | DefForm::ProvideCommand
            | DefForm::DeclareRobustCommand => {
                self.parse_newcommand(form, cmd_sym, global, span, level, out);
            }
            DefForm::NewDocumentCommand
            | DefForm::RenewDocumentCommand
            | DefForm::ProvideDocumentCommand
            | DefForm::DeclareDocumentCommand => {
                self.parse_xparse_command(form, cmd_sym, global, span, level, out);
            }
            DefForm::NewEnvironment
            | DefForm::RenewEnvironment
            | DefForm::NewDocumentEnvironment
            | DefForm::RenewDocumentEnvironment
            | DefForm::ProvideDocumentEnvironment
            | DefForm::DeclareDocumentEnvironment
            | DefForm::NewEnviron
            | DefForm::RenewEnviron => {
                self.parse_newenv(form, cmd_sym, global, span, level, out);
            }
        }
        let _ = ctx;
    }

    /// environ: each `\BODY` of a `\NewEnviron` body becomes parameter `n`.
    fn replace_body(&mut self, nodes: &[NodeId], n: u8, depth: u8) {
        for id in nodes.iter().copied() {
            if self.ast.command_name(id) == Some("BODY") {
                let span = self.ast.span(id);
                self.ast.node_mut(id).kind = NodeKind::Param { number: n, depth };
                let _ = span;
                continue;
            }
            let mut kids: Vec<NodeId> = Vec::new();
            match self.ast.kind(id) {
                NodeKind::Group(g) => kids.clone_from(g),
                NodeKind::Command(c) => {
                    for a in &c.args {
                        if let Some(v) = a.nodes() {
                            kids.extend_from_slice(v);
                        }
                    }
                }
                _ => {}
            }
            self.replace_body(&kids, n, depth);
        }
    }

    /// A body that is just another command with arguments, none of them given
    /// (`\renewcommand\cite{\citep}`): the entry of that command, as an alias (§4.2).
    fn alias_entry(
        &self,
        name: &str,
        sig: &Signature,
        body: &[NodeId],
        span: Span,
    ) -> Option<Entry> {
        if !sig.is_empty() {
            return None;
        }
        let mut real = body
            .iter()
            .filter(|&&n| !matches!(self.ast.kind(n), NodeKind::Space | NodeKind::Comment(_)));
        let (Some(&only), None) = (real.next(), real.next()) else {
            return None;
        };
        let NodeKind::Command(c) = self.ast.kind(only) else {
            return None;
        };
        let given = c.args.iter().any(|a| match &a.value {
            // a written `{}` is given; an argument missing at the end of the body is not
            ArgValue::Nodes(v) => !v.is_empty() || a.span.is_some(),
            ArgValue::Verbatim(_) | ArgValue::Bool(true) => true,
            ArgValue::Absent | ArgValue::Bool(false) => false,
        });
        let target = self.ast.str(c.name);
        if given || target == name {
            return None;
        }
        let t = self.table.command(target)?;
        if t.kind != EntryKind::Command || t.sig.is_empty() || t.unsupported.is_some() {
            return None;
        }
        let mut a = (**t).clone();
        a.alias = Some(t.alias.clone().unwrap_or_else(|| target.into()));
        a.origin = Origin::User(span);
        Some(a)
    }

    fn register_command(
        &mut self,
        name: &str,
        sig: Signature,
        span: Span,
        global: bool,
        t: &Template,
        math_modes: &[u8; 9],
    ) {
        let mut e = Entry::command(sig, Origin::User(span));
        // An argument whose parameter is only ever used in math (in both the text and the
        // math parse of the body) is parsed in math mode, and vice versa; one used only in
        // label or key-value arguments (`\ref{#1}`), or in an alignment body, is lenient
        // (§4.2).
        for (i, (&tm, &mm)) in t.param_modes.iter().zip(math_modes).enumerate() {
            if tm & 3 == 2 && mm & 3 == 2 {
                e.math_args |= 1 << i;
            } else if tm & 3 == 1 && mm & 3 == 1 {
                e.text_args |= 1 << i;
            }
            // one used in an alignment body holds cells: its `&` and `\\` are the
            // alignment's (physics' `\mqty(a & b)`)
            if (tm & 12 == 4 && mm & 12 == 4) || (tm | mm) & 16 != 0 {
                e.lenient_args |= 1 << i;
            }
        }
        if crate::ast::native_redefinition(&self.ast, name, &t.nodes) || self.is_structural(name) {
            // keeps the built-in signature (§5.8; structural built-ins, §4.1)
            return;
        }
        if let Some(a) = self.alias_entry(name, &e.sig, &t.nodes, span) {
            self.table
                .define(Ns::Command, name, Some(Arc::new(a)), global);
            return;
        }
        // A body that only opens environments (`\newcommand\be{\begin{equation}}`) or only
        // closes them (`\ee`): the use opens a region that the closer's use ends (D-002).
        match (t.dangling.as_slice(), t.closers.is_empty()) {
            ([], true) => {}
            ([.., inner], true) => {
                e.opens = t.dangling.iter().map(|d| d.name.clone()).collect();
                e.body = BodyMode {
                    math: inner.math,
                    align: inner.align,
                    inherit: false,
                    foreign: false,
                };
            }
            ([], false) => e.closes.clone_from(&t.closers),
            _ => {
                self.report_unsupported(Unsupported::UnbalancedBody, name, span);
                e.unsupported = Some(Unsupported::UnbalancedBody);
            }
        }
        self.table
            .define(Ns::Command, name, Some(Arc::new(e)), global);
    }

    fn parse_newcommand(
        &mut self,
        form: DefForm,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let star = self.eat_char('*').is_some();
        let Some((name, nspan)) = self.parse_def_name() else {
            self.invalid_def(span, "expected a command name");
            out.push(self.command_node(
                self.ast.str(cmd).to_owned().as_str(),
                Vec::new(),
                true,
                false,
                span,
            ));
            return;
        };
        let nargs = self.parse_nargs(span);
        let default = if nargs.is_some() {
            self.parse_default()
        } else {
            None
        };
        let n = nargs.unwrap_or(0);
        let start = self.raw_pos();
        let t = self.parse_template(n, &TemplateKind::Command { math: false }, span);
        let (math_body, math_modes) = self.reparse_math_body(start, n, span);
        let sig = Signature::newcommand(n as usize, default.as_ref().map(|d| d.1.clone()));
        let effective = self.existence_check(form, Ns::Command, &name, nspan);
        if effective {
            self.warn_defined_after_use(&name, nspan);
            self.register_command(&name, sig.clone(), nspan, global, &t, &math_modes);
        }
        let mut defaults = vec![None; n as usize];
        if let (Some((nodes, _)), Some(slot)) = (default, defaults.first_mut()) {
            *slot = Some(nodes);
        }
        let name_sym = self.ast.intern(&name);
        let d = Definition {
            form,
            cmd,
            star,
            global,
            name: name_sym,
            signature: sig,
            nargs,
            sig_text: None,
            defaults,
            body: t.nodes,
            math_body: Some(math_body),
            end_body: Vec::new(),
            level,
            effective,
        };
        out.push(self.def_node(d, span.start, t.end));
    }

    /// Parses an xparse signature argument. Returns the signature, its text and the
    /// parsed defaults.
    fn parse_xparse_sig(
        &mut self,
        span: Span,
    ) -> (Signature, crate::ast::Sym, Vec<Option<Vec<NodeId>>>) {
        let Some((text, body_start, _end)) = self.raw_braced() else {
            self.invalid_def(span, "expected a `{signature}` argument");
            let s = self.ast.intern("");
            return (Signature::empty(), s, Vec::new());
        };
        let sig = match Signature::parse(&text) {
            Ok(s) => s,
            Err(e) => {
                let at = (body_start + e.offset) as u32;
                self.emit(
                    Diagnostic::new(
                        codes::INVALID_SIGNATURE,
                        format!("invalid signature: {}", e.message),
                    )
                    .with_primary(Span::new(self.file, at, at + 1), ""),
                );
                Signature::empty()
            }
        };
        let mut defaults = Vec::with_capacity(sig.len());
        for a in &sig.args {
            defaults.push(a.default().map(|d| {
                let s = body_start + d.range.0 as usize;
                let e = body_start + d.range.1 as usize;
                self.parse_fragment(s, e)
            }));
        }
        let sym = self.ast.intern(&text);
        (sig, sym, defaults)
    }

    /// Parses the source range `start..end` as ordinary content (for xparse defaults).
    fn parse_fragment(&mut self, start: usize, end: usize) -> Vec<NodeId> {
        let Some(prefix) = self.src.get(..end) else {
            return Vec::new();
        };
        if start > end {
            return Vec::new();
        }
        let saved_peek = self.peeked.take();
        let state = LexState {
            skip_ws: false,
            line_has_content: true,
            ..self.lexer.state()
        };
        let mut limited = Lexer::new(prefix, crate::lexer::LexConfig::default());
        limited.reset(start, state);
        let saved_lexer = std::mem::replace(&mut self.lexer, limited);
        let saved_brace = std::mem::replace(&mut self.brace_depth, 0);
        let saved_envs = std::mem::take(&mut self.envs);
        let mut nodes = Vec::new();
        let _ = self.parse_seq(Ctx::text().with(Ctx::LENIENT), &mut nodes);
        self.pending_end = None;
        self.envs = saved_envs;
        self.brace_depth = saved_brace;
        self.lexer = saved_lexer;
        self.peeked = saved_peek;
        nodes
    }

    fn parse_xparse_command(
        &mut self,
        form: DefForm,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let Some((name, nspan)) = self.parse_def_name() else {
            self.invalid_def(span, "expected a command name");
            return;
        };
        let (sig, sig_text, defaults) = self.parse_xparse_sig(span);
        let n = sig.len().min(9) as u8;
        let start = self.raw_pos();
        let t = self.parse_template(n, &TemplateKind::Command { math: false }, span);
        let (math_body, math_modes) = self.reparse_math_body(start, n, span);
        let effective = self.existence_check(form, Ns::Command, &name, nspan);
        if effective {
            self.warn_defined_after_use(&name, nspan);
            self.register_command(&name, sig.clone(), nspan, global, &t, &math_modes);
        }
        let name_sym = self.ast.intern(&name);
        let d = Definition {
            form,
            cmd,
            star: false,
            global,
            name: name_sym,
            signature: sig,
            nargs: None,
            sig_text: Some(sig_text),
            defaults,
            body: t.nodes,
            math_body: Some(math_body),
            end_body: Vec::new(),
            level,
            effective,
        };
        out.push(self.def_node(d, span.start, t.end));
    }

    #[allow(clippy::too_many_lines)] // the begin/end templates of three definition families
    fn parse_newenv(
        &mut self,
        form: DefForm,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let xparse = form.is_xparse();
        let environ = matches!(form, DefForm::NewEnviron | DefForm::RenewEnviron);
        let star = if xparse {
            false
        } else {
            self.eat_char('*').is_some()
        };
        let Some((name, _, name_end)) = self.raw_braced() else {
            self.invalid_def(span, "expected `{environment name}`");
            return;
        };
        let name = name.trim().to_owned();
        let nspan = Span::new(self.file, span.end, name_end);
        let (sig, sig_text, defaults, nargs) = if xparse {
            let (s, t, d) = self.parse_xparse_sig(span);
            (s, Some(t), d, None)
        } else {
            let nargs = self.parse_nargs(span);
            let default = if nargs.is_some() {
                self.parse_default()
            } else {
                None
            };
            let n = nargs.unwrap_or(0) as usize;
            let mut sig = Signature::newcommand(n, default.as_ref().map(|d| d.1.clone()));
            let mut defaults = vec![None; n];
            if let (Some((nodes, _)), Some(slot)) = (default, defaults.first_mut()) {
                *slot = Some(nodes);
            }
            if environ {
                // `\BODY` is one more argument: the environment's body (§4.1)
                sig.args.push(crate::signature::ArgSpec {
                    kind: crate::signature::ArgKind::Body,
                    long: true,
                });
                defaults.push(None);
            }
            (sig, None, defaults, nargs)
        };
        let n = sig.len().min(9) as u8;
        let begin = self.parse_template(n, &TemplateKind::EnvBegin, span);
        let end = if environ {
            // `\NewEnviron{name}[n][default]{code}[final code]`
            let ids = begin.nodes.clone();
            self.replace_body(&ids, n, 0);
            let nodes = self.parse_default().map(|d| d.0).unwrap_or_default();
            super::defs::Template {
                nodes,
                param_modes: [0; 9],
                end: begin.end,
                dangling: Vec::new(),
                closers: Vec::new(),
            }
        } else {
            self.parse_template(
                n,
                &TemplateKind::EnvEnd {
                    chain: &begin.dangling,
                },
                span,
            )
        };
        if end.closers.len() != begin.dangling.len() || !begin.closers.is_empty() {
            self.emit(
                Diagnostic::new(
                    codes::ENV_TEMPLATE_MISMATCH,
                    format!("the definition of environment `{name}` is unbalanced"),
                )
                .with_primary(Span::new(self.file, span.start, end.end), "")
                .with_note(format!(
                    "the begin code leaves {} environment(s) open; the end code closes {}",
                    begin.dangling.len(),
                    end.closers.len()
                )),
            );
        }
        let effective = self.existence_check(form, Ns::Env, &name, nspan)
            && !crate::ast::native_env_redefinition(&self.ast, &name, &begin.nodes);
        if effective {
            let mut e = Entry::command(sig.clone(), Origin::User(nspan));
            if let Some(inner) = begin.dangling.last() {
                e.body = BodyMode {
                    math: inner.math,
                    align: inner.align,
                    inherit: false,
                    foreign: false,
                };
            }
            e.opens = begin.dangling.iter().map(|d| d.name.clone()).collect();
            // `\newenvironment{x}{..\verbatim}{\endverbatim..}`: the body is read raw, as
            // the `verbatim` environment's (§2.5)
            if self.calls_verbatim(&begin.nodes) {
                e.verbatim = Some(crate::sigtable::VerbatimKind::Raw);
            } else if self.calls(&begin.nodes, &["verbatim@start"])
                && self.calls(&begin.nodes, &["openout"])
            {
                // the body goes to a file that the end code reads back (D-082)
                e.verbatim = Some(crate::sigtable::VerbatimKind::Echo);
            }
            self.table.define(Ns::Env, &name, Some(Arc::new(e)), global);
        }
        let name_sym = self.ast.intern(&name);
        let d = Definition {
            form,
            cmd,
            star,
            global,
            name: name_sym,
            signature: sig,
            nargs,
            sig_text,
            defaults,
            body: begin.nodes,
            math_body: None,
            end_body: end.nodes,
            level,
            effective,
        };
        out.push(self.def_node(d, span.start, end.end));
    }

    #[allow(clippy::too_many_lines)] // parameter text, shapes, body, registration
    fn parse_def(
        &mut self,
        form: DefForm,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let (name, nspan) = if let Some(n) = self.csname_literal() {
            n
        } else {
            let t = self.peek();
            let name = match t.kind {
                _ if self.is_document_begin(&t) => {
                    self.invalid_def(span, "expected a command name after `\\def`");
                    return;
                }
                TokenKind::ControlWord(w) => w.to_owned(),
                TokenKind::ControlSymbol(c) => c.to_string(),
                _ => {
                    self.invalid_def(span, "expected a command name after `\\def`");
                    return;
                }
            };
            self.bump();
            (name, self.tok_span(&t))
        };
        // parameter text up to `{`
        let ptext_start = self.raw_pos().0;
        let own_hashes = 1u32 << self.template.len().min(7);
        let mut count = 0u8;
        let mut delimited = false;
        loop {
            let p = self.peek();
            if self.is_document_begin(&p) {
                break;
            }
            match p.kind {
                // `}`: no body here (`\def\@pnumwidth}` in a macro body takes its body
                // from the text after the use); a blank line ends the parameter text too
                TokenKind::BeginGroup
                | TokenKind::Eof
                | TokenKind::EndGroup
                | TokenKind::ParBreak => break,
                // inside a macro body the parameters of a nested `\def` are `##1`..
                TokenKind::Param {
                    hashes,
                    digit: Some(d),
                } if d == count + 1 && !delimited && u32::from(hashes) == own_hashes => {
                    count += 1;
                    self.bump();
                }
                TokenKind::Param { .. } => {
                    delimited = true;
                    self.bump();
                    if let TokenKind::Param { digit: Some(_), .. } = p.kind {
                        count += 1;
                    }
                }
                _ => {
                    delimited = true;
                    self.bump();
                }
            }
        }
        let ptext_end = self.raw_pos().0;
        let ptext = self
            .src
            .get(ptext_start..ptext_end)
            .unwrap_or("")
            .to_owned();
        // SPEC §4.1: delimited parameter texts that map onto argument kinds (`#1\eal`,
        // `[#1]`, `(#1)`) are ordinary signatures; other shapes stay §9.3 constructs
        // inside a `\bgroup` the redefinition would outlive the group (folio does not
        // scope by it): a defined name keeps its meaning, as before
        let grouped = self.open_groups > 0 && self.table.command(&name).is_some();
        let shaped = if delimited && self.pkgs.is_empty() && !grouped {
            delimited_signature(&ptext, own_hashes, count)
        } else {
            None
        };
        if delimited && shaped.is_none() {
            // in a macro body it is reported at the definition node when expanded
            let at = if self.in_template() { span } else { nspan };
            self.report_unsupported(Unsupported::DelimitedDef, &name, at);
        }
        let start = self.raw_pos();
        let body = self.parse_template(count, &TemplateKind::Command { math: false }, span);
        let (math_body, math_modes) = self.reparse_math_body(start, count, span);
        let effective = !delimited || shaped.is_some();
        let sig = shaped.unwrap_or_else(|| Signature::newcommand(count as usize, None));
        if effective {
            self.warn_defined_after_use(&name, nspan);
            self.register_command(&name, sig.clone(), nspan, global, &body, &math_modes);
        }
        let name_sym = self.ast.intern(&name);
        let sig_text = if ptext.is_empty() {
            None
        } else {
            Some(self.ast.intern(&ptext))
        };
        let d = Definition {
            form,
            cmd,
            star: false,
            global,
            name: name_sym,
            signature: sig,
            nargs: None,
            sig_text,
            defaults: vec![None; count as usize],
            body: body.nodes,
            math_body: Some(math_body),
            end_body: Vec::new(),
            level,
            effective,
        };
        out.push(self.def_node(d, span.start, body.end));
    }

    /// url's `\urldef{\cmd}\url{text}`: `\cmd` is a parameterless macro whose body is
    /// the next command with its (verbatim) argument.
    fn parse_urldef(
        &mut self,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let Some((name, nspan)) = self.parse_def_name() else {
            self.invalid_def(span, "expected a command name after `\\urldef`");
            return;
        };
        let body = self.parse_template(0, &TemplateKind::Command { math: false }, span);
        let sig = Signature::newcommand(0, None);
        self.register_command(&name, sig.clone(), nspan, global, &body, &[0; 9]);
        let d = Definition {
            form: DefForm::Def,
            cmd,
            star: false,
            global,
            name: self.ast.intern(&name),
            signature: sig,
            nargs: None,
            sig_text: None,
            defaults: Vec::new(),
            body: body.nodes,
            math_body: None,
            end_body: Vec::new(),
            level,
            effective: true,
        };
        out.push(self.def_node(d, span.start, body.end));
    }

    fn parse_let(&mut self, cmd: crate::ast::Sym, global: bool, span: Span, out: &mut Vec<NodeId>) {
        let (name, nspan) = if let Some(n) = self.csname_literal() {
            n
        } else {
            let t = self.peek();
            let name = match t.kind {
                _ if self.is_document_begin(&t) => {
                    self.invalid_def(span, "expected a command name after `\\let`");
                    return;
                }
                TokenKind::ControlWord(w) => w.to_owned(),
                TokenKind::ControlSymbol(c) => c.to_string(),
                _ => {
                    self.invalid_def(span, "expected a command name after `\\let`");
                    return;
                }
            };
            self.bump();
            (name, self.tok_span(&t))
        };
        self.skip_spaces();
        if self.eat_char('=').is_some() && self.peek().kind == TokenKind::Space {
            self.bump();
        }
        let tt = self.peek();
        if tt.kind == TokenKind::EndGroup && self.at_template_top() {
            // `\let\x= }` at the end of a macro body (enumerate's space trick): the target
            // is the token after the use, which folio does not model; the `}` ends the body
            return;
        }
        let target = match tt.kind {
            _ if self.is_document_begin(&tt) => {
                self.invalid_def(nspan, "expected a command or character after `\\let\\name`");
                return;
            }
            TokenKind::ControlWord(w) => {
                self.bump();
                LetTarget::Command(self.ast.intern(w))
            }
            TokenKind::ControlSymbol(c) => {
                self.bump();
                LetTarget::Command(self.ast.intern(&c.to_string()))
            }
            TokenKind::Text(s) => {
                let c = s.chars().next().unwrap_or(' ');
                self.split_text(c.len_utf8());
                LetTarget::Char(c)
            }
            TokenKind::BeginGroup => {
                self.bump();
                LetTarget::Char('{')
            }
            TokenKind::EndGroup => {
                self.bump();
                LetTarget::Char('}')
            }
            TokenKind::Active => {
                self.bump();
                LetTarget::Command(self.ast.intern("~"))
            }
            _ => {
                self.invalid_def(nspan, "expected a command or character after `\\let\\name`");
                return;
            }
        };
        let end = tt.end;
        match target {
            _ if self.is_structural(&name) => {}
            LetTarget::Command(t) => {
                let tname = self.ast.str(t).to_owned();
                let e = self.table.command(&tname).cloned();
                self.table.define(Ns::Command, &name, e, global);
            }
            LetTarget::Char(_) => {
                let e = Entry::command(Signature::empty(), Origin::User(nspan));
                self.table
                    .define(Ns::Command, &name, Some(Arc::new(e)), global);
            }
        }
        let name_sym = self.ast.intern(&name);
        let node = LetDef {
            cmd,
            global,
            name: name_sym,
            target,
        };
        out.push(self.push(
            NodeKind::Let(Box::new(node)),
            Span::new(self.file, span.start, end),
        ));
    }

    fn parse_newif(&mut self, cmd: crate::ast::Sym, span: Span, out: &mut Vec<NodeId>) {
        self.skip_spaces();
        let t = self.peek();
        let TokenKind::ControlWord(name) = t.kind else {
            self.invalid_def(span, "expected `\\if<name>` after `\\newif`");
            return;
        };
        if self.is_document_begin(&t) {
            self.invalid_def(span, "expected `\\if<name>` after `\\newif`");
            return;
        }
        self.bump();
        let nspan = self.tok_span(&t);
        if name.len() <= 2 || !name.starts_with("if") {
            self.invalid_def(nspan, "the name after `\\newif` must start with `if`");
            return;
        }
        let stem = &name[2..];
        let mut e = Entry::command(Signature::empty(), Origin::User(nspan));
        e.kind = EntryKind::Conditional(CondKind::Declared);
        if !self.is_structural(name) {
            self.table
                .define(Ns::Command, name, Some(Arc::new(e)), true);
        }
        for suffix in ["true", "false"] {
            let e = Entry::command(Signature::empty(), Origin::User(nspan));
            self.table.define(
                Ns::Command,
                &format!("{stem}{suffix}"),
                Some(Arc::new(e)),
                true,
            );
        }
        let name_sym = self.ast.intern(name);
        let d = Definition {
            form: DefForm::NewIf,
            cmd,
            star: false,
            global: true,
            name: name_sym,
            signature: Signature::empty(),
            nargs: None,
            sig_text: None,
            defaults: Vec::new(),
            body: Vec::new(),
            math_body: None,
            end_body: Vec::new(),
            level: self.template.len() as u8,
            effective: true,
        };
        out.push(self.def_node(d, span.start, t.end));
    }

    fn parse_mathop(
        &mut self,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let star = self.eat_char('*').is_some();
        let Some((name, nspan)) = self.parse_def_name() else {
            self.invalid_def(span, "expected a command name");
            return;
        };
        let arg = self.parse_mandatory(Ctx::text(), true, span);
        let end = arg.span.map_or(nspan.end, |s| s.end);
        let body = match arg.value {
            ArgValue::Nodes(n) => n,
            _ => Vec::new(),
        };
        let e = Entry::command(Signature::empty(), Origin::User(nspan));
        self.table
            .define(Ns::Command, &name, Some(Arc::new(e)), global);
        let name_sym = self.ast.intern(&name);
        let d = Definition {
            form: DefForm::MathOperator,
            cmd,
            star,
            global,
            name: name_sym,
            signature: Signature::empty(),
            nargs: None,
            sig_text: None,
            defaults: Vec::new(),
            body,
            math_body: None,
            end_body: Vec::new(),
            level,
            effective: true,
        };
        out.push(self.def_node(d, span.start, end));
    }

    /// One token as a test operand (§4.4): a control sequence becomes an argument-less
    /// command node (`known` = it has a built-in signature here), a character a text
    /// node, a parameter a parameter node. `None` at a brace, the end or a terminator.
    fn test_operand(&mut self, ctx: Ctx) -> Option<NodeId> {
        self.skip_spaces();
        let t = self.peek();
        let span = self.tok_span(&t);
        match t.kind {
            _ if self.is_document_begin(&t) => None,
            TokenKind::ControlWord(n) => {
                self.bump();
                let known = self
                    .table
                    .command(n)
                    .is_some_and(|e| matches!(e.origin, Origin::Builtin(_)));
                Some(self.command_node(n, Vec::new(), known, false, span))
            }
            TokenKind::ControlSymbol(c) => {
                self.bump();
                let n = c.to_string();
                let known = self.table.command(&n).is_some();
                Some(self.command_node(&n, Vec::new(), known, false, span))
            }
            TokenKind::Text(s) => {
                let n = s.chars().next().map_or(1, char::len_utf8);
                let t = self.split_text(n);
                let sym = self.ast.intern(&s[..n]);
                Some(self.push(NodeKind::Text(sym), self.tok_span(&t)))
            }
            TokenKind::Active => {
                self.bump();
                Some(self.push(NodeKind::Tilde, span))
            }
            TokenKind::Param { hashes, digit } => {
                self.bump();
                Some(self.param_node(hashes, digit, span, ctx))
            }
            _ => None,
        }
    }

    /// Reads the operands of a structural conditional (§4.4).
    fn conditional_test(&mut self, kind: CondKind, ctx: Ctx) -> Vec<NodeId> {
        let mut test = Vec::new();
        match kind {
            CondKind::Defined => test.extend(self.test_operand(ctx)),
            CondKind::Ifx => {
                for _ in 0..2 {
                    match self.test_operand(ctx) {
                        Some(n) => test.push(n),
                        None => break,
                    }
                }
            }
            CondKind::Csname => loop {
                let t = self.peek();
                match t.kind {
                    TokenKind::ControlWord("endcsname") => {
                        self.bump();
                        break;
                    }
                    TokenKind::Space => {
                        self.bump();
                    }
                    TokenKind::ControlWord(_)
                    | TokenKind::ControlSymbol(_)
                    | TokenKind::Text(_)
                    | TokenKind::Active
                    | TokenKind::Param { .. } => {
                        if let Some(n) = self.whole_operand(ctx) {
                            test.push(n);
                        }
                    }
                    _ => break,
                }
            },
            _ => {}
        }
        test
    }

    /// Like [`Self::test_operand`] but a text run is taken whole.
    fn whole_operand(&mut self, ctx: Ctx) -> Option<NodeId> {
        let t = self.peek();
        if let TokenKind::Text(s) = t.kind {
            self.bump();
            let sym = self.ast.intern(s);
            return Some(self.push(NodeKind::Text(sym), self.tok_span(&t)));
        }
        self.test_operand(ctx)
    }

    /// An `\if..` control word with no signature (§3.3, §4.4): parsed as a conditional
    /// if a `\fi` closes it. Otherwise it is not a conditional but a macro of a package
    /// folio does not know (etoolbox's `\iftoggle{x}{..}{..}` style): the parse is undone
    /// and `false` returned, so the caller parses it as an unknown command; the name is
    /// remembered (SPEC §10: an unclosed guess never swallows what follows).
    pub(crate) fn try_unknown_conditional(
        &mut self,
        name: &str,
        span: Span,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) -> bool {
        let saved = self.save_state();
        let mut v = Vec::new();
        self.parse_conditional(name, span, CondKind::Unknown, ctx, &mut v);
        if self.closed_conditional(&v) {
            self.table.release(saved.cp);
            out.extend(v);
            return true;
        }
        self.restore_state(saved);
        self.not_cond.insert(name.into());
        false
    }

    /// `\iffalse` (commented-out text, §4.4): a `\begin{document}` inside it is not a
    /// synchronisation point (SPEC §10), unless the `\iffalse` is never closed: then it
    /// is parsed again and ends at the `\begin{document}` like any open construct.
    pub(crate) fn parse_iffalse(
        &mut self,
        name: &str,
        span: Span,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) {
        let saved = self.save_state();
        let mut v = Vec::new();
        self.parse_conditional(name, span, CondKind::False, ctx, &mut v);
        if self.closed_conditional(&v) || self.doc_begun {
            self.table.release(saved.cp);
            out.extend(v);
            return;
        }
        self.restore_state(saved);
        self.force_sync += 1;
        self.parse_conditional(name, span, CondKind::False, ctx, out);
        self.force_sync -= 1;
    }

    fn closed_conditional(&self, v: &[NodeId]) -> bool {
        v.last()
            .is_some_and(|&n| matches!(self.ast.kind(n), NodeKind::Conditional(c) if c.closed))
    }

    /// Everything a speculative parse may change (see [`Parser::restore_state`]).
    fn save_state(&mut self) -> Saved {
        Saved {
            pos: self.raw_pos(),
            cp: self.table.checkpoint(),
            diags: self.diags.len(),
            unknown: self.ast.stats.unknown_commands.len(),
            unknown_env: self.ast.stats.unknown_environments.len(),
            unknown_pkg: self.ast.stats.unknown_packages.len(),
            unsupported: self.ast.stats.unsupported.len(),
            envs: self.envs.len(),
            pending_end: self.pending_end.clone(),
            brace_depth: self.brace_depth,
            depth: self.depth,
            fences: self.fences.clone(),
            pkgs: self.pkgs.clone(),
            region_unclosed: self.region_unclosed.clone(),
            nesting_reported: self.nesting_reported,
            doc_begun: self.doc_begun,
            in_branch: self.in_branch,
        }
    }

    /// Undoes a speculative parse: position, definitions, diagnostics, statistics.
    fn restore_state(&mut self, saved: Saved) {
        self.table.rollback(saved.cp);
        while self.fences.len() > saved.fences.len() {
            self.pop_fence();
        }
        self.fences = saved.fences;
        let end = self.fences.last().map_or(self.src.len(), |f| f.at);
        self.lexer.set_end(end);
        self.reset_raw(saved.pos);
        self.diags.truncate(saved.diags);
        let st = &mut self.ast.stats;
        st.unknown_commands.truncate(saved.unknown);
        st.unknown_environments.truncate(saved.unknown_env);
        st.unknown_packages.truncate(saved.unknown_pkg);
        st.unsupported.truncate(saved.unsupported);
        self.unknown_index.retain(|_, i| *i < saved.unknown);
        self.unknown_env_index.retain(|_, i| *i < saved.unknown_env);
        self.unknown_pkg_index.retain(|_, i| *i < saved.unknown_pkg);
        self.envs.truncate(saved.envs);
        self.pending_end = saved.pending_end;
        self.brace_depth = saved.brace_depth;
        self.depth = saved.depth;
        self.pkgs = saved.pkgs;
        self.region_unclosed = saved.region_unclosed;
        self.nesting_reported = saved.nesting_reported;
        self.doc_begun = saved.doc_begun;
        self.in_branch = saved.in_branch;
    }

    /// Parses `\if.. branches \fi` (§4.4); the `\if..` token is consumed.
    #[allow(clippy::too_many_lines)] // test, branches, recovery
    pub(crate) fn parse_conditional(
        &mut self,
        name: &str,
        span: Span,
        kind: CondKind,
        ctx: Ctx,
        out: &mut Vec<NodeId>,
    ) {
        let sym = self.ast.intern(name);
        if !self.enter(span) {
            out.push(self.command_node(name, Vec::new(), true, false, span));
            return;
        }
        let test = self.conditional_test(kind, ctx);
        // `\expandafter\ifx\csname x\endcsname\relax`: "x is undefined" (§4.4)
        let negated = self.idiom.take() == Some(super::Idiom::IfxCsname);
        if negated {
            self.skip_spaces();
            if matches!(
                self.peek().kind,
                TokenKind::ControlWord("relax" | "undefined" | "@undefined")
            ) {
                self.bump();
            }
        }
        let falsy = kind == CondKind::False;
        self.false_conds += u32::from(falsy);
        self.in_branch += 1;
        let lenient = ctx.lenient()
            || matches!(
                kind,
                CondKind::Primitive | CondKind::Unknown | CondKind::Mode
            );
        let cctx = Ctx::mode(ctx.math(), lenient).with(Ctx::COND);
        let mut branches = vec![Vec::new()];
        let mut else_branch: Option<Vec<NodeId>> = None;
        let mut closed = false;
        let mut end = span.end;
        loop {
            let mut v = Vec::new();
            let stop = self.parse_seq(cctx, &mut v);
            match else_branch.as_mut() {
                Some(e) => e.extend(v),
                None => {
                    if let Some(b) = branches.last_mut() {
                        b.extend(v);
                    }
                }
            }
            match stop {
                Stop::Else => {
                    let t = self.bump();
                    if else_branch.is_some() {
                        self.emit(
                            Diagnostic::new(
                                codes::STRAY_CONDITIONAL,
                                "second `\\else` in a conditional",
                            )
                            .with_primary(self.tok_span(&t), "")
                            .with_secondary(span, "conditional starts here"),
                        );
                    } else {
                        else_branch = Some(Vec::new());
                    }
                }
                Stop::Or => {
                    let t = self.bump();
                    if else_branch.is_none() {
                        branches.push(Vec::new());
                    } else {
                        self.emit(
                            Diagnostic::new(codes::STRAY_CONDITIONAL, "`\\or` after `\\else`")
                                .with_primary(self.tok_span(&t), ""),
                        );
                    }
                }
                Stop::Fi => {
                    let t = self.bump();
                    end = t.end;
                    closed = true;
                    break;
                }
                _ => {
                    let here = self.here();
                    self.emit(
                        Diagnostic::new(
                            codes::UNCLOSED_CONDITIONAL,
                            format!("`\\{name}` is never closed by `\\fi`"),
                        )
                        .with_primary(span, "conditional starts here")
                        .with_suggestion("close it", here, "\\fi"),
                    );
                    break;
                }
            }
        }
        self.leave();
        self.false_conds -= u32::from(falsy);
        self.in_branch -= 1;
        if !closed {
            let all: Vec<NodeId> = branches
                .iter()
                .flatten()
                .chain(else_branch.iter().flatten())
                .copied()
                .collect();
            end = self.list_span(&all, span).end;
        }
        if negated && branches.len() == 1 {
            let then = std::mem::take(&mut branches[0]);
            branches[0] = else_branch.take().unwrap_or_default();
            else_branch = Some(then);
        }
        let node = Conditional {
            name: sym,
            kind,
            test,
            branches,
            else_branch,
            closed,
        };
        out.push(self.push(
            NodeKind::Conditional(Box::new(node)),
            Span::new(self.file, span.start, end),
        ));
    }
}

impl Parser<'_> {
    /// The common `\expandafter` idioms whose effect is structural (SPEC §4.4,
    /// §9.3), read from the source after `\expandafter` (the peeked token):
    /// `\expandafter\ifx\csname x\endcsname\relax` (a negated `\ifcsname`),
    /// `\expandafter\def\csname name\endcsname` (and `\let`, `\newcommand`, ...)
    /// with a literal name, and `\expandafter\def\expandafter\x\expandafter{\x ..}`
    /// (appending to `\x`, as `\appto`). `false`: not an idiom, nothing consumed.
    #[allow(clippy::too_many_lines)] // one arm per idiom
    pub(crate) fn expandafter_idiom(&mut self, ctx: Ctx, out: &mut Vec<NodeId>) -> bool {
        let (pos, _) = self.raw_pos();
        let limit = self.lexer.end();
        let Some(text) = self.src.get(pos..limit) else {
            return false;
        };
        let Some(rest) = text.strip_prefix("\\expandafter") else {
            return false;
        };
        let Some((next, after)) = control_word(rest) else {
            return false;
        };
        match next {
            "ifx" if control_word(after).is_some_and(|(w, _)| w == "csname") => {
                self.bump();
                self.skip_spaces();
                let t = self.bump();
                let span = self.tok_span(&t);
                self.skip_spaces();
                self.bump();
                self.idiom = Some(super::Idiom::IfxCsname);
                self.parse_conditional("ifcsname", span, CondKind::Csname, ctx, out);
                true
            }
            "def"
            | "gdef"
            | "edef"
            | "xdef"
            | "let"
            | "global"
            | "newcommand"
            | "renewcommand"
            | "providecommand"
            | "DeclareRobustCommand"
                if control_word(after).is_some_and(|(w, _)| w == "csname")
                    && literal_csname(control_word(after).map_or("", |(_, r)| r)).is_some() =>
            {
                self.bump();
                self.skip_spaces();
                let t = self.peek();
                let TokenKind::ControlWord(w) = t.kind else {
                    return true;
                };
                self.idiom = Some(super::Idiom::CsnameName);
                let _ = self.control(w, t, ctx, out);
                self.idiom = None;
                true
            }
            "def" | "gdef" => {
                // `\expandafter\def\expandafter\x\expandafter{\x ..}`
                let Some(("expandafter", a)) = control_word(after) else {
                    return false;
                };
                let Some((x, b)) = control_word(a) else {
                    return false;
                };
                let Some(("expandafter", c)) = control_word(b) else {
                    return false;
                };
                let Some(d) = c.strip_prefix('{') else {
                    return false;
                };
                if control_word(d).is_none_or(|(y, _)| y != x) {
                    return false;
                }
                let (x, global) = (x.to_owned(), next == "gdef");
                let first = self.peek();
                let start = self.tok_span(&first);
                for _ in 0..5 {
                    self.skip_spaces();
                    self.bump();
                }
                let xspan = start;
                let mut arg = self.parse_mandatory(ctx, true, start);
                if let ArgValue::Nodes(n) = &mut arg.value {
                    if let Some(i) = n
                        .iter()
                        .position(|&id| !matches!(self.ast.kind(id), NodeKind::Space))
                    {
                        n.remove(i);
                    }
                }
                let target = self.command_node(&x, Vec::new(), true, false, xspan);
                let args = vec![
                    crate::ast::Arg {
                        shape: crate::ast::ArgShape::Brace,
                        value: ArgValue::Nodes(vec![target]),
                        math: false,
                        span: None,
                    },
                    arg,
                ];
                let end = self.raw_pos().0 as u32;
                let span = Span::new(self.file, start.start, end.max(start.end));
                let node = self.command_node(
                    if global { "gappto" } else { "appto" },
                    args,
                    true,
                    false,
                    span,
                );
                out.push(node);
                true
            }
            _ => false,
        }
    }

    /// After the `\expandafter\def\csname` idiom: the literal name, consumed with its
    /// `\csname..\endcsname` (§4.4).
    fn csname_literal(&mut self) -> Option<(String, Span)> {
        if self.idiom != Some(super::Idiom::CsnameName) {
            return None;
        }
        self.idiom = None;
        self.skip_spaces();
        let (pos, st) = self.raw_pos();
        let text = self.src.get(pos..self.lexer.end())?;
        let rest = text.strip_prefix("\\csname")?;
        let (name, len) = literal_csname(rest)?;
        let start = pos + "\\csname".len();
        let span = self.sp(start as u32, (start + len) as u32);
        self.reset_raw((start + len + "\\endcsname".len(), st));
        Some((name, span))
    }
}

/// A control word at the start of `s` (after spaces): its name and the text after it
/// (spaces skipped).
fn control_word(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start_matches([' ', '\t', '\n']);
    let rest = s.strip_prefix('\\')?;
    let n = rest
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
        .unwrap_or(rest.len());
    (n > 0).then(|| (&rest[..n], rest[n..].trim_start_matches([' ', '\t', '\n'])))
}

/// The literal name before `\endcsname` at the start of `s` (no commands, groups or
/// parameters in it) and the length of the text before `\endcsname`.
fn literal_csname(s: &str) -> Option<(String, usize)> {
    let end = s.find("\\endcsname")?;
    let name = s[..end].trim();
    (!name.is_empty() && !name.contains(['\\', '#', '{', '}', '%', '\n']))
        .then(|| (name.to_owned(), end))
}

/// Parser state restored when a speculative parse is undone.
struct Saved {
    pos: (usize, LexState),
    cp: crate::sigtable::Checkpoint,
    diags: usize,
    unknown: usize,
    unknown_env: usize,
    unknown_pkg: usize,
    unsupported: usize,
    envs: usize,
    pending_end: Option<super::PendingEnd>,
    brace_depth: u32,
    depth: u32,
    fences: Vec<super::Fence>,
    pkgs: Vec<(Box<str>, u32, u32, u32)>,
    region_unclosed: Option<(String, Span)>,
    nesting_reported: bool,
    doc_begun: bool,
    in_branch: u32,
}

/// The signature of a `\def` parameter text with delimiters (SPEC §4.1), if every
/// parameter maps onto an argument kind: undelimited (`m`), `[#1]` (`o`), `(#1)` and
/// other single-character pairs (`r()`), and `#1<delimiter>` with an optional literal
/// lead (`ArgKind::Until`). `hashes` is the number of `#` of one parameter here (2 in a
/// macro body). `None` for anything else (no parameter, a lead before an undelimited
/// parameter, `#{`).
#[allow(clippy::too_many_lines)] // tokenizing the parameter text, then mapping it
pub(crate) fn delimited_signature(ptext: &str, hashes: u32, count: u8) -> Option<Signature> {
    use crate::signature::{ArgKind, ArgSpec};
    enum P {
        Param,
        Lit(String),
    }
    let mut pieces: Vec<P> = Vec::new();
    let lit = |pieces: &mut Vec<P>, t: &str| match pieces.last_mut() {
        Some(P::Lit(s)) => s.push_str(t),
        _ => pieces.push(P::Lit(t.to_owned())),
    };
    let b = ptext.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'#' => {
                let mut j = i;
                while j < b.len() && b[j] == b'#' {
                    j += 1;
                }
                let n = u32::try_from(j - i).ok()?;
                if n != hashes || j >= b.len() || !b[j].is_ascii_digit() {
                    return None;
                }
                pieces.push(P::Param);
                i = j + 1;
            }
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                i += 1;
                while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
                    i += 1;
                }
            }
            b'\\' => {
                let mut j = i + 1;
                if j < b.len() && (b[j].is_ascii_alphabetic() || b[j] == b'@') {
                    while j < b.len() && (b[j].is_ascii_alphabetic() || b[j] == b'@') {
                        j += 1;
                    }
                    lit(&mut pieces, &ptext[i..j]);
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                } else {
                    j = (j + 1).min(b.len());
                    while j < b.len() && !ptext.is_char_boundary(j) {
                        j += 1;
                    }
                    lit(&mut pieces, &ptext[i..j]);
                }
                i = j;
            }
            // an end of line delimits only under \obeylines (a catcode trick): §9.3
            b'\n' if matches!(pieces.last(), Some(P::Param)) => return None,
            c if c.is_ascii_whitespace() => {
                if !matches!(pieces.last(), Some(P::Lit(s)) if s.ends_with(' ')) {
                    lit(&mut pieces, " ");
                }
                i += 1;
            }
            _ => {
                let mut j = i + 1;
                while j < b.len() && !ptext.is_char_boundary(j) {
                    j += 1;
                }
                lit(&mut pieces, &ptext[i..j]);
                i = j;
            }
        }
    }
    let mut args = Vec::new();
    let mut k = 0;
    let mut lead = String::new();
    if let Some(P::Lit(s)) = pieces.first() {
        s.trim().clone_into(&mut lead);
        k = 1;
    }
    while k < pieces.len() {
        let P::Param = pieces[k] else { return None };
        let delim = match pieces.get(k + 1) {
            Some(P::Lit(s)) => {
                k += 1;
                let t = s.trim();
                if t.is_empty() {
                    " ".to_owned()
                } else {
                    t.to_owned()
                }
            }
            _ => String::new(),
        };
        k += 1;
        let one = |s: &str| {
            let mut c = s.chars();
            match (c.next(), c.next()) {
                (Some(x), None) if x != '\\' && x != ' ' => Some(x),
                _ => None,
            }
        };
        let kind = match (lead.as_str(), delim.as_str()) {
            ("", "") => ArgKind::Mandatory,
            ("[", "]") => ArgKind::Optional { default: None },
            (_, "") => return None,
            (l, d) if one(l).is_some() && one(d).is_some() && l != d => ArgKind::Delimited {
                open: one(l)?,
                close: one(d)?,
                required: true,
                default: None,
            },
            (l, d) => ArgKind::Until {
                lead: l.into(),
                delim: d.into(),
            },
        };
        args.push(ArgSpec { kind, long: true });
        lead.clear();
    }
    (args.len() == usize::from(count) && count > 0).then_some(Signature { args })
}
