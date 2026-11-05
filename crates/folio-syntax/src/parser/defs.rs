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
                self.emit(
                    Diagnostic::new(codes::MISSING_ARGUMENT, "missing macro body")
                        .with_primary(cmd_span, "expected `{..}`"),
                );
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
            Existence::MustNotExist if !self.pkgs.is_empty() => true,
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
                if existing.is_none() {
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
            | DefForm::DeclareDocumentEnvironment => {
                self.parse_newenv(form, cmd_sym, global, span, level, out);
            }
        }
        let _ = ctx;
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
        // math parse of the body) is parsed in math mode, and vice versa (§4.2).
        for (i, (&tm, &mm)) in t.param_modes.iter().zip(math_modes).enumerate() {
            if tm == 2 && mm == 2 {
                e.math_args |= 1 << i;
            } else if tm == 1 && mm == 1 {
                e.text_args |= 1 << i;
            }
        }
        if crate::ast::native_redefinition(&self.ast, name, &t.nodes) {
            // keeps the built-in signature (§5.8)
            return;
        }
        if !t.dangling.is_empty() || !t.closers.is_empty() {
            self.report_unsupported(Unsupported::UnbalancedBody, name, span);
            e.unsupported = Some(Unsupported::UnbalancedBody);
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
            let sig = Signature::newcommand(n, default.as_ref().map(|d| d.1.clone()));
            let mut defaults = vec![None; n];
            if let (Some((nodes, _)), Some(slot)) = (default, defaults.first_mut()) {
                *slot = Some(nodes);
            }
            (sig, None, defaults, nargs)
        };
        let n = sig.len().min(9) as u8;
        let begin = self.parse_template(n, &TemplateKind::EnvBegin, span);
        let end = self.parse_template(
            n,
            &TemplateKind::EnvEnd {
                chain: &begin.dangling,
            },
            span,
        );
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
                };
            }
            e.opens = begin.dangling.iter().map(|d| d.name.clone()).collect();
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

    fn parse_def(
        &mut self,
        form: DefForm,
        cmd: crate::ast::Sym,
        global: bool,
        span: Span,
        level: u8,
        out: &mut Vec<NodeId>,
    ) {
        let t = self.peek();
        let name = match t.kind {
            TokenKind::ControlWord(w) => w.to_owned(),
            TokenKind::ControlSymbol(c) => c.to_string(),
            _ => {
                self.invalid_def(span, "expected a command name after `\\def`");
                return;
            }
        };
        self.bump();
        let nspan = self.tok_span(&t);
        // parameter text up to `{`
        let ptext_start = self.raw_pos().0;
        let mut count = 0u8;
        let mut delimited = false;
        loop {
            let p = self.peek();
            match p.kind {
                TokenKind::BeginGroup | TokenKind::Eof => break,
                TokenKind::Param {
                    hashes: 1,
                    digit: Some(d),
                } if d == count + 1 && !delimited => {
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
        if delimited {
            self.report_unsupported(Unsupported::DelimitedDef, &name, nspan);
        }
        let start = self.raw_pos();
        let body = self.parse_template(count, &TemplateKind::Command { math: false }, span);
        let (math_body, math_modes) = self.reparse_math_body(start, count, span);
        let sig = Signature::newcommand(count as usize, None);
        let effective = !delimited;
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

    fn parse_let(&mut self, cmd: crate::ast::Sym, global: bool, span: Span, out: &mut Vec<NodeId>) {
        let t = self.peek();
        let name = match t.kind {
            TokenKind::ControlWord(w) => w.to_owned(),
            TokenKind::ControlSymbol(c) => c.to_string(),
            _ => {
                self.invalid_def(span, "expected a command name after `\\let`");
                return;
            }
        };
        self.bump();
        let nspan = self.tok_span(&t);
        self.skip_spaces();
        if self.eat_char('=').is_some() && self.peek().kind == TokenKind::Space {
            self.bump();
        }
        let tt = self.peek();
        let target = match tt.kind {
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
        self.bump();
        let nspan = self.tok_span(&t);
        if name.len() <= 2 || !name.starts_with("if") {
            self.invalid_def(nspan, "the name after `\\newif` must start with `if`");
            return;
        }
        let stem = &name[2..];
        let mut e = Entry::command(Signature::empty(), Origin::User(nspan));
        e.kind = EntryKind::Conditional(CondKind::Declared);
        self.table
            .define(Ns::Command, name, Some(Arc::new(e)), true);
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

    /// Parses `\if.. branches \fi` (§4.4); the `\if..` token is consumed.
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
        let lenient = ctx.lenient() || matches!(kind, CondKind::Primitive | CondKind::Unknown);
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
        if !closed {
            let all: Vec<NodeId> = branches
                .iter()
                .flatten()
                .chain(else_branch.iter().flatten())
                .copied()
                .collect();
            end = self.list_span(&all, span).end;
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
